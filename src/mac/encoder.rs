//! H.264 with VideoToolbox and AAC with AudioToolbox, producing constant-frame-rate packets for
//! the shared outputs (`media`), written by `fmp4`.
//!
//! ScreenCaptureKit only sends frames when the picture changes, so, as on the other platforms,
//! each captured frame is drawn once into a picture in memory and a producer thread hands the
//! newest picture (with the webcam on top) to the encoder every 1/fps of recording time. The
//! encoder reads the picture in place (it is wrapped, not copied), and converts and scales it
//! itself, on the GPU's media engine where there is one.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use objc2_audio_toolbox::{
    AudioConverterDispose, AudioConverterFillComplexBuffer, AudioConverterGetProperty, AudioConverterNew, AudioConverterPrimeInfo,
    AudioConverterRef, AudioConverterSetProperty, kAudioConverterEncodeBitRate, kAudioConverterPrimeInfo,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioStreamPacketDescription, kAudioFormatFlagIsPacked,
    kAudioFormatFlagIsSignedInteger, kAudioFormatLinearPCM, kAudioFormatMPEG4AAC,
};
use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{
    CMSampleBuffer, CMTime, CMTimeFlags, kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms, kCMSampleAttachmentKey_NotSync,
    kCMTimeInvalid, kCMVideoCodecType_H264,
};
use objc2_core_video::{CVPixelBuffer, CVPixelBufferCreateWithBytes, kCVPixelFormatType_32BGRA, kCVReturnSuccess};
use objc2_video_toolbox::{
    VTCompressionSession, VTEncodeInfoFlags, VTSessionCopyProperty, VTSessionSetProperty, kVTCompressionPropertyKey_AllowFrameReordering,
    kVTCompressionPropertyKey_AverageBitRate, kVTCompressionPropertyKey_ColorPrimaries, kVTCompressionPropertyKey_DataRateLimits,
    kVTCompressionPropertyKey_ExpectedFrameRate, kVTCompressionPropertyKey_MaxKeyFrameInterval,
    kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, kVTCompressionPropertyKey_ProfileLevel, kVTCompressionPropertyKey_RealTime,
    kVTCompressionPropertyKey_TransferFunction, kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder,
    kVTCompressionPropertyKey_YCbCrMatrix, kVTEncodeFrameOptionKey_ForceKeyFrame, kVTProfileLevel_H264_High_AutoLevel,
    kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder,
};

use super::fmp4::{self, Format};
use crate::audio::{CHANNELS, SAMPLE_RATE};
use crate::camera::{self, PixelRect, Place};
use crate::i18n::tr;
use crate::media::{self, Clock, Muxer, Packet, TICKS_PER_SECOND};

pub type Outputs = media::Outputs<Mp4>;
pub type PendingFile = media::PendingFile<Mp4>;

/// Frames handed to the encoder and not yet encoded it may fall behind by before frames are
/// dropped (and counted).
const QUEUED_FRAMES: u64 = 8;
/// Pictures drawn from captured frames: the queued ones, those being encoded and the newest.
const MAX_PICTURES: usize = QUEUED_FRAMES as usize + 4;
/// AAC bit rate.
const AAC_BITRATE: u32 = 192_000;
/// Samples in an AAC packet.
const AAC_FRAMES: usize = 1024;

pub struct EncoderSettings {
    /// Top-left corner of the recorded part of each frame (a region), and its size.
    pub origin: (u32, u32),
    pub input: (u32, u32),
    pub output: (u32, u32),
    pub fps: u32,
    pub bitrate: u32,
    pub audio: bool,
    /// Where the webcam goes, if there is one.
    pub overlay: Option<Place>,
}

/// A captured picture: rows of BGRA pixels `stride` bytes apart.
pub struct FrameRef<'a> {
    pub data: &'a [u8],
    pub size: (u32, u32),
    pub stride: usize,
}

/// A VideoToolbox session, used from the producer thread and the stopping one.
struct Session(CFRetained<VTCompressionSession>);
// VideoToolbox sessions may be used from any thread.
unsafe impl Send for Session {}
unsafe impl Sync for Session {}

/// What the encoder's output callback reaches.
struct Delivery {
    output: Arc<Mutex<Outputs>>,
    /// Frames handed to the encoder and not yet out of it.
    in_flight: AtomicU64,
}

struct Inner {
    /// Pictures drawn from captured frames (`input` sized), drawn on again once nothing reads
    /// them; the newest is what the producer hands over, without copying it.
    pictures: Mutex<Vec<Arc<Vec<u8>>>>,
    latest: Mutex<Option<Arc<Vec<u8>>>>,
    /// The webcam picture, already scaled, and where it goes.
    overlay: Mutex<Option<(Vec<u8>, PixelRect)>>,
    ready: AtomicBool,
    clock: Arc<Clock>,
    encoded: AtomicU64,
    lagged: AtomicU64,
    stop: AtomicBool,
    fps: u64,
    origin: (u32, u32),
    input: (u32, u32),
    session: Session,
    delivery: Arc<Delivery>,
}

pub struct Encoder {
    inner: Arc<Inner>,
    producer: Option<JoinHandle<()>>,
    audio: Option<Mutex<Aac>>,
    /// Where the webcam goes; it can move while recording (see `set_overlay_place`).
    overlay: Mutex<Option<Place>>,
    name: String,
}

impl Encoder {
    /// Creates the encoder and starts `clock` (setting `started`); from then on the clock
    /// drives both video and audio.
    pub fn new(s: EncoderSettings, clock: Arc<Clock>, started: Arc<AtomicBool>, outputs: Arc<Mutex<Outputs>>) -> Result<Self, String> {
        let fps = s.fps.max(1);
        let delivery = Arc::new(Delivery { output: outputs.clone(), in_flight: AtomicU64::new(0) });
        let session = h264_session(s.output, fps, s.bitrate, &delivery)?;
        let hardware = copy_property(&session.0, unsafe { kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder })
            .and_then(|v| v.downcast::<CFBoolean>().ok())
            .is_some_and(|b| b.as_bool());
        let name = if hardware { "VideoToolbox H.264 (hardware)" } else { "VideoToolbox H.264 (software)" }.to_owned();
        let audio = if s.audio {
            let aac = Aac::new()?;
            outputs.lock().unwrap().set_audio_format(Some(Format::Audio { config: aac_config(), bitrate: AAC_BITRATE }));
            Some(Mutex::new(aac))
        } else {
            None
        };
        let inner = Arc::new(Inner {
            pictures: Mutex::new(Vec::new()),
            latest: Mutex::new(None),
            overlay: Mutex::new(None),
            ready: AtomicBool::new(false),
            clock,
            encoded: AtomicU64::new(0),
            lagged: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            fps: fps as u64,
            origin: s.origin,
            input: s.input,
            session,
            delivery,
        });
        // Time starts now, so encoder start-up is not counted as lag.
        inner.clock.restart();
        started.store(true, Ordering::Release);
        let producer = thread::Builder::new()
            .name("video-frames".into())
            .spawn({
                let inner = inner.clone();
                move || produce_frames(&inner)
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { inner, producer: Some(producer), audio, overlay: Mutex::new(s.overlay), name })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Draws the recorded part of a captured frame onto a picture nothing reads, which becomes
    /// the newest. With none free (the encoder far behind) the frame is skipped.
    pub fn push_frame(&self, frame: &FrameRef) {
        let size = self.inner.input;
        let bytes = size.0 as usize * size.1 as usize * 4;
        let mut pictures = self.inner.pictures.lock().unwrap();
        let Some(free) = free_picture(&mut pictures, bytes) else { return };
        let picture = Arc::get_mut(&mut pictures[free]).expect("nothing else holds a free picture");
        copy_region(frame, self.inner.origin, picture, size);
        *self.inner.latest.lock().unwrap() = Some(pictures[free].clone());
        self.inner.ready.store(true, Ordering::Release);
    }

    /// Where a `camera`-sized webcam picture goes on the recording, if there is an overlay.
    pub fn overlay_rect(&self, camera: (u32, u32)) -> Option<PixelRect> {
        self.overlay.lock().unwrap().map(|place| camera::overlay_rect(self.inner.input, camera, place))
    }

    /// Moves or resizes the webcam on the recording: the next webcam picture goes to `place`.
    /// Each frame is composed afresh from the screen, so the old place leaves nothing behind.
    pub fn set_overlay_place(&self, place: Place) {
        if let Some(current) = self.overlay.lock().unwrap().as_mut() {
            *current = place;
        }
    }

    /// The camera stopped: its last picture is no longer put on the recording.
    pub fn clear_overlay(&self) {
        *self.inner.overlay.lock().unwrap() = None;
    }

    /// Takes a webcam picture (BGRA) already scaled to `rect` (see `overlay_rect`).
    pub fn push_overlay(&self, rect: PixelRect, pixels: &[u8]) {
        *self.inner.overlay.lock().unwrap() = Some((pixels.to_vec(), rect));
    }

    /// Interleaved 16-bit stereo PCM from the mixer.
    pub fn push_audio(&self, pcm: Vec<u8>) {
        let Some(aac) = &self.audio else { return };
        let packets = match aac.lock().unwrap().encode(&pcm) {
            Ok(packets) => packets,
            Err(e) => {
                self.inner.delivery.output.lock().unwrap().record_error(e);
                return;
            }
        };
        if !packets.is_empty() {
            self.inner.delivery.output.lock().unwrap().audio(packets);
        }
    }

    /// (frames encoded, frame slots skipped because the machine fell behind).
    pub fn stats(&self) -> (u64, u64) {
        (self.inner.encoded.load(Ordering::Relaxed), self.inner.lagged.load(Ordering::Relaxed))
    }

    /// Ends both streams, waiting for the encoder to hand over its last packets; what was being
    /// recorded still has to be finished.
    pub fn finish(mut self) -> Option<PendingFile> {
        self.stop();
        self.inner.delivery.output.lock().unwrap().take_file()
    }

    fn stop(&mut self) {
        let Some(producer) = self.producer.take() else { return };
        self.inner.stop.store(true, Ordering::Release);
        let _ = producer.join();
        // Hands over every frame still in the encoder, through the callback, before returning.
        let session = &self.inner.session.0;
        unsafe {
            session.complete_frames(kCMTimeInvalid);
            session.invalidate();
        }
        // The AAC encoder's last packets too.
        if let Some(aac) = &self.audio {
            let mut output = self.inner.delivery.output.lock().unwrap();
            match aac.lock().unwrap().finish() {
                Ok(packets) if !packets.is_empty() => output.audio(packets),
                Ok(_) => {}
                Err(e) => output.record_error(e),
            }
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.stop();
        if let Some(file) = self.inner.delivery.output.lock().unwrap().take_file() {
            let _ = file.finish();
        }
    }
}

fn number(value: i64) -> CFRetained<CFNumber> {
    CFNumber::new_i64(value)
}

fn set_property(session: &VTCompressionSession, key: &CFString, value: &CFType) -> Result<(), String> {
    let status = unsafe { VTSessionSetProperty(session, key, Some(value)) };
    if status == 0 { Ok(()) } else { Err(format!("VideoToolbox: {key} ({status})")) }
}

fn copy_property(session: &VTCompressionSession, key: &CFString) -> Option<CFRetained<CFType>> {
    let mut value: *const CFType = std::ptr::null();
    let status = unsafe { VTSessionCopyProperty(session, key, None, (&raw mut value).cast()) };
    let value = NonNull::new(value.cast_mut()).filter(|_| status == 0)?;
    Some(unsafe { CFRetained::from_raw(value) })
}

/// A hardware H.264 encoder (the software one where there is none) for `size` pictures: High
/// profile, no B-frames, a keyframe every 2 s, BT.709.
fn h264_session(size: (u32, u32), fps: u32, bitrate: u32, delivery: &Arc<Delivery>) -> Result<Session, String> {
    let spec = CFDictionary::<CFString, CFType>::from_slices(
        &[unsafe { kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder }],
        &[CFBoolean::new(true).as_ref()],
    );
    let mut session: *mut VTCompressionSession = std::ptr::null_mut();
    let status = unsafe {
        VTCompressionSession::create(
            None,
            size.0 as i32,
            size.1 as i32,
            kCMVideoCodecType_H264,
            Some(spec.as_opaque()),
            None,
            None,
            Some(encoded),
            Arc::as_ptr(delivery).cast_mut().cast(),
            NonNull::from(&mut session),
        )
    };
    let session = NonNull::new(session)
        .filter(|_| status == 0)
        .map(|s| Session(unsafe { CFRetained::from_raw(s) }))
        .ok_or_else(|| format!("{} ({status})", tr!("no se pudo crear el codificador H.264", "could not create the H.264 encoder")))?;
    let s = &session.0;
    let yes: &CFType = CFBoolean::new(true).as_ref();
    let no: &CFType = CFBoolean::new(false).as_ref();
    unsafe {
        set_property(s, kVTCompressionPropertyKey_RealTime, yes)?;
        set_property(s, kVTCompressionPropertyKey_AllowFrameReordering, no)?;
        set_property(s, kVTCompressionPropertyKey_ProfileLevel, kVTProfileLevel_H264_High_AutoLevel.as_ref())?;
        set_property(s, kVTCompressionPropertyKey_AverageBitRate, number(bitrate as i64).as_ref())?;
        // Peaks of at most 1.5 times the average over a second, as players' buffers expect.
        let limits = objc2_core_foundation::CFArray::<CFType>::from_retained_objects(&[
            CFRetained::<CFType>::from(number(bitrate as i64 * 3 / 2 / 8)),
            CFRetained::<CFType>::from(number(1)),
        ]);
        let _ = set_property(s, kVTCompressionPropertyKey_DataRateLimits, limits.as_ref());
        // A keyframe every 2 s: where a replay or a new recording can start.
        set_property(s, kVTCompressionPropertyKey_MaxKeyFrameInterval, number(fps as i64 * 2).as_ref())?;
        set_property(s, kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, number(2).as_ref())?;
        let _ = set_property(s, kVTCompressionPropertyKey_ExpectedFrameRate, number(fps as i64).as_ref());
        let _ = set_property(s, kVTCompressionPropertyKey_ColorPrimaries, objc2_core_video::kCVImageBufferColorPrimaries_ITU_R_709_2.as_ref());
        let _ = set_property(s, kVTCompressionPropertyKey_TransferFunction, objc2_core_video::kCVImageBufferTransferFunction_ITU_R_709_2.as_ref());
        let _ = set_property(s, kVTCompressionPropertyKey_YCbCrMatrix, objc2_core_video::kCVImageBufferYCbCrMatrix_ITU_R_709_2.as_ref());
        let status = s.prepare_to_encode_frames();
        if status != 0 {
            s.invalidate();
            return Err(format!("{} ({status})", tr!("el codificador H.264 no arrancó", "the H.264 encoder did not start")));
        }
    }
    Ok(session)
}

/// The encoder's output callback: one encoded frame (or none, if it was dropped).
unsafe extern "C-unwind" fn encoded(refcon: *mut c_void, _frame: *mut c_void, status: i32, _flags: VTEncodeInfoFlags, sample: *mut CMSampleBuffer) {
    // The session is invalidated before the encoder (and so this) goes away.
    let delivery = unsafe { &*(refcon as *const Delivery) };
    delivery.in_flight.fetch_sub(1, Ordering::AcqRel);
    if status != 0 {
        let e = format!("{} ({status})", tr!("el codificador H.264 falló", "the H.264 encoder failed"));
        delivery.output.lock().unwrap().record_error(e);
        return;
    }
    let Some(sample) = (unsafe { sample.as_ref() }) else { return };
    let Some(packet) = (unsafe { video_packet(sample) }) else { return };
    delivery.output.lock().unwrap().video(packet, || unsafe { video_format(sample) });
}

/// An encoded frame as a packet: its AVCC NAL units, time and whether it is a keyframe.
unsafe fn video_packet(sample: &CMSampleBuffer) -> Option<Packet> {
    unsafe {
        let data = sample.data_buffer()?;
        let length = data.data_length();
        let mut bytes = vec![0u8; length];
        if data.copy_data_bytes(0, length, NonNull::from(&mut bytes[..]).cast()) != 0 {
            return None;
        }
        let not_sync = super::attachment(sample, kCMSampleAttachmentKey_NotSync)
            .and_then(|v| v.downcast::<CFBoolean>().ok())
            .is_some_and(|v| v.as_bool());
        let to_ticks = |t: CMTime| if t.timescale > 0 { (t.value as i128 * TICKS_PER_SECOND as i128 / t.timescale as i128) as i64 } else { 0 };
        Some(Packet {
            data: bytes.into(),
            time: to_ticks(sample.presentation_time_stamp()),
            duration: to_ticks(sample.duration()),
            key: !not_sync,
        })
    }
}

/// The H.264 stream's description, from the encoder's first frame.
unsafe fn video_format(sample: &CMSampleBuffer) -> Result<Format, String> {
    let missing = || "no H.264 decoder configuration".to_owned();
    unsafe {
        let format = sample.format_description().ok_or_else(missing)?;
        let dimensions = objc2_core_media::CMVideoFormatDescriptionGetDimensions(&format);
        let atoms = format
            .extension(kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms)
            .and_then(|a| a.downcast::<CFDictionary>().ok())
            .ok_or_else(missing)?;
        let atoms: &CFDictionary<CFString, CFType> = atoms.cast_unchecked();
        let avcc = atoms.get(&CFString::from_static_str("avcC")).and_then(|d| d.downcast::<CFData>().ok()).ok_or_else(missing)?;
        Ok(Format::Video { width: dimensions.width as u32, height: dimensions.height as u32, avcc: avcc.to_vec() })
    }
}

/// Wraps `picture` (`size`, BGRA) for the encoder without copying it; the encoder holds it
/// until it is done with it.
fn wrap(picture: Arc<Vec<u8>>, (width, height): (u32, u32)) -> Option<CFRetained<CVPixelBuffer>> {
    unsafe extern "C-unwind" fn release(refcon: *mut c_void, _base: *const c_void) {
        drop(unsafe { Box::from_raw(refcon as *mut Arc<Vec<u8>>) });
    }
    let base = NonNull::new(picture.as_ptr().cast_mut())?.cast();
    let holder = Box::into_raw(Box::new(picture));
    let mut buffer: *mut CVPixelBuffer = std::ptr::null_mut();
    let status = unsafe {
        CVPixelBufferCreateWithBytes(
            None,
            width as usize,
            height as usize,
            kCVPixelFormatType_32BGRA,
            base,
            width as usize * 4,
            Some(release),
            holder.cast(),
            None,
            NonNull::from(&mut buffer),
        )
    };
    match NonNull::new(buffer).filter(|_| status == kCVReturnSuccess) {
        Some(buffer) => Some(unsafe { CFRetained::from_raw(buffer) }),
        None => {
            // Not taken: the release callback never runs.
            drop(unsafe { Box::from_raw(holder) });
            None
        }
    }
}

fn produce_frames(inner: &Inner) {
    let fps = inner.fps;
    let mut n = 0u64;
    let force_key = CFDictionary::<CFString, CFType>::from_slices(&[unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame }], &[CFBoolean::new(true).as_ref()]);
    while !inner.stop.load(Ordering::Acquire) {
        let now = inner.clock.elapsed();
        let due = Duration::from_nanos(n * 1_000_000_000 / fps);
        if !inner.ready.load(Ordering::Acquire) || now < due {
            thread::sleep(due.saturating_sub(now).clamp(Duration::from_millis(1), Duration::from_millis(5)));
            continue;
        }
        // Descheduled for more than a frame: skip ahead rather than drift from real time.
        let current = (now.as_nanos() * fps as u128 / 1_000_000_000) as u64;
        if current > n + 1 {
            inner.lagged.fetch_add(current - n, Ordering::Relaxed);
            n = current;
        }
        // The encoder is falling behind: drop this slot rather than queue without bound.
        if inner.delivery.in_flight.load(Ordering::Acquire) > QUEUED_FRAMES {
            inner.lagged.fetch_add(1, Ordering::Relaxed);
            n += 1;
            continue;
        }
        let Some(picture) = inner.latest.lock().unwrap().clone() else { continue };
        // The same picture goes out as long as nothing new is captured, shared, not copied; only
        // a webcam on top needs a picture of its own.
        let picture = match inner.overlay.lock().unwrap().as_ref() {
            Some((pixels, rect)) => {
                let mut composed = picture.as_ref().clone();
                paste(&mut composed, inner.input.0, *rect, pixels);
                Arc::new(composed)
            }
            None => picture,
        };
        let Some(buffer) = wrap(picture, inner.input) else {
            inner.delivery.output.lock().unwrap().record_error(tr!("no se pudo preparar la imagen", "could not prepare the picture").to_owned());
            break;
        };
        let keyframe = inner.delivery.output.lock().unwrap().take_keyframe_request();
        let time = CMTime { value: n as i64, timescale: fps as i32, flags: CMTimeFlags::Valid, epoch: 0 };
        let duration = CMTime { value: 1, timescale: fps as i32, flags: CMTimeFlags::Valid, epoch: 0 };
        inner.delivery.in_flight.fetch_add(1, Ordering::AcqRel);
        let status = unsafe {
            inner.session.0.encode_frame(
                &buffer,
                time,
                duration,
                keyframe.then(|| force_key.as_opaque()),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            inner.delivery.in_flight.fetch_sub(1, Ordering::AcqRel);
            let e = format!("{} ({status})", tr!("el codificador H.264 falló", "the H.264 encoder failed"));
            inner.delivery.output.lock().unwrap().record_error(e);
            break;
        }
        inner.encoded.fetch_add(1, Ordering::Relaxed);
        n += 1;
    }
}

/// Copies the part of `frame` starting at `origin` into `canvas` (`size`, BGRA), padding with
/// black what the frame does not cover (a region past its edge, or a window that shrank).
fn copy_region(frame: &FrameRef, origin: (u32, u32), canvas: &mut [u8], size: (u32, u32)) {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let (ox, oy) = (origin.0 as usize, origin.1 as usize);
    let (fw, fh) = (frame.size.0 as usize, frame.size.1 as usize);
    let width = fw.saturating_sub(ox).min(w);
    for y in 0..h {
        let row = &mut canvas[y * w * 4..(y + 1) * w * 4];
        let src_y = oy + y;
        if src_y < fh && width > 0 {
            let start = src_y * frame.stride + ox * 4;
            row[..width * 4].copy_from_slice(&frame.data[start..start + width * 4]);
            row[width * 4..].fill(0);
        } else {
            row.fill(0);
        }
    }
}

/// A picture of `bytes` nothing else holds (not the newest, not one the encoder still has),
/// made if there are fewer than `MAX_PICTURES`.
fn free_picture(pictures: &mut Vec<Arc<Vec<u8>>>, bytes: usize) -> Option<usize> {
    if let Some(i) = pictures.iter().position(|p| Arc::strong_count(p) == 1) {
        return Some(i);
    }
    (pictures.len() < MAX_PICTURES).then(|| {
        pictures.push(Arc::new(vec![0; bytes]));
        pictures.len() - 1
    })
}

/// Draws `pixels` (packed, `rect` sized) onto a `width`-pixel-wide picture.
fn paste(picture: &mut [u8], width: u32, rect: PixelRect, pixels: &[u8]) {
    let (x, y, w, h) = (rect.0 as usize, rect.1 as usize, rect.2 as usize, rect.3 as usize);
    let width = width as usize;
    for row in 0..h {
        let start = ((y + row) * width + x) * 4;
        let Some(dst) = picture.get_mut(start..start + w * 4) else { break };
        dst.copy_from_slice(&pixels[row * w * 4..(row + 1) * w * 4]);
    }
}

/// AAC-LC, 48 kHz stereo: the AudioSpecificConfig, so the file's audio stream can be declared
/// before the first packet arrives.
fn aac_config() -> Vec<u8> {
    vec![0x11, 0x90]
}

/// An AAC encoder fed 16-bit stereo PCM, which hands back whole packets.
struct Aac {
    converter: AudioConverterRef,
    /// PCM not yet encoded (less than a packet's worth, between calls).
    pending: Vec<u8>,
    /// Packets made so far, and the samples of silence the encoder puts first.
    packets: u64,
    leading: u64,
}

// The converter is only used under the encoder's lock.
unsafe impl Send for Aac {}

/// What the converter's input callback reads: one packet's worth of PCM, or, at the end,
/// nothing more ever, which makes the converter hand over what it still holds.
struct Input<'a> {
    pcm: &'a [u8],
    given: bool,
    end: bool,
}

/// Status the input callback answers with when it has nothing more for now (not the end).
const NO_MORE_NOW: i32 = 0x6d6f7265; // 'more'

unsafe extern "C-unwind" fn feed(
    _converter: AudioConverterRef,
    packets: NonNull<u32>,
    data: NonNull<AudioBufferList>,
    _descriptions: *mut *mut AudioStreamPacketDescription,
    user: *mut c_void,
) -> i32 {
    let input = unsafe { &mut *(user as *mut Input) };
    unsafe {
        if input.given {
            *packets.as_ptr() = 0;
            // Zero packets and no error is the end of the stream.
            return if input.end { 0 } else { NO_MORE_NOW };
        }
        input.given = true;
        let list = &mut *data.as_ptr();
        list.mNumberBuffers = 1;
        list.mBuffers[0] = AudioBuffer {
            mNumberChannels: CHANNELS as u32,
            mDataByteSize: input.pcm.len() as u32,
            mData: input.pcm.as_ptr().cast_mut().cast(),
        };
        *packets.as_ptr() = (input.pcm.len() / (CHANNELS * 2)) as u32;
    }
    0
}

impl Aac {
    fn new() -> Result<Self, String> {
        let mut pcm = AudioStreamBasicDescription {
            mSampleRate: SAMPLE_RATE as f64,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
            mBytesPerPacket: CHANNELS as u32 * 2,
            mFramesPerPacket: 1,
            mBytesPerFrame: CHANNELS as u32 * 2,
            mChannelsPerFrame: CHANNELS as u32,
            mBitsPerChannel: 16,
            mReserved: 0,
        };
        let mut aac = AudioStreamBasicDescription {
            mSampleRate: SAMPLE_RATE as f64,
            mFormatID: kAudioFormatMPEG4AAC,
            mFormatFlags: 2, // kMPEG4Object_AAC_LC
            mBytesPerPacket: 0,
            mFramesPerPacket: AAC_FRAMES as u32,
            mBytesPerFrame: 0,
            mChannelsPerFrame: CHANNELS as u32,
            mBitsPerChannel: 0,
            mReserved: 0,
        };
        let mut converter: AudioConverterRef = std::ptr::null_mut();
        let status = unsafe { AudioConverterNew(NonNull::from(&mut pcm), NonNull::from(&mut aac), NonNull::from(&mut converter)) };
        if status != 0 || converter.is_null() {
            return Err(format!("{} ({status})", tr!("no se pudo crear el codificador AAC", "could not create the AAC encoder")));
        }
        let mut bitrate = AAC_BITRATE;
        unsafe { AudioConverterSetProperty(converter, kAudioConverterEncodeBitRate, 4, NonNull::from(&mut bitrate).cast()) };
        let mut prime = AudioConverterPrimeInfo { leadingFrames: 0, trailingFrames: 0 };
        let mut size = std::mem::size_of::<AudioConverterPrimeInfo>() as u32;
        let status = unsafe { AudioConverterGetProperty(converter, kAudioConverterPrimeInfo, NonNull::from(&mut size), NonNull::from(&mut prime).cast()) };
        let leading = if status == 0 { u64::from(prime.leadingFrames) } else { 2112 };
        Ok(Self { converter, pending: Vec::new(), packets: 0, leading })
    }

    /// Encodes `pcm` with what was left over; the packets this completes, timed from the
    /// first sample given.
    fn encode(&mut self, pcm: &[u8]) -> Result<Vec<Packet>, String> {
        self.pending.extend_from_slice(pcm);
        let chunk = AAC_FRAMES * CHANNELS * 2;
        let mut packets = Vec::new();
        let mut done = 0;
        while self.pending.len() - done >= chunk {
            let pcm = std::mem::take(&mut self.pending);
            let packet = self.convert(Input { pcm: &pcm[done..done + chunk], given: false, end: false });
            self.pending = pcm;
            done += chunk;
            packets.extend(packet?);
        }
        self.pending.drain(..done);
        Ok(packets)
    }

    /// Encodes what is left, padded with silence to a whole packet, then takes the packets the
    /// encoder still holds (it runs about two packets behind), so the recording keeps its last
    /// samples.
    fn finish(&mut self) -> Result<Vec<Packet>, String> {
        let chunk = AAC_FRAMES * CHANNELS * 2;
        let mut packets = Vec::new();
        if !self.pending.is_empty() {
            let padding = chunk - self.pending.len() % chunk;
            packets.extend(self.encode(&vec![0; padding % chunk])?);
        }
        // Bounded: the encoder holds a few packets, not more.
        for _ in 0..8 {
            match self.convert(Input { pcm: &[], given: true, end: true })? {
                Some(packet) => packets.push(packet),
                None => break,
            }
        }
        Ok(packets)
    }

    /// Runs the converter once on `input`: the packet it makes, if it makes one yet.
    fn convert(&mut self, mut input: Input) -> Result<Option<Packet>, String> {
        let mut out = vec![0u8; 8192];
        let mut list = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer { mNumberChannels: CHANNELS as u32, mDataByteSize: out.len() as u32, mData: out.as_mut_ptr().cast() }],
        };
        let mut count = 1u32;
        let mut description = AudioStreamPacketDescription { mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: 0 };
        let status = unsafe {
            AudioConverterFillComplexBuffer(
                self.converter,
                Some(feed),
                (&raw mut input).cast(),
                NonNull::from(&mut count),
                NonNull::from(&mut list),
                &mut description,
            )
        };
        if status != 0 && status != NO_MORE_NOW {
            return Err(format!("{} ({status})", tr!("el codificador AAC falló", "the AAC encoder failed")));
        }
        if count == 0 {
            return Ok(None); // still priming, or nothing more at the end
        }
        let bytes = list.mBuffers[0].mDataByteSize as usize;
        // Packet k decodes to the samples from k × 1024 minus the encoder's lead.
        let first = (self.packets * AAC_FRAMES as u64) as i64 - self.leading as i64;
        self.packets += 1;
        Ok(Some(Packet {
            data: out[..bytes].into(),
            time: first * TICKS_PER_SECOND / SAMPLE_RATE as i64,
            duration: AAC_FRAMES as i64 * TICKS_PER_SECOND / SAMPLE_RATE as i64,
            key: true,
        }))
    }
}

impl Drop for Aac {
    fn drop(&mut self) {
        unsafe { AudioConverterDispose(self.converter) };
    }
}

/// The MP4 writer (`fmp4`), for the shared outputs.
pub struct Mp4 {
    writer: Mutex<Option<fmp4::Writer>>,
    path: PathBuf,
    /// Why writing failed, once it has: nothing more is written.
    failed: Mutex<Option<String>>,
}

impl Muxer for Mp4 {
    type Format = Format;

    fn create(path: &Path, video: &Format, audio: Option<&Format>, start: i64) -> Result<Self, String> {
        // Locked while the file is written (see `mp4::repair`); a header that cannot be written
        // leaves no empty file behind.
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let _ = file.try_lock();
        let writer = fmp4::Writer::new(file, video, audio, start).map_err(|e| {
            let _ = std::fs::remove_file(path);
            e.to_string()
        })?;
        Ok(Self { writer: Mutex::new(Some(writer)), path: path.to_owned(), failed: Mutex::new(None) })
    }

    fn write(&self, video: bool, packet: &Packet) -> Result<(), String> {
        let mut failed = self.failed.lock().unwrap();
        if let Some(e) = failed.as_ref() {
            return Err(e.clone());
        }
        let mut writer = self.writer.lock().unwrap();
        let writer = writer.as_mut().ok_or("finished")?;
        writer.write(video, packet).map_err(|e| failed.insert(e.to_string()).clone())
    }

    fn finish(self) -> Result<(), String> {
        if let Some(e) = self.failed.into_inner().unwrap() {
            return Err(e);
        }
        let writer = self.writer.into_inner().unwrap().ok_or("finished")?;
        // Closed (and unlocked) before it is made a regular MP4.
        drop(writer.finish().map_err(|e| e.to_string())?);
        // If this fails the file stays fragmented, which still plays.
        let _ = crate::mp4::defragment(&self.path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_past_the_frame_is_padded_with_black() {
        // A 4×2 frame, recorded from (2, 1) at 4×2: two pixels of its last row, then black.
        let data: Vec<u8> = (0..4 * 2 * 4).map(|i| i as u8 + 1).collect();
        let frame = FrameRef { data: &data, size: (4, 2), stride: 16 };
        let mut canvas = vec![9u8; 4 * 2 * 4];
        copy_region(&frame, (2, 1), &mut canvas, (4, 2));
        assert_eq!(&canvas[..8], &data[24..32]);
        assert!(canvas[8..].iter().all(|&b| b == 0));
    }

    #[test]
    fn aac_packets_come_timed_from_the_first_sample() {
        let mut aac = Aac::new().unwrap();
        // One second of a quiet tone, given in uneven blocks as the mixer does.
        let pcm: Vec<u8> = (0..SAMPLE_RATE as usize)
            .flat_map(|i| {
                let v = ((i as f32 * 0.05).sin() * 3000.0) as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect();
        let mut packets = Vec::new();
        for block in pcm.chunks(1234 * 4) {
            packets.extend(aac.encode(block).unwrap());
        }
        assert!(packets.len() >= 40, "{} packets", packets.len());
        let step = AAC_FRAMES as i64 * TICKS_PER_SECOND / SAMPLE_RATE as i64;
        // The encoder's lead goes first, so the real start of the sound is at time 0.
        assert_eq!(packets[0].time, -(aac.leading as i64) * TICKS_PER_SECOND / SAMPLE_RATE as i64);
        for pair in packets.windows(2) {
            assert!((pair[1].time - pair[0].time - step).abs() <= 1);
            assert!(!pair[1].data.is_empty());
        }
    }

    #[test]
    fn finishing_the_aac_encoder_keeps_the_last_samples() {
        let mut aac = Aac::new().unwrap();
        // Half a second and a bit, not a whole number of packets.
        let samples = SAMPLE_RATE as usize / 2 + 300;
        let pcm: Vec<u8> = (0..samples).flat_map(|i| [((i as f32 * 0.05).sin() * 3000.0) as i16; 2]).flat_map(i16::to_le_bytes).collect();
        let mut packets = aac.encode(&pcm).unwrap();
        let before = packets.len();
        packets.extend(aac.finish().unwrap());
        assert!(packets.len() > before, "nothing came out at the end");
        // The packets cover every sample given, from time 0 (after the encoder's lead).
        let covered = packets.len() as i64 * AAC_FRAMES as i64 - aac.leading as i64;
        assert!(covered >= samples as i64, "{covered} of {samples} samples");
        let step = AAC_FRAMES as i64 * TICKS_PER_SECOND / SAMPLE_RATE as i64;
        for pair in packets.windows(2) {
            assert!((pair[1].time - pair[0].time - step).abs() <= 1);
        }
    }

    #[test]
    fn a_frame_is_encoded_as_h264() {
        let outputs: Arc<Mutex<Outputs>> = Arc::default();
        let settings = EncoderSettings { origin: (0, 0), input: (320, 240), output: (320, 240), fps: 30, bitrate: 1_000_000, audio: false, overlay: None };
        let encoder = Encoder::new(settings, Arc::new(Clock::new()), Arc::new(AtomicBool::new(false)), outputs.clone()).unwrap();
        let data = vec![128u8; 320 * 240 * 4];
        outputs.lock().unwrap().set_replay(Some(5));
        encoder.push_frame(&FrameRef { data: &data, size: (320, 240), stride: 320 * 4 });
        // Waits for the encoder's output rather than for a set time: a slow or busy machine (a
        // CI virtual machine) only takes longer. The frame repeats at 30 fps until then.
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while outputs.lock().unwrap().replay().is_err() {
            assert!(std::time::Instant::now() < deadline, "nothing came out of the encoder in 20 s ({:?} frames)", encoder.stats());
            thread::sleep(Duration::from_millis(20));
        }
        let (encoded, _) = encoder.stats();
        drop(encoder);
        assert!(encoded >= 1, "{encoded} frames");

    }
}
