//! Screen and window capture: Windows Graphics Capture, and Desktop Duplication for screens.

use std::error::Error;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl};
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
    SecondaryWindowSettings, Settings,
};
use windows::Win32::Foundation::{HWND, LPARAM, TRUE};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetClassNameW, IsWindow};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::core::{BOOL, Interface};
use windows_capture::window::Window;

use super::duplication::Duplication;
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
}

impl Control {
    fn is_finished(&self) -> bool {
        match self {
            Self::Wgc(c) => c.is_finished(),
            Self::Duplication(d) => d.is_finished(),
        }
    }

    /// Stops the thread (if it still runs) and returns the error it ended with, if any.
    fn stop(self) -> Result<(), String> {
        match self {
            Self::Wgc(c) if c.is_finished() => c.wait().map_err(|e| e.to_string()),
            Self::Wgc(c) => c.stop().map_err(|e| e.to_string()),
            Self::Duplication(d) => d.stop(),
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

fn start_with_border(
    opts: &SessionOptions,
    shared: &Arc<Shared>,
    border: DrawBorderSettings,
) -> Result<CaptureControl<Handler, BoxError>, String> {
    let flags = flags(opts, shared);
    let cursor = if opts.cursor { CursorCaptureSettings::WithCursor } else { CursorCaptureSettings::WithoutCursor };
    // Asking for fewer frames saves work, but only Windows 11 24H2 and later can: elsewhere the
    // capture would not start at all.
    let interval = if min_interval_supported() {
        MinimumUpdateIntervalSettings::Custom(Duration::from_secs_f64(1.0 / opts.fps.max(1) as f64))
    } else {
        MinimumUpdateIntervalSettings::Default
    };
    let result = match opts.source {
        SourceId::Monitor(h) => Handler::start_free_threaded(Settings::new(
            Monitor::from_raw_hmonitor(h as *mut _),
            cursor,
            border,
            SecondaryWindowSettings::Default,
            interval,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            flags,
        )),
        SourceId::Window(h) => Handler::start_free_threaded(Settings::new(
            Window::from_raw_hwnd(h as *mut _),
            cursor,
            border,
            SecondaryWindowSettings::Default,
            interval,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            flags,
        )),
    };
    result.map_err(|e| e.to_string())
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
