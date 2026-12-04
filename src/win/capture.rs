//! Screen and window capture: Windows Graphics Capture, and Desktop Duplication for screens and
//! for a window that fills its screen while Windows Graphics Capture sends nothing.

use std::error::Error;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl};
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
    SecondaryWindowSettings, Settings,
};
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{E_INVALIDARG, HWND, LPARAM, POINT, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_UNSUPPORTED;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumChildWindows, GA_ROOT, GetAncestor, GetClassNameW, GetMessageW, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible, KillTimer, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, PostThreadMessageW, SetTimer,
    TranslateMessage, WM_QUIT, WM_TIMER, WindowFromPoint,
};
use windows_capture::d3d11::create_d3d_device;
use windows_future::AsyncActionCompletedHandler;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::core::{BOOL, Interface};
use windows_capture::window::Window;

use super::duplication::{Duplication, OnFrame, Screen};
use super::encoder::{Com, Encoder, EncoderSettings, Outputs};
use crate::media::Clock;
use crate::capture::{
    AudioApp, PREVIEW_DEFAULT_WIDTH, PreviewFrame, RecordConfig, SessionOptions, Source, SourceId, bgra_to_rgba,
    downscale,
};
use crate::i18n::tr;

type BoxError = Box<dyn Error + Send + Sync>;
type Size = (u32, u32);

/// Lists capturable monitors and top-level windows (excluding our own).
pub fn list_sources() -> Vec<Source> {
    let mut out = Vec::new();
    for (i, m) in Monitor::enumerate().unwrap_or_default().into_iter().enumerate() {
        let (w, h) = (m.width().unwrap_or(0), m.height().unwrap_or(0));
        let name = m.device_string().unwrap_or_default();
        out.push(Source {
            id: SourceId::Monitor(m.as_raw_hmonitor() as isize),
            label: tr!("Pantalla {} ({}×{}) {}", "Display {} ({}×{}) {}", i + 1, w, h, name).trim_end().to_string(),
        });
    }
    let own_pid = std::process::id();
    for w in Window::enumerate().unwrap_or_default() {
        let Ok(title) = w.title() else { continue };
        if title.trim().is_empty() || w.process_id().ok() == Some(own_pid) || cloaked(&w) {
            continue;
        }
        let process = w.process_name().unwrap_or_default();
        out.push(Source { id: SourceId::Window(w.as_raw_hwnd() as isize), label: format!("{title} — {process}") });
    }
    out
}

/// Whether the window is still open.
pub fn window_open(hwnd: isize) -> bool {
    unsafe { IsWindow(Some(HWND(hwnd as *mut _))) }.as_bool()
}

/// Applications with a visible window (one entry per executable), excluding obs-lite.
pub fn list_audio_apps() -> Vec<AudioApp> {
    let own_pid = std::process::id();
    let mut apps: Vec<AudioApp> = Vec::new();
    for w in Window::enumerate().unwrap_or_default() {
        let (Ok(title), Ok(pid), Ok(exe)) = (w.title(), w.process_id(), w.process_name()) else { continue };
        if title.trim().is_empty() || pid == own_pid || cloaked(&w) {
            continue;
        }
        let Some((pid, exe)) = app_process(pid, exe, &children(&w)) else { continue };
        if apps.iter().any(|a| a.exe.eq_ignore_ascii_case(&exe)) {
            continue;
        }
        apps.push(AudioApp { pid, exe, title });
    }
    apps.sort_by_key(|a| a.exe.to_lowercase());
    apps
}

/// A window the desktop hides while it is still "visible": a suspended Store app, one on another
/// virtual desktop. Capturing it gives no picture.
fn cloaked(window: &Window) -> bool {
    let mut cloaked = 0u32;
    let hwnd = HWND(window.as_raw_hwnd());
    let read = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32) };
    read.is_ok() && cloaked != 0
}

/// GPU copy of the newest frame. Windows Graphics Capture only delivers frames when
/// something changes, so a screenshot reads this instead of waiting for the next one.
pub struct LastFrame {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    size: Size,
}

/// State shared between the capture thread, the audio mixer and the UI.
pub struct Shared {
    pub preview: Mutex<Option<PreviewFrame>>,
    /// Width in screen pixels the preview is drawn at; frames are scaled down to it, not further.
    pub preview_width: AtomicUsize,
    /// Set while the window is not shown (minimized, or covered where the system says so):
    /// nothing would draw the preview, so no preview pictures are made.
    pub preview_hidden: AtomicBool,
    pub frames: AtomicU64,
    /// Drives video and audio timestamps. A pause leaves it running: only the file leaves it out.
    pub clock: Arc<Clock>,
    /// Set once the encoder is pulling samples and the clock has started.
    pub encoder_ready: Arc<AtomicBool>,
    pub encoder: Mutex<Option<Encoder>>,
    /// The recording file and replay buffer; they can be turned on before the encoder exists.
    pub outputs: Arc<Mutex<Outputs>>,
    /// Capture size and encoded size, known once the encoder exists.
    pub sizes: Mutex<Option<(Size, Size)>>,
    last_frame: Mutex<Option<Com<LastFrame>>>,
    repaint: Option<eframe::egui::Context>,
}

struct Flags {
    shared: Arc<Shared>,
    record: Option<RecordConfig>,
    fps: u32,
    preview_interval: Option<Duration>,
}

/// What is done with each captured picture, whichever way it was captured.
struct Sink {
    flags: Flags,
    last_preview: Option<Instant>,
    /// Top-left corner of the recorded region, if there is one; fixed when the encoder is created.
    region: Option<(u32, u32)>,
    /// CPU-readable copy for the preview, kept while the size stays the same.
    staging: Option<Com<ID3D11Texture2D>>,
}

/// Windows Graphics Capture's side of a capture.
struct Handler(Sink);

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Flags;
    type Error = BoxError;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self(Sink::new(ctx.flags)))
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _control: InternalCaptureControl) -> Result<(), Self::Error> {
        self.0.frame(frame.device(), frame.device_context(), frame.as_raw_texture())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.0.ended();
        Ok(())
    }
}

/// Window Capture, on a thread and a graphics device of its own: Windows Graphics Capture of the
/// window, and of the screen the window fills while it fills it. Windows Graphics Capture shows a
/// game in exclusive full screen (an OpenGL game such as Minecraft Java) as one frozen picture,
/// and while it runs, a duplication of that screen keeps being taken away; so it is stopped
/// meanwhile. Both use the same device, so a recording goes on through the same encoder.
struct WindowCapture {
    stop: Arc<AtomicBool>,
    /// The thread's id, to wake its message loop.
    thread_id: u32,
    thread: Option<JoinHandle<Result<(), String>>>,
}

/// What a window capture needs besides the window.
struct WindowOptions {
    fps: u32,
    cursor: bool,
    interval: MinimumUpdateIntervalSettings,
}

impl WindowCapture {
    fn start(window: isize, options: WindowOptions, flags: Flags) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (started, is_started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("window-capture".into())
            .spawn({
                let stop = stop.clone();
                move || capture_window(HWND(window as *mut _), &options, Sink::new(flags), &stop, started)
            })
            .map_err(|e| e.to_string())?;
        match is_started.recv() {
            Ok(thread_id) => Ok(Self { stop, thread_id, thread: Some(thread) }),
            Err(_) => match thread.join() {
                Ok(Err(e)) => Err(e),
                // The window closed first: the capture has ended, as when it closes later.
                Ok(Ok(())) => Ok(Self { stop, thread_id: 0, thread: None }),
                Err(_) => Err("window capture crashed".into()),
            },
        }
    }

    fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Stops the thread and returns the error it ended with, if any.
    fn stop(mut self) -> Result<(), String> {
        self.end()
    }

    fn end(&mut self) -> Result<(), String> {
        self.stop.store(true, Ordering::Release);
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM::default(), LPARAM::default()) };
        match self.thread.take() {
            Some(t) => t.join().unwrap_or_else(|_| Err("window capture crashed".into())),
            None => Ok(()),
        }
    }
}

impl Drop for WindowCapture {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

/// A screen that could not be duplicated on the window capture's device, and until when it is
/// not tried again (never, if this graphics card cannot duplicate it).
type NoDuplication = Option<(isize, Option<Instant>)>;

/// The window capture's thread. Sends its id on `started` once capturing.
fn capture_window(window: HWND, options: &WindowOptions, sink: Sink, stop: &AtomicBool, started: mpsc::Sender<u32>) -> Result<(), String> {
    super::sys::init_com();
    // Windows Graphics Capture hands its pictures over through this thread's dispatcher queue.
    let queue = DispatcherQueueOptions {
        dwSize: size_of::<DispatcherQueueOptions>() as u32,
        threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_NONE,
    };
    let controller = unsafe { CreateDispatcherQueueController(queue) }.map_err(|e| e.to_string())?;
    let (device, context) = create_d3d_device().map_err(|e| e.to_string())?;
    // The encoder, the screenshot and the window use the device from other threads.
    let _ = unsafe { context.cast::<ID3D11Multithread>().map_err(|e| e.to_string())?.SetMultithreadProtected(true) };
    let thread_id = unsafe { GetCurrentThreadId() };
    let handler = Arc::new(parking_lot::Mutex::new(Handler(sink)));
    let mut on_frame: OnFrame = Box::new({
        let handler = handler.clone();
        move |device: &_, context: &_, texture: &_| handler.lock().0.frame(device, context, texture)
    });
    // Looks four times a second whether the window fills its screen.
    let timer = unsafe { SetTimer(None, 0, 250, None) };
    let mut started = Some(started);
    let mut no_duplication: NoDuplication = None;
    let result = loop {
        if stop.load(Ordering::Acquire) {
            break Ok(());
        }
        if let Some(monitor) = fills_screen(window).filter(|&m| may_duplicate(no_duplication, m)) {
            match Screen::open_on(monitor, &device) {
                Ok(screen) => {
                    if let Some(s) = started.take() {
                        let _ = s.send(thread_id);
                    }
                    // Until the window no longer fills it (Alt+Tab, a window again) or it closes.
                    let ran = screen.run(options.fps, options.cursor, stop, &mut || fills_screen(window) == Some(monitor), &mut on_frame);
                    if let Err(e) = ran {
                        break Err(e);
                    }
                    continue;
                }
                // Another graphics card's screen (a laptop with two), a rotated one: not again.
                // Anything else (the screen changing mode) is tried again in a moment.
                Err(e) => {
                    let never = e.code() == E_INVALIDARG || e.code() == DXGI_ERROR_UNSUPPORTED;
                    no_duplication = Some((monitor, (!never).then(|| Instant::now() + Duration::from_secs(2))));
                }
            }
        }
        if !window_open(window.0 as isize) {
            handler.lock().0.ended();
            break Ok(());
        }
        let failed = Arc::new(parking_lot::Mutex::new(None));
        let capture = match capture_with_border(window, options, &device, &context, &handler, thread_id, &failed) {
            Ok(c) => c,
            Err(e) => break Err(e),
        };
        if let Some(s) = started.take() {
            let _ = s.send(thread_id);
        }
        let fills = pump(|| fills_screen(window).is_some_and(|m| may_duplicate(no_duplication, m)));
        // Set when the window closed or a picture could not be used.
        let ended = capture.halt_handle().load(Ordering::Relaxed);
        capture.stop_capture();
        if let Some(e) = failed.lock().take() {
            break Err(e.to_string());
        }
        if ended && !fills {
            break Ok(());
        }
    };
    unsafe {
        let _ = KillTimer(None, timer);
    }
    shut_down(&controller);
    result
}

/// Whether a duplication of `monitor` may be tried.
fn may_duplicate(no_duplication: NoDuplication, monitor: isize) -> bool {
    match no_duplication {
        Some((m, until)) if m == monitor => until.is_some_and(|t| Instant::now() >= t),
        _ => true,
    }
}

/// Starts Windows Graphics Capture of `window` on `device`, without the yellow border where that
/// can be asked for (Windows 11).
fn capture_with_border(
    window: HWND,
    options: &WindowOptions,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    handler: &Arc<parking_lot::Mutex<Handler>>,
    thread_id: u32,
    failed: &Arc<parking_lot::Mutex<Option<BoxError>>>,
) -> Result<GraphicsCaptureApi, String> {
    let cursor = if options.cursor { CursorCaptureSettings::WithCursor } else { CursorCaptureSettings::WithoutCursor };
    let start = |border| -> Result<GraphicsCaptureApi, String> {
        let item = Window::from_raw_hwnd(window.0).try_into().map_err(|e: windows::core::Error| e.to_string())?;
        let mut capture = GraphicsCaptureApi::new(
            device.clone(),
            context.clone(),
            item,
            handler.clone(),
            cursor,
            border,
            SecondaryWindowSettings::Default,
            options.interval,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            thread_id,
            failed.clone(),
        )
        .map_err(|e| e.to_string())?;
        capture.start_capture().map_err(|e| e.to_string())?;
        Ok(capture)
    };
    start(DrawBorderSettings::WithoutBorder).or_else(|_| start(DrawBorderSettings::Default))
}

/// Handles the thread's messages until it is told to quit (false: the window closed, a picture
/// could not be used, or the capture is stopped) or, looking on the timer, `fills` says yes (true).
fn pump(fills: impl Fn() -> bool) -> bool {
    let mut message = MSG::default();
    loop {
        match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
            -1 | 0 => return false,
            _ if message.message == WM_TIMER && message.hwnd.is_invalid() => {
                if fills() {
                    return true;
                }
            }
            _ => unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }
}

/// Ends the dispatcher queue: it runs what it still has, on this thread, then quits.
fn shut_down(controller: &DispatcherQueueController) {
    let mut message = MSG::default();
    // A quit already asked for would end the wait below at once.
    while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {}
    let Ok(done) = controller.ShutdownQueueAsync() else { return };
    let quit = AsyncActionCompletedHandler::new(|_, _| {
        unsafe { PostQuitMessage(0) };
        Ok(())
    });
    if done.SetCompleted(&quit).is_ok() {
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// How far a window that fills its screen may reach past its edges: a maximized window's
/// invisible borders, not into another screen.
const EDGE: i32 = 32;

/// The screen `window` fills, if it covers all of it (and no more) and shows on top there, as a
/// game in full screen does: a picture of that screen is then a picture of the window.
fn fills_screen(window: HWND) -> Option<isize> {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if monitor.is_invalid() || !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(window, &mut rect).ok()?;
        let m = info.rcMonitor;
        let covers = rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom;
        let within = rect.left >= m.left - EDGE && rect.top >= m.top - EDGE && rect.right <= m.right + EDGE && rect.bottom <= m.bottom + EDGE;
        if !covers || !within {
            return None;
        }
        // Another window on top (not one of the game's own) would be in the picture: looked for
        // in the middle and near the corners.
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let (w, h) = (m.right - m.left, m.bottom - m.top);
        for (x, y) in [(4, 4), (1, 1), (7, 1), (1, 7), (7, 7)] {
            let top = GetAncestor(WindowFromPoint(POINT { x: m.left + w * x / 8, y: m.top + h * y / 8 }), GA_ROOT);
            if top != window {
                let mut other = 0;
                GetWindowThreadProcessId(top, Some(&mut other));
                if top.is_invalid() || other != pid {
                    return None;
                }
            }
        }
        Some(monitor.0 as isize)
    }
}

impl Sink {
    fn new(flags: Flags) -> Self {
        Self { flags, last_preview: None, region: None, staging: None }
    }

    /// Records, keeps for a screenshot and previews a captured picture.
    fn frame(&mut self, device: &ID3D11Device, context: &ID3D11DeviceContext, texture: &ID3D11Texture2D) -> Result<(), BoxError> {
        let shared = self.flags.shared.clone();
        shared.frames.fetch_add(1, Ordering::Relaxed);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        let full = (desc.Width, desc.Height);
        // The screenshot copy and the preview are extras: failing them must not end a recording.
        let _ = keep_last_frame(&shared, device, context, texture);

        if let Some(rec) = &self.flags.record {
            // Made outside the lock: the window, the mixer and the webcam take it every frame,
            // and starting the hardware encoder can take a moment.
            if shared.encoder.lock().unwrap().is_none() {
                let input = match crate::capture::recorded_area(rec.region, full)? {
                    Some(r) => {
                        self.region = Some((r.x, r.y));
                        (r.width, r.height)
                    }
                    None => (full.0 & !1, full.1 & !1),
                };
                let output = rec.resolution.apply(input);
                let fps = self.flags.fps;
                let created = Encoder::new(
                    device,
                    EncoderSettings {
                        input,
                        output,
                        fps,
                        bitrate: rec.quality.bitrate(output.0, output.1, fps),
                        audio: rec.audio,
                        overlay: rec.overlay,
                    },
                    shared.clock.clone(),
                    shared.encoder_ready.clone(),
                    shared.outputs.clone(),
                )?;
                *shared.encoder.lock().unwrap() = Some(created);
                *shared.sizes.lock().unwrap() = Some((input, output));
            }
            if let Some(enc) = shared.encoder.lock().unwrap().as_ref() {
                enc.push_frame(texture, full, self.region);
            }
        }

        if let Some(interval) = self.flags.preview_interval
            && !shared.preview_hidden.load(Ordering::Relaxed)
            && self.last_preview.is_none_or(|t| t.elapsed() >= interval)
        {
            self.last_preview = Some(Instant::now());
            let _ = self.update_preview(device, context, texture, desc);
        } else if shared.preview_hidden.load(Ordering::Relaxed) {
            // Nothing draws the preview meanwhile: its copy is not kept.
            self.staging = None;
        }
        Ok(())
    }

    /// The capture ended: the window notices on its next look.
    fn ended(&self) {
        if let Some(ctx) = &self.flags.shared.repaint {
            ctx.request_repaint();
        }
    }

    /// Scales the picture down to the size the preview is drawn at.
    fn update_preview(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        texture: &ID3D11Texture2D,
        mut desc: D3D11_TEXTURE2D_DESC,
    ) -> Result<(), BoxError> {
        let (w, h) = (desc.Width as usize, desc.Height as usize);
        if w == 0 || h == 0 {
            return Ok(());
        }
        let same = self.staging.as_ref().is_some_and(|s| {
            let mut have = D3D11_TEXTURE2D_DESC::default();
            unsafe { s.0.GetDesc(&mut have) };
            (have.Width, have.Height, have.Format) == (desc.Width, desc.Height, desc.Format)
        });
        if !same {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            (desc.BindFlags, desc.MiscFlags, desc.MipLevels, desc.ArraySize) = (0, 0, 1, 1);
            let mut staging = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging))? };
            self.staging = Some(Com(staging.expect("CreateTexture2D returned no texture")));
        }
        let staging = &self.staging.as_ref().expect("set above").0;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let rgba = unsafe {
            context.CopyResource(staging, texture);
            context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let pitch = mapped.RowPitch as usize;
            let bgra = std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h);
            let shared = &self.flags.shared;
            let pw = shared.preview_width.load(Ordering::Relaxed).clamp(64.min(w), w);
            let ph = (h * pw / w).max(1);
            let rgba = (downscale(bgra, (w, h), pitch, (pw, ph)), [pw, ph]);
            context.Unmap(staging, 0);
            rgba
        };
        let (rgba, [pw, ph]) = rgba;
        let shared = &self.flags.shared;
        let mut preview = shared.preview.lock().unwrap();
        let seq = preview.as_ref().map_or(0, |p| p.seq + 1);
        *preview = Some(PreviewFrame { size: [pw, ph], rgba, seq });
        drop(preview);
        if let Some(ctx) = &shared.repaint {
            crate::capture::repaint_for_picture(ctx);
        }
        Ok(())
    }
}

/// The thread a session captures on.
enum Control {
    /// Windows Graphics Capture: windows, and screens that cannot be duplicated.
    Wgc(CaptureControl<Handler, BoxError>),
    /// Desktop Duplication: screens, also with a game in exclusive full screen.
    Duplication(Duplication),
    /// Window Capture.
    Window(WindowCapture),
}

impl Control {
    fn is_finished(&self) -> bool {
        match self {
            Self::Wgc(c) => c.is_finished(),
            Self::Duplication(d) => d.is_finished(),
            Self::Window(w) => w.is_finished(),
        }
    }

    /// Stops the thread (if it still runs) and returns the error it ended with, if any.
    fn stop(self) -> Result<(), String> {
        match self {
            Self::Wgc(c) if c.is_finished() => c.wait().map_err(|e| e.to_string()),
            Self::Wgc(c) => c.stop().map_err(|e| e.to_string()),
            Self::Duplication(d) => d.stop(),
            Self::Window(w) => w.stop(),
        }
    }
}

pub struct Session {
    control: Option<Control>,
    pub shared: Arc<Shared>,
}

impl Session {
    pub fn start(opts: SessionOptions, repaint: Option<eframe::egui::Context>) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            preview: Mutex::new(None),
            preview_width: AtomicUsize::new(PREVIEW_DEFAULT_WIDTH),
            preview_hidden: AtomicBool::new(false),
            frames: AtomicU64::new(0),
            clock: Arc::new(Clock::new()),
            encoder_ready: Arc::new(AtomicBool::new(false)),
            encoder: Mutex::new(None),
            outputs: Arc::default(),
            sizes: Mutex::new(None),
            last_frame: Mutex::new(None),
            repaint,
        });
        // A screen is duplicated, as OBS Studio does: Windows Graphics Capture shows a game in
        // exclusive full screen as one frozen picture. It is used where duplication cannot start.
        if let SourceId::Monitor(monitor) = opts.source {
            let mut sink = Sink::new(flags(&opts, &shared));
            let on_frame = Box::new(move |device: &_, context: &_, texture: &_| sink.frame(device, context, texture));
            let repaint = shared.repaint.clone();
            let on_end = Box::new(move || {
                if let Some(ctx) = repaint {
                    ctx.request_repaint();
                }
            });
            if let Ok(d) = Duplication::start(monitor, opts.fps, opts.cursor, on_frame, on_end) {
                return Ok(Self { control: Some(Control::Duplication(d)), shared });
            }
        }
        if let SourceId::Window(window) = opts.source {
            let options = WindowOptions { fps: opts.fps, cursor: opts.cursor, interval: update_interval(opts.fps) };
            let capture = WindowCapture::start(window, options, flags(&opts, &shared))?;
            return Ok(Self { control: Some(Control::Window(capture)), shared });
        }
        let control = match start_with_border(&opts, &shared, DrawBorderSettings::WithoutBorder) {
            Ok(c) => c,
            // Borderless capture needs Windows 11; fall back to the default border.
            Err(_) => start_with_border(&opts, &shared, DrawBorderSettings::Default)?,
        };
        Ok(Self { control: Some(Control::Wgc(control)), shared })
    }

    /// The capture thread exited (source closed or handler error).
    pub fn is_finished(&self) -> bool {
        self.control.as_ref().is_none_or(Control::is_finished)
    }

    /// Size of the source, once a frame has arrived.
    pub fn source_size(&self) -> Option<(u32, u32)> {
        self.shared.last_frame.lock().unwrap().as_ref().map(|l| l.0.size)
    }

    /// The newest captured frame as RGBA pixels: (width, height, pixels).
    pub fn snapshot(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let last = self.shared.last_frame.lock().unwrap();
        let Some(Com(last)) = last.as_ref() else {
            return Err(tr!("todavía no hay imagen de la fuente", "there is no image from the source yet").into());
        };
        read_back(last).map_err(|e| e.to_string())
    }

    /// Stops capturing and hands back the encoder (if recording) so it can be finalized.
    /// The error is whatever made the capture thread exit, if anything.
    pub fn stop(mut self) -> (Option<Encoder>, Option<String>) {
        let mut error = None;
        if let Some(control) = self.control.take()
            && let Err(e) = control.stop()
        {
            error = Some(e);
        }
        (self.shared.encoder.lock().unwrap().take(), error)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            let _ = control.stop();
        }
    }
}

fn keep_last_frame(
    shared: &Shared,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
) -> windows::core::Result<()> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { source.GetDesc(&mut desc) };
    let mut last = shared.last_frame.lock().unwrap();
    if last.as_ref().is_none_or(|l| l.0.size != (desc.Width, desc.Height)) {
        let size = (desc.Width, desc.Height);
        desc.Usage = D3D11_USAGE_DEFAULT;
        (desc.BindFlags, desc.CPUAccessFlags, desc.MiscFlags) = (0, 0, 0);
        let mut texture = None;
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            // The UI thread reads the copy back through the same immediate context.
            let _ = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        }
        let texture = texture.expect("CreateTexture2D returned no texture");
        let (device, context) = (device.clone(), context.clone());
        *last = Some(Com(LastFrame { device, context, texture, size }));
    }
    let last = &last.as_ref().expect("set above").0;
    unsafe { last.context.CopyResource(&last.texture, source) };
    Ok(())
}

fn read_back(last: &LastFrame) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { last.texture.GetDesc(&mut desc) };
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    (desc.BindFlags, desc.MiscFlags) = (0, 0);
    let mut staging = None;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        last.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.expect("CreateTexture2D returned no texture");
        last.context.CopyResource(&staging, &last.texture);
        last.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let (w, h, pitch) = (desc.Width as usize, desc.Height as usize, mapped.RowPitch as usize);
        let bgra = std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h);
        let rgba = bgra_to_rgba(bgra, w, h, pitch);
        last.context.Unmap(&staging, 0);
        Ok((desc.Width, desc.Height, rgba))
    }
}

fn flags(opts: &SessionOptions, shared: &Arc<Shared>) -> Flags {
    Flags {
        shared: shared.clone(),
        record: opts.record.clone(),
        fps: opts.fps,
        preview_interval: (opts.preview_fps > 0).then(|| Duration::from_secs_f64(1.0 / opts.preview_fps as f64)),
    }
}

/// Windows Graphics Capture of a screen that cannot be duplicated.
fn start_with_border(
    opts: &SessionOptions,
    shared: &Arc<Shared>,
    border: DrawBorderSettings,
) -> Result<CaptureControl<Handler, BoxError>, String> {
    let SourceId::Monitor(monitor) = opts.source else { unreachable!("windows are captured by WindowCapture") };
    let cursor = if opts.cursor { CursorCaptureSettings::WithCursor } else { CursorCaptureSettings::WithoutCursor };
    Handler::start_free_threaded(Settings::new(
        Monitor::from_raw_hmonitor(monitor as *mut _),
        cursor,
        border,
        SecondaryWindowSettings::Default,
        update_interval(opts.fps),
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        flags(opts, shared),
    ))
    .map_err(|e| e.to_string())
}

/// Asking for fewer frames saves work, but only Windows 11 24H2 and later can: elsewhere the
/// capture would not start at all.
fn update_interval(fps: u32) -> MinimumUpdateIntervalSettings {
    if min_interval_supported() {
        MinimumUpdateIntervalSettings::Custom(Duration::from_secs_f64(1.0 / fps.max(1) as f64))
    } else {
        MinimumUpdateIntervalSettings::Default
    }
}

/// A child window, as (class, process id, executable).
type Child = (String, u32, String);

/// The process that plays a window's application, as (process id, executable). A Store app's
/// top-level window is a frame of ApplicationFrameHost.exe, whose process plays nothing: the app
/// is the process of the frame's CoreWindow child, which is there while the app is shown.
fn app_process(pid: u32, exe: String, children: &[Child]) -> Option<(u32, String)> {
    if !exe.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
        return Some((pid, exe));
    }
    children.iter().find(|(class, ..)| class == "Windows.UI.Core.CoreWindow").map(|(_, pid, exe)| (*pid, exe.clone()))
}

/// The child windows of `window`.
fn children(window: &Window) -> Vec<Child> {
    unsafe extern "system" fn add(hwnd: HWND, children: LPARAM) -> BOOL {
        let children = unsafe { &mut *(children.0 as *mut Vec<Child>) };
        let mut class = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, &mut class) };
        let child = Window::from_raw_hwnd(hwnd.0);
        if let (Ok(pid), Ok(exe)) = (child.process_id(), child.process_name()) {
            children.push((String::from_utf16_lossy(&class[..len.max(0) as usize]), pid, exe));
        }
        TRUE
    }
    let mut out: Vec<Child> = Vec::new();
    let _ = unsafe { EnumChildWindows(Some(HWND(window.as_raw_hwnd())), Some(add), LPARAM(&raw mut out as isize)) };
    out
}

/// Whether the capture can be asked for fewer frames (Windows 11 24H2 and later).
fn min_interval_supported() -> bool {
    super::sys::init_com();
    GraphicsCaptureApi::is_minimum_update_interval_supported().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;

    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    use super::*;

    #[test]
    fn a_store_app_is_the_process_inside_its_frame() {
        // Store apps are drawn inside a frame of ApplicationFrameHost.exe: capturing that process
        // records silence, and every Store app had that one entry.
        let children = [("ApplicationFrameTitleBarWindow".into(), 10, "ApplicationFrameHost.exe".into()), ("Windows.UI.Core.CoreWindow".into(), 20, "CalculatorApp.exe".into())];
        assert_eq!(app_process(10, "ApplicationFrameHost.exe".into(), &children), Some((20, "CalculatorApp.exe".into())));
        // A frame whose app is not shown (suspended) has nothing to capture.
        assert_eq!(app_process(10, "ApplicationFrameHost.exe".into(), &children[..1]), None);
        assert_eq!(app_process(30, "spotify.exe".into(), &[]), Some((30, "spotify.exe".into())));
    }

    #[test]
    fn a_window_fills_its_screen_only_covering_it_on_top() {
        // Its screen is duplicated instead of the window only then: what else shows there would
        // be in the recording. Skipped where no window can show on top (a session with no desktop).
        // A full-screen window flashes for a moment.
        use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SW_HIDE, SW_MINIMIZE, SW_RESTORE, ShowWindow, WINDOW_STYLE, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
        };
        use windows::core::w;
        unsafe {
            let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
            let m = info.rcMonitor;
            // SS_NOTIFY: a static control is otherwise passed through when looking what is at a point.
            let style = WS_POPUP | WS_VISIBLE | WINDOW_STYLE(0x100);
            let popup = |x, y, w, h| CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("STATIC"), w!("fills_screen test"), style, x, y, w, h, None, None, None, None);
            let Ok(full) = popup(m.left, m.top, m.right - m.left, m.bottom - m.top) else {
                return eprintln!("skipped, no window can be made here");
            };
            let middle = POINT { x: (m.left + m.right) / 2, y: (m.top + m.bottom) / 2 };
            if GetAncestor(WindowFromPoint(middle), GA_ROOT) != full {
                let _ = DestroyWindow(full);
                return eprintln!("skipped, another window stays on top here");
            }
            let filled = fills_screen(full);
            // Reaching into another screen: duplicating one screen would leave part of it out.
            let wide = popup(m.left - 200, m.top, m.right - m.left + 400, m.bottom - m.top).unwrap();
            let wide_fills = fills_screen(wide);
            let _ = DestroyWindow(wide);
            // A small window of the same program on top is the game's own.
            let small = popup(m.left + 10, m.top + 10, 200, 100).unwrap();
            let with_own_on_top = fills_screen(full);
            let small_fills = fills_screen(small);
            let _ = DestroyWindow(small);
            let _ = ShowWindow(full, SW_MINIMIZE);
            let minimized = fills_screen(full);
            let _ = ShowWindow(full, SW_RESTORE);
            let _ = ShowWindow(full, SW_HIDE);
            let hidden = fills_screen(full);
            let _ = DestroyWindow(full);
            let closed = fills_screen(full);
            assert_eq!(filled, Some(monitor.0 as isize));
            assert_eq!(with_own_on_top, Some(monitor.0 as isize));
            assert_eq!(small_fills, None);
            assert_eq!(wide_fills, None);
            assert_eq!(minimized, None);
            assert_eq!(hidden, None);
            assert_eq!(closed, None);
        }
    }

    #[test]
    fn a_closed_window_ends_its_capture() {
        // The window then looks for a new window of the same name (a game switching to full
        // screen opens one), or says the source is gone. Skipped where windows cannot be captured.
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW, WS_VISIBLE};
        use windows::core::w;
        let window = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("window capture test"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 40, 40, 320, 200, None, None, None, None)
        };
        let Ok(window) = window else { return eprintln!("skipped, no window can be made here") };
        let options = SessionOptions { source: SourceId::Window(window.0 as isize), fps: 30, cursor: false, preview_fps: 0, record: None };
        let session = match Session::start(options, None) {
            Ok(s) => s,
            Err(e) => {
                let _ = unsafe { DestroyWindow(window) };
                return eprintln!("skipped, the window cannot be captured here: {e}");
            }
        };
        thread::sleep(Duration::from_millis(300));
        assert!(!session.is_finished(), "the capture ended while its window was open");
        let _ = unsafe { DestroyWindow(window) };
        let deadline = Instant::now() + Duration::from_secs(3);
        while !session.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(session.is_finished(), "the capture went on after its window closed");
        assert_eq!(session.stop().1, None);
    }

    #[test]
    fn asking_windows_survives_another_thread_leaving_com() {
        // Another thread keeps COM running for a while (Media Foundation, audio). Asked from a
        // thread that had not started COM itself, the answer came through that thread's COM;
        // once it ended, Windows unloaded the code behind the cached answer, and asking again
        // ran into unloaded code and crashed the process.
        let (up, is_up) = mpsc::channel();
        let (down, is_down) = mpsc::channel::<()>();
        let keeper = thread::spawn(move || unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            up.send(()).unwrap();
            is_down.recv().unwrap();
            CoUninitialize();
        });
        is_up.recv().unwrap();
        let asked = thread::spawn(move || {
            let first = min_interval_supported();
            down.send(()).unwrap();
            keeper.join().unwrap();
            assert_eq!(min_interval_supported(), first);
        });
        asked.join().unwrap();
    }
}
