//! Webcam capture through the Camera portal: it grants access (asking the user if needed) and
//! hands over a PipeWire connection that only shows cameras, read with GStreamer.

use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ashpd::desktop::camera::Camera;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;

use crate::camera::{CameraDevice, CameraFrame, CameraShared};
use crate::i18n::tr;

/// Set once the user has let obs-lite use the cameras in this run.
static GRANTED: AtomicBool = AtomicBool::new(false);

/// Access to the cameras (asking the user if needed), or `None` if there is none.
fn open() -> Result<Option<OwnedFd>, String> {
    pollster::block_on(async {
        let camera = Camera::new().await?;
        camera.request_access(Default::default()).await?.response()?;
        GRANTED.store(true, Ordering::Relaxed);
        if !camera.is_present().await? {
            return Ok(None);
        }
        Ok(Some(camera.open_pipe_wire_remote(Default::default()).await?))
    })
    .map_err(access_error)
}

/// What to tell the user when the portal gives no access. It answers "cancelled" both when
/// the user denies access and when the desktop refuses to ask (GNOME only lets the focused
/// app ask, so a camera started while another dialog is open gets no answer).
fn access_error(e: ashpd::Error) -> String {
    match e {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => tr!(
            "no se concedió acceso a la cámara; elígela de nuevo o permítelo en los ajustes de privacidad del sistema",
            "camera access was not granted; choose the camera again, or allow it in the system's privacy settings"
        )
        .to_owned(),
        e => e.to_string(),
    }
}

/// Whether there is a camera, without asking the user for access.
fn present() -> bool {
    pollster::block_on(async { Camera::new().await?.is_present().await }).unwrap_or(false)
}

/// Cameras on a portal connection, identified by their PipeWire node name.
fn devices_on(fd: &OwnedFd) -> Vec<CameraDevice> {
    let Some(provider) = gst::DeviceProviderFactory::by_name("pipewiredeviceprovider") else { return Vec::new() };
    if closed(fd) {
        return Vec::new();
    }
    // The provider is one for the whole process: the portal's connection, closed once listed,
    // is not left on it.
    provider.set_property("fd", fd.as_raw_fd());
    if provider.start().is_err() {
        provider.set_property("fd", -1i32);
        return Vec::new();
    }
    let devices = provider.devices();
    provider.stop();
    provider.set_property("fd", -1i32);
    // The provider may report a camera more than once.
    let mut cameras: Vec<CameraDevice> = Vec::new();
    for device in devices.iter().filter(|d| d.has_classes("Video/Source")) {
        let Some(node) = device.properties().and_then(|p| p.get::<String>("node.name").ok()) else { continue };
        if !cameras.iter().any(|c| c.id == node) {
            cameras.push(CameraDevice { id: node, name: device.display_name().to_string() });
        }
    }
    cameras
}

/// Whether PipeWire's end of a connection is already gone. The provider sometimes waited for an
/// answer on one forever (the hang-up coming, it seems, before it listened); it hung the tests.
fn closed(fd: &OwnedFd) -> bool {
    // A look at what is waiting, without taking it or waiting for it: a closed end reads as 0
    // bytes, an open one has nothing yet.
    let mut byte = [std::mem::MaybeUninit::uninit()];
    match socket2::SockRef::from(fd).recv_with_flags(&mut byte, libc::MSG_PEEK | libc::MSG_DONTWAIT) {
        Ok(n) => n == 0,
        Err(e) => !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted),
    }
}

/// Video capture devices. Until the user grants access, which the portal asks only when a
/// camera is chosen, this is a single entry for the default camera (id "").
/// Called from the window when its menu opens: the portal is waited for a moment at most, as it
/// asks the user again when access was taken back since, and its calls have no time limit.
pub fn list_devices() -> Vec<CameraDevice> {
    super::within(std::time::Duration::from_secs(2), list_now).unwrap_or_default()
}

fn list_now() -> Vec<CameraDevice> {
    if gst::init().is_err() {
        return Vec::new();
    }
    if !GRANTED.load(Ordering::Relaxed) {
        let default = CameraDevice { id: String::new(), name: tr!("Cámara", "Camera").to_owned() };
        return if present() { vec![default] } else { Vec::new() };
    }
    match open() {
        Ok(Some(fd)) => devices_on(&fd),
        _ => Vec::new(),
    }
}

/// Opening asks the user, through the camera portal, for access (once per run).
pub const OPENING_ASKS_USER: bool = true;

/// Captures from `device` (the default camera if empty) until asked to stop, handing every
/// picture to `shared`.
pub fn capture(device: &str, shared: &CameraShared, repaint: Option<&eframe::egui::Context>) -> Result<(), String> {
    gst::init().map_err(|e| e.to_string())?;
    let fd = open()?;
    // Allowed, also when it is not plugged in: it is looked for again.
    shared.set_opened();
    let fd = fd.ok_or_else(|| tr!("cámara no encontrada", "camera not found").to_owned())?;
    // Removed while the user was being asked: nothing to start.
    if shared.stopped() {
        return Ok(());
    }
    let pipeline = gst::parse::launch(&format!(
        "pipewiresrc name=src fd={fd} ! videoconvert name=convert ! video/x-raw,format=BGRA ! appsink name=sink max-buffers=1 drop=true sync=false",
        fd = fd.as_raw_fd()
    ))
    .map_err(|e| e.to_string())?
    .downcast::<gst::Pipeline>()
    .map_err(|_| "not a pipeline".to_owned())?;
    if let Some(src) = pipeline.by_name("src") {
        if !device.is_empty() {
            src.set_property("target-object", device);
            // With it unplugged, PipeWire would hand over another camera: the built-in one was
            // turned on, and recorded in its place.
            src.set_property("stream-properties", gst::Structure::builder("props").field("node.dont-fallback", "true").build());
        }
        end_on_disconnect(&src);
    }
    let sink = pipeline.by_name("sink").and_then(|e| e.downcast::<gst_app::AppSink>().ok()).ok_or("no sink")?;
    // Pictures not needed are dropped before they are converted, not after.
    let gate = Arc::new(Gate::default());
    if let Some(pad) = pipeline.by_name("convert").and_then(|c| c.static_pad("sink")) {
        let gate = gate.clone();
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            if gate.pass(Instant::now()) { gst::PadProbeReturn::Ok } else { gst::PadProbeReturn::Drop }
        });
    }
    super::encoder::play(&pipeline)?;
    let bus = pipeline.bus().ok_or("no bus")?;
    let mut result = Ok(());
    while !shared.stopped() {
        // Looked at again at least every 100 ms (the wait for a picture below).
        gate.set_gap(shared.picture_gap());
        if let Some(message) = bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos]) {
            if let gst::MessageView::Error(e) = message.view() {
                result = Err(e.error().to_string());
            }
            break;
        }
        let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(100)) else { continue };
        if let Some(frame) = to_frame(&sample) {
            shared.deliver(frame, repaint);
        }
    }
    // Releases the camera (its light goes off).
    let _ = pipeline.set_state(gst::State::Null);
    result
}

/// Lets through only pictures at least `gap` apart (all of them while it is zero).
#[derive(Default)]
pub(super) struct Gate {
    gap_ns: AtomicU64,
    last: Mutex<Option<Instant>>,
}

impl Gate {
    pub(super) fn set_gap(&self, gap: Duration) {
        self.gap_ns.store(u64::try_from(gap.as_nanos()).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// Whether a picture that came `now` goes on.
    pub(super) fn pass(&self, now: Instant) -> bool {
        let gap = Duration::from_nanos(self.gap_ns.load(Ordering::Relaxed));
        let mut last = self.last.lock().unwrap();
        if last.is_some_and(|last| now.saturating_duration_since(last) < gap) {
            return false;
        }
        *last = Some(now);
        true
    }
}

/// Has an unplugged camera end the stream (otherwise its last picture stays, frozen), where
/// pipewiresrc can say so (PipeWire 1.2 and later): asking an older one would keep the camera
/// from starting at all.
fn end_on_disconnect(src: &gst::Element) {
    if src.has_property("on-disconnect") {
        src.set_property_from_str("on-disconnect", "error");
    }
}

/// A BGRA sample as a tightly packed camera picture.
fn to_frame(sample: &gst::Sample) -> Option<CameraFrame> {
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(sample.buffer()?, &info).ok()?;
    let (width, height) = (info.width(), info.height());
    let bgra = pack(frame.plane_data(0).ok()?, frame.plane_stride()[0] as usize, width, height)?;
    Some(CameraFrame { width, height, bgra })
}

/// Drops the padding at the end of each row of a 4-byte-per-pixel picture. Row by row into a
/// buffer of the picture's size: collected byte by byte, it took four times as long, for every
/// picture the camera sends.
fn pack(data: &[u8], stride: usize, width: u32, height: u32) -> Option<Vec<u8>> {
    let row = width as usize * 4;
    if stride < row || data.len() < stride * (height as usize).saturating_sub(1) + row {
        return None;
    }
    let mut packed = Vec::with_capacity(row * height as usize);
    for r in data.chunks(stride).take(height as usize) {
        packed.extend_from_slice(&r[..row]);
    }
    Some(packed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_lets_through_pictures_at_least_its_gap_apart() {
        let gate = Gate::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        // A camera at 30 fps.
        let passed = |gate: &Gate, from: u64| (from..from + 30).filter(|i| gate.pass(t + ms(i * 100 / 3))).count();
        assert_eq!(passed(&gate, 0), 30, "no gap: all of them");
        gate.set_gap(ms(100));
        let some = passed(&gate, 30);
        assert!((7..=10).contains(&some), "{some} a second with a 100 ms gap");
        gate.set_gap(Duration::ZERO);
        assert_eq!(passed(&gate, 60), 30, "recording: all of them again");
    }

    #[test]
    fn listing_cameras_leaves_no_closed_connection_on_the_shared_provider() {
        let _provider = super::super::DEVICE_PROVIDER_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        gst::init().unwrap();
        // Where GStreamer's PipeWire plugin is installed, including Linux CI.
        let Some(provider) = gst::DeviceProviderFactory::by_name("pipewiredeviceprovider") else { return };
        // A disconnected socket stands in for a portal connection that failed. The provider
        // itself sometimes waited forever on one (when the hang-up came before it listened), so
        // it is not given one.
        let (connection, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(peer);
        devices_on(&OwnedFd::from(connection));
        // The provider is one for the whole process: whatever lists devices next would use it.
        assert_eq!(provider.property::<i32>("fd"), -1);
    }

    #[test]
    fn a_connection_is_closed_only_once_its_other_end_is() {
        use std::io::Write;
        let (connection, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        let connection = OwnedFd::from(connection);
        assert!(!closed(&connection), "open, nothing sent yet");
        (&peer).write_all(b"x").unwrap();
        assert!(!closed(&connection), "open, with something to read");
        assert!(!closed(&connection), "the look took nothing away");
        let (connection, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(peer);
        assert!(closed(&OwnedFd::from(connection)));
    }

    #[test]
    fn denied_access_says_how_to_allow_it() {
        // Other tests change the language.
        let _language = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let message = access_error(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled));
        assert!(message.contains("privacy") || message.contains("privacidad"), "{message}");
    }

    #[test]
    fn an_older_pipewiresrc_without_on_disconnect_still_starts() {
        gst::init().unwrap();
        // PipeWire before 1.2 (Ubuntu 24.04 has 1.0) has no such property; any element without
        // it stands in for its pipewiresrc. Asking for it anyway failed to make the pipeline.
        let old = gst::ElementFactory::make("identity").build().unwrap();
        end_on_disconnect(&old);
    }

    #[test]
    fn row_padding_is_dropped() {
        // 2x2 pixels, rows padded to 12 bytes; the last row may come without its padding.
        let data = [[1u8; 8].as_slice(), &[0; 4], &[2; 8]].concat();
        assert_eq!(pack(&data, 12, 2, 2), Some([[1u8; 8], [2; 8]].concat()));
        assert_eq!(pack(&data, 8, 3, 2), None);
        assert_eq!(pack(&data[..15], 12, 2, 2), None);
    }
}
