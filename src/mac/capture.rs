//! Screen and window capture with ScreenCaptureKit: BGRA frames in memory for the preview,
//! screenshots and the encoder.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use objc2::AllocAnyThread;
use objc2_app_kit::NSWorkspace;
use objc2_core_foundation::{CFNumber, CFRetained, CFString};
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::NSArray;
use objc2_screen_capture_kit::{SCContentFilter, SCFrameStatus, SCStreamConfiguration, SCStreamFrameInfoStatus, SCStreamOutputType};

use super::encoder::{Encoder, EncoderSettings, FrameRef, Outputs};
use super::sck::{self, Shared as Objc};
use crate::capture::{AudioApp, PREVIEW_DEFAULT_WIDTH, PreviewFrame, RecordConfig, SessionOptions, Source, SourceId, bgra_to_rgba, downscale};
use crate::i18n::tr;
use crate::media::Clock;

type Size = (u32, u32);

/// Frames ScreenCaptureKit has for the stream (see `run`).
pub const QUEUE_DEPTH: isize = 8;

/// What ScreenCaptureKit can capture, listed on a thread of its own: asking it takes a moment,
/// and up to `sck::ANSWER_WAIT` when it does not answer, so the interface is never kept waiting.
/// `list_sources` and `list_audio_apps` hand back the last list and ask for a newer one; once it
/// is there, `listing` says so and the interface is repainted.
#[derive(Default)]
struct Catalog {
    sources: Vec<Source>,
    apps: Vec<AudioApp>,
    /// Why the last listing failed (the Screen Recording permission, usually).
    error: Option<String>,
    /// Listings finished so far.
    generation: u64,
    /// A listing is running, and whether another was asked for meanwhile.
    running: bool,
    again: bool,
    repaint: Option<eframe::egui::Context>,
}

static CATALOG: Mutex<Option<Catalog>> = Mutex::new(None);

fn with_catalog<T>(f: impl FnOnce(&mut Catalog) -> T) -> T {
    f(CATALOG.lock().unwrap().get_or_insert_with(Catalog::default))
}

/// Asks for a new listing, unless one is running (it then runs once more when that one ends).
fn refresh_catalog() {
    let start = with_catalog(|c| {
        c.again = c.running;
        !std::mem::replace(&mut c.running, true)
    });
    if !start {
        return;
    }
    let spawned = thread::Builder::new().name("capture-sources".into()).spawn(|| {
        loop {
            let listing = sck::content(true).map(|content| (sources_of(&content), audio_apps_of(&content)));
            let (again, repaint) = with_catalog(|c| {
                match listing {
                    Ok((sources, apps)) => (c.sources, c.apps, c.error) = (sources, apps, None),
                    Err(e) => (c.sources, c.apps, c.error) = (Vec::new(), Vec::new(), Some(e)),
                }
                c.generation += 1;
                c.running = std::mem::take(&mut c.again);
                (c.running, c.repaint.clone())
            });
            if let Some(ctx) = repaint {
                ctx.request_repaint();
            }
            if !again {
                break;
            }
        }
    });
    if spawned.is_err() {
        with_catalog(|c| c.running = false);
    }
}

/// The interface is repainted with `ctx` when a listing is ready.
pub fn set_listing_repaint(ctx: eframe::egui::Context) {
    with_catalog(|c| c.repaint = Some(ctx));
}

/// How many listings have finished, and why the last one failed, if it did.
pub fn listing() -> (u64, Option<String>) {
    with_catalog(|c| (c.generation, c.error.clone()))
}

/// The displays and windows of the last listing, without asking for a new one.
pub fn listed_sources() -> Vec<Source> {
    with_catalog(|c| c.sources.clone())
}

/// The applications of the last listing, without asking for a new one.
pub fn listed_audio_apps() -> Vec<AudioApp> {
    with_catalog(|c| c.apps.clone())
}

/// The last listing's displays and windows; a newer listing is asked for (see `Catalog`).
pub fn list_sources() -> Vec<Source> {
    refresh_catalog();
    listed_sources()
}

/// The last listing's applications; a newer listing is asked for (see `Catalog`).
pub fn list_audio_apps() -> Vec<AudioApp> {
    refresh_catalog();
    listed_audio_apps()
}

/// Whether process `pid` still runs: an application with its window minimized or closed plays on,
/// with none on screen to list.
pub fn app_running(pid: u32, _exe: &str) -> bool {
    // Signal 0 only asks.
    i32::try_from(pid).is_ok_and(|pid| unsafe { libc::kill(pid, 0) } == 0)
}

/// The process of the application called `name`, if it runs. The last listing may be from before it
/// was opened or started again, and leaves out one without a window on screen.
pub fn audio_app(name: &str) -> Option<u32> {
    let listed = list_audio_apps().into_iter().find(|a| a.exe.eq_ignore_ascii_case(name) && app_running(a.pid, name)).map(|a| a.pid);
    listed.or_else(|| running_application(name))
}

fn running_application(name: &str) -> Option<u32> {
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    let app = apps.iter().find(|a| a.localizedName().is_some_and(|n| n.to_string().eq_ignore_ascii_case(name)))?;
    u32::try_from(app.processIdentifier()).ok()
}

/// Waits for a listing and hands back its displays and windows, or why there are none: for the
/// self-test, which has no interface to keep responsive.
pub fn list_sources_now() -> Result<Vec<Source>, String> {
    let content = sck::content(true)?;
    Ok(sources_of(&content))
}

/// Displays first (the main one first, sized in pixels), then the windows on screen, without
/// Obs Lite's own.
fn sources_of(content: &Objc<objc2_screen_capture_kit::SCShareableContent>) -> Vec<Source> {
    let mut out = Vec::new();
    let main = unsafe { CGMainDisplayID() };
    let mut displays: Vec<_> = unsafe { content.0.displays() }.iter().collect();
    displays.sort_by_key(|d| unsafe { d.displayID() } != main);
    for (i, d) in displays.iter().enumerate() {
        let id = unsafe { d.displayID() };
        let (w, h) = display_pixels(id).unwrap_or_else(|| unsafe { (d.width() as usize, d.height() as usize) });
        out.push(Source {
            id: SourceId::Monitor(id as isize),
            label: tr!("Pantalla {} ({}×{}) {}", "Display {} ({}×{}) {}", i + 1, w, h, "").trim_end().to_string(),
        });
    }
    for (window, app, title) in windows(content) {
        // app.rs finds a saved window again by the application after the last " — ".
        out.push(Source { id: SourceId::Window(unsafe { window.windowID() } as isize), label: format!("{title} — {app}") });
    }
    out
}

/// A display's size in pixels, as it is captured (ScreenCaptureKit gives it in points, half
/// that on a Retina display).
fn display_pixels(display: u32) -> Option<(usize, usize)> {
    let mode = unsafe { CGDisplayCopyDisplayMode(display) };
    if mode.is_null() {
        return None;
    }
    let size = unsafe { (CGDisplayModeGetPixelWidth(mode), CGDisplayModeGetPixelHeight(mode)) };
    unsafe { CGDisplayModeRelease(mode) };
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// Normal windows on screen with a title, and their application's name, without Obs Lite's.
fn windows(content: &Objc<objc2_screen_capture_kit::SCShareableContent>) -> Vec<(objc2::rc::Retained<objc2_screen_capture_kit::SCWindow>, String, String)> {
    let own = std::process::id() as i32;
    let mut out = Vec::new();
    for window in unsafe { content.0.windows() }.iter() {
        let (Some(title), Some(app)) = (unsafe { window.title() }, unsafe { window.owningApplication() }) else { continue };
        let title = title.to_string();
        if title.trim().is_empty() || unsafe { window.windowLayer() } != 0 || !unsafe { window.isOnScreen() } || unsafe { app.processID() } == own {
            continue;
        }
        let name = unsafe { app.applicationName() }.to_string();
        out.push((window, name, title));
    }
    out
}

/// Whether the window is still open.
pub fn window_open(id: isize) -> bool {
    window_info(id, |_| ()).is_some()
}

/// The process a window belongs to.
pub fn window_owner(id: isize) -> Option<u32> {
    window_info(id, |info| {
        let number = unsafe { CFDictionaryGetValue(info, kCGWindowOwnerPID) };
        let mut pid = 0i32;
        // kCFNumberSInt32Type.
        let read = !number.is_null() && unsafe { CFNumberGetValue(number, 3, (&raw mut pid).cast()) };
        u32::try_from(pid).ok().filter(|&pid| read && pid != 0)
    })?
}

/// What `read` takes from the system's description of the window, if it is open.
fn window_info<T>(id: isize, read: impl FnOnce(*const std::ffi::c_void) -> T) -> Option<T> {
    let id = u32::try_from(id).ok()?;
    // kCGWindowListOptionIncludingWindow: the window itself, if it exists.
    let list = unsafe { CGWindowListCopyWindowInfo(1 << 3, id) };
    if list.is_null() {
        return None;
    }
    let info = (unsafe { CFArrayGetCount(list) } > 0).then(|| read(unsafe { CFArrayGetValueAtIndex(list, 0) }));
    unsafe { CFRelease(list) };
    info
}

/// Applications with a window on screen (one entry each), without Obs Lite.
fn audio_apps_of(content: &Objc<objc2_screen_capture_kit::SCShareableContent>) -> Vec<AudioApp> {
    let mut apps: Vec<AudioApp> = Vec::new();
    for (window, name, title) in windows(content) {
        let Some(app) = (unsafe { window.owningApplication() }) else { continue };
        if !apps.iter().any(|a| a.exe.eq_ignore_ascii_case(&name)) {
            apps.push(AudioApp { pid: unsafe { app.processID() } as u32, exe: name, title });
        }
    }
    apps
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGWindowOwnerPID: *const std::ffi::c_void;
    fn CGMainDisplayID() -> u32;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *const std::ffi::c_void;
    fn CGDisplayCopyDisplayMode(display: u32) -> *const std::ffi::c_void;
    fn CGDisplayModeGetPixelWidth(mode: *const std::ffi::c_void) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: *const std::ffi::c_void) -> usize;
    fn CGDisplayModeRelease(mode: *const std::ffi::c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayGetCount(array: *const std::ffi::c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const std::ffi::c_void, index: isize) -> *const std::ffi::c_void;
    fn CFDictionaryGetValue(dictionary: *const std::ffi::c_void, key: *const std::ffi::c_void) -> *const std::ffi::c_void;
    fn CFNumberGetValue(number: *const std::ffi::c_void, kind: isize, value: *mut std::ffi::c_void) -> bool;
    fn CFRelease(object: *const std::ffi::c_void);
}

/// A captured frame kept for screenshots: ScreenCaptureKit only sends frames when something
/// changes.
struct Frame(CFRetained<CVPixelBuffer>);
// Pixel buffers may be read from any thread.
unsafe impl Send for Frame {}

/// The rows of `frame`, while locked for reading.
fn with_rows<T>(frame: &CVPixelBuffer, read: impl FnOnce(FrameRef) -> T) -> Option<T> {
    unsafe {
        if CVPixelBufferLockBaseAddress(frame, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let base = CVPixelBufferGetBaseAddress(frame) as *const u8;
        let (width, height, stride) = (CVPixelBufferGetWidth(frame), CVPixelBufferGetHeight(frame), CVPixelBufferGetBytesPerRow(frame));
        let result = (!base.is_null() && stride >= width * 4 && height > 0).then(|| {
            let data = std::slice::from_raw_parts(base, stride * (height - 1) + width * 4);
            read(FrameRef { data, size: (width as u32, height as u32), stride })
        });
        CVPixelBufferUnlockBaseAddress(frame, CVPixelBufferLockFlags::ReadOnly);
        result
    }
}

fn frame_size(frame: &CVPixelBuffer) -> Size {
    (CVPixelBufferGetWidth(frame) as u32, CVPixelBufferGetHeight(frame) as u32)
}

/// State shared between the capture, the audio mixer and the UI (as on the other platforms).
pub struct Shared {
    pub preview: Mutex<Option<PreviewFrame>>,
    /// Width in screen pixels the preview is drawn at; frames are scaled down to it, not further.
    pub preview_width: AtomicUsize,
    /// Set while the window is not shown: nothing would draw the preview, so no preview pictures
    /// are made.
    pub preview_hidden: AtomicBool,
    pub frames: AtomicU64,
    /// Drives video and audio timestamps. A pause leaves it running: only the file leaves it out.
    pub clock: Arc<Clock>,
    /// Set once the encoder is running and the clock has started.
    pub encoder_ready: Arc<AtomicBool>,
    pub encoder: Mutex<Option<Encoder>>,
    /// The recording file and replay buffer; they can be turned on before the encoder exists.
    pub outputs: Arc<Mutex<Outputs>>,
    /// Capture size and encoded size, known once the encoder exists.
    pub sizes: Mutex<Option<(Size, Size)>>,
    /// The size the recording was set up for, known once the encoder exists.
    pub recorded_area: Mutex<Option<Size>>,
    last_frame: Mutex<Option<Frame>>,
    finished: AtomicBool,
    error: Mutex<Option<String>>,
    repaint: Option<eframe::egui::Context>,
}

impl Shared {
    fn new(repaint: Option<eframe::egui::Context>) -> Self {
        Self {
            preview: Mutex::new(None),
            preview_width: AtomicUsize::new(PREVIEW_DEFAULT_WIDTH),
            preview_hidden: AtomicBool::new(false),
            frames: AtomicU64::new(0),
            clock: Arc::new(Clock::new()),
            encoder_ready: Arc::new(AtomicBool::new(false)),
            encoder: Mutex::new(None),
            outputs: Arc::default(),
            sizes: Mutex::new(None),
            recorded_area: Mutex::new(None),
            last_frame: Mutex::new(None),
            finished: AtomicBool::new(false),
            error: Mutex::new(None),
            repaint,
        }
    }

    /// The capture ended, `error` saying why if it failed.
    fn finish(&self, error: Option<String>) {
        if let Some(e) = error {
            self.error.lock().unwrap().get_or_insert(e);
        }
        self.finished.store(true, Ordering::Release);
        if let Some(ctx) = &self.repaint {
            ctx.request_repaint();
        }
    }
}

/// What is done with each frame.
struct Handler {
    shared: Arc<Shared>,
    record: Option<RecordConfig>,
    fps: u32,
    preview_interval: Option<Duration>,
    next_preview: Option<Instant>,
}

impl Handler {
    fn on_frame(&mut self, frame: &CVPixelBuffer) -> Result<(), String> {
        let shared = self.shared.clone();
        let size = frame_size(frame);
        if size.0 < 2 || size.1 < 2 {
            return Ok(());
        }
        shared.frames.fetch_add(1, Ordering::Relaxed);
        *shared.last_frame.lock().unwrap() = Some(Frame(unsafe { CFRetained::retain(frame.into()) }));
        let preview = self.preview_due(size);
        if self.record.is_none() && preview.is_none() {
            return Ok(());
        }
        if self.record.is_some() {
            self.ensure_encoder(size)?;
            // Handed over in GPU memory, not read here.
            if let Some(enc) = shared.encoder.lock().unwrap().as_ref() {
                enc.push_frame(frame);
            }
        }
        // Only the preview reads the pixels, and only when one is due.
        if let Some((pw, ph)) = preview {
            with_rows(frame, |rows| {
                let rgba = downscale(rows.data, (size.0 as usize, size.1 as usize), rows.stride, (pw as usize, ph as usize));
                show_preview(&shared, (pw, ph), rgba);
            });
        }
        Ok(())
    }

    /// Makes the encoder, if there is none yet, for `size` frames.
    fn ensure_encoder(&mut self, size: Size) -> Result<(), String> {
        if self.shared.encoder.lock().unwrap().is_some() {
            return Ok(());
        }
        let rec = self.record.as_ref().ok_or("not recording")?;
        let (origin, input) = match crate::capture::recorded_area(rec.region, size)? {
            Some(r) => ((r.x, r.y), (r.width, r.height)),
            None => ((0, 0), (size.0 & !1, size.1 & !1)),
        };
        let output = rec.resolution.apply(input);
        let fps = crate::config::fitting_fps(self.fps, output);
        let settings = EncoderSettings {
            origin,
            input,
            output,
            fps,
            bitrate: rec.quality.bitrate(output.0, output.1, fps),
            audio_tracks: rec.audio_tracks,
            overlay: rec.overlay,
        };
        let shared = &self.shared;
        let encoder = Encoder::new(settings, shared.clock.clone(), shared.encoder_ready.clone(), shared.outputs.clone())?;
        if let Some(camera) = &rec.camera {
            crate::camera::first_overlay(camera, &encoder);
        }
        *shared.sizes.lock().unwrap() = Some((input, output));
        *shared.recorded_area.lock().unwrap() = Some(input);
        *shared.encoder.lock().unwrap() = Some(encoder);
        Ok(())
    }

    /// The size to make a preview picture of a `size` frame at, if one is due.
    fn preview_due(&mut self, size: Size) -> Option<Size> {
        let interval = self.preview_interval?;
        if self.shared.preview_hidden.load(Ordering::Relaxed) {
            return None;
        }
        self.next_preview = Some(crate::capture::next_preview_deadline(Instant::now(), self.next_preview, interval, self.fps)?);
        let (w, h) = (size.0 as usize, size.1 as usize);
        let pw = self.shared.preview_width.load(Ordering::Relaxed).clamp(64.min(w), w);
        Some((pw as u32, (h * pw / w).max(1) as u32))
    }
}

/// Shows an RGBA preview picture of `size`.
fn show_preview(shared: &Shared, (w, h): Size, rgba: Vec<u8>) {
    let mut preview = shared.preview.lock().unwrap();
    let seq = preview.as_ref().map_or(0, |p| p.seq + 1);
    *preview = Some(PreviewFrame { size: [w as usize, h as usize], rgba, seq });
    drop(preview);
    if let Some(ctx) = &shared.repaint {
        crate::capture::repaint_for_picture(ctx);
    }
}

/// The picture of a screen sample, if it holds a new one (not an idle or blank frame).
fn picture(sample: &CMSampleBuffer) -> Option<CFRetained<CVPixelBuffer>> {
    // The key is an NSString, the same object as a CFString.
    let key: &CFString = unsafe { &*(SCStreamFrameInfoStatus as *const objc2_foundation::NSString as *const CFString) };
    let status = super::attachment(sample, key)?.downcast::<CFNumber>().ok()?.as_i64()?;
    if status != SCFrameStatus::Complete.0 as i64 && status != SCFrameStatus::Started.0 as i64 {
        return None;
    }
    unsafe { sample.image_buffer() }
}

pub struct Session {
    pub shared: Arc<Shared>,
    /// Starts the stream (ScreenCaptureKit may ask the user for permission first), then waits.
    thread: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

impl Session {
    pub fn start(opts: SessionOptions, repaint: Option<eframe::egui::Context>) -> Result<Self, String> {
        let shared = Arc::new(Shared::new(repaint));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = thread::Builder::new()
            .name("capture".into())
            .spawn({
                let (shared, stop) = (shared.clone(), stop.clone());
                move || {
                    let result = run(opts, &shared, &stop);
                    shared.finish(result.err());
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { shared, thread: Some(thread), stop })
    }

    /// The capture ended: the source went away, or ScreenCaptureKit failed.
    pub fn is_finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
    }

    /// Size of the source, once a frame has arrived.
    pub fn source_size(&self) -> Option<(u32, u32)> {
        self.shared.last_frame.lock().unwrap().as_ref().map(|f| frame_size(&f.0))
    }

    /// The size the recording was set up for, once its encoder exists.
    pub fn recorded_area(&self) -> Option<Size> {
        *self.shared.recorded_area.lock().unwrap()
    }

    /// The newest captured frame as RGBA pixels: (width, height, pixels).
    pub fn snapshot(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let last = self.shared.last_frame.lock().unwrap();
        let none = || tr!("todavía no hay imagen de la fuente", "there is no image from the source yet").to_owned();
        let frame = last.as_ref().ok_or_else(none)?;
        with_rows(&frame.0, |rows| (rows.size.0, rows.size.1, bgra_to_rgba(rows.data, rows.size.0 as usize, rows.size.1 as usize, rows.stride)))
            .ok_or_else(none)
    }

    /// Stops capturing and hands back the encoder (if recording) so it can be finalized.
    /// The error is whatever made the capture end, if anything.
    pub fn stop(mut self) -> (Option<Encoder>, Option<String>) {
        self.halt();
        let error = self.shared.error.lock().unwrap().take();
        (self.shared.encoder.lock().unwrap().take(), error)
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.halt();
    }
}

/// What a source is captured as: its filter and its size in pixels.
fn filter_for(source: SourceId) -> Result<(Objc<SCContentFilter>, Size), String> {
    let content = sck::content(true)?;
    let gone = || tr!("la fuente ya no está disponible", "the source is no longer available").to_owned();
    let filter = match source {
        SourceId::Monitor(id) => {
            let display = unsafe { content.0.displays() }.iter().find(|d| unsafe { d.displayID() } as isize == id).ok_or_else(gone)?;
            // Obs Lite's own windows are left in: they are what the user sees on that screen.
            unsafe { SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &display, &NSArray::new()) }
        }
        SourceId::Window(id) => {
            let window = unsafe { content.0.windows() }.iter().find(|w| unsafe { w.windowID() } as isize == id).ok_or_else(gone)?;
            unsafe { SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window) }
        }
    };
    let rect = unsafe { filter.contentRect() };
    let scale = f64::from(unsafe { filter.pointPixelScale() }).max(1.0);
    let size = ((rect.size.width * scale).round() as u32, (rect.size.height * scale).round() as u32);
    if size.0 < 2 || size.1 < 2 {
        return Err(gone());
    }
    Ok((Objc(filter), size))
}

/// Captures until asked to stop or the stream stops by itself.
fn run(opts: SessionOptions, shared: &Arc<Shared>, stop: &AtomicBool) -> Result<(), String> {
    let (filter, size) = filter_for(opts.source)?;
    let fps = opts.fps.max(1);
    let config = unsafe { SCStreamConfiguration::new() };
    unsafe {
        config.setWidth(size.0 as usize);
        config.setHeight(size.1 as usize);
        config.setMinimumFrameInterval(CMTime { value: 1, timescale: fps as i32, flags: CMTimeFlags::Valid, epoch: 0 });
        config.setPixelFormat(kCVPixelFormatType_32BGRA);
        config.setShowsCursor(opts.cursor);
        // Frames are held for the encoder (`encoder::QUEUED_FRAMES` and the newest) and for
        // screenshots while new ones come; 8 is the most ScreenCaptureKit allows.
        config.setQueueDepth(QUEUE_DEPTH);
        config.setColorSpaceName(&CFString::from_static_str("kCGColorSpaceSRGB"));
        config.setIgnoreShadowsSingleWindow(true);
    }
    let handler = Arc::new(Mutex::new(Handler {
        shared: shared.clone(),
        record: opts.record,
        fps,
        preview_interval: (opts.preview_fps > 0).then(|| Duration::from_secs_f64(1.0 / opts.preview_fps as f64)),
        next_preview: None,
    }));
    let window = match opts.source {
        SourceId::Window(id) => Some(id),
        SourceId::Monitor(_) => None,
    };
    let on_sample = {
        let (handler, shared) = (handler.clone(), shared.clone());
        move |sample: &CMSampleBuffer, kind: SCStreamOutputType| {
            if kind != SCStreamOutputType::Screen || shared.finished.load(Ordering::Acquire) {
                return;
            }
            let Some(frame) = picture(sample) else { return };
            if let Err(e) = handler.lock().unwrap().on_frame(&frame) {
                shared.finish(Some(e));
            }
        }
    };
    let on_stop = {
        let shared = shared.clone();
        // A closed window is the source going away, not a failure.
        move |why: String, _| shared.finish(window.is_none_or(window_open).then_some(why))
    };
    let stream = sck::Stream::start(&filter.0, &config, &[SCStreamOutputType::Screen], on_sample, on_stop)?;
    while !stop.load(Ordering::Acquire) && !shared.finished.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(50));
    }
    drop(stream);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_application_is_found_by_its_name() {
        assert_eq!(running_application("no such application"), None);
        for name in NSWorkspace::sharedWorkspace().runningApplications().iter().filter_map(|a| a.localizedName()) {
            assert!(running_application(&name.to_string()).is_some(), "{name}");
        }
    }

    #[test]
    fn the_process_of_a_window_is_read() {
        assert_eq!(window_owner(-1), None);
        // Any window: the desktop itself has some.
        if let Some(window) = (1..5000).find(|&id| window_open(id)) {
            assert!(window_owner(window).is_some(), "window {window}");
        }
    }

    #[test]
    fn a_window_that_does_not_exist_is_not_open() {
        assert!(!window_open(0));
        assert!(!window_open(-1));
        assert!(!window_open(u32::MAX as isize));
    }
}
