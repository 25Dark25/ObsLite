//! Webcams through AVFoundation: built-in, USB and Continuity cameras, in BGRA.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceDiscoverySession, AVCaptureDeviceInput,
    AVCaptureDevicePosition, AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureDeviceTypeContinuityCamera, AVCaptureDeviceTypeExternal,
    AVCaptureOutput, AVCaptureSession, AVCaptureSessionPreset1280x720, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString};

use crate::camera::{CameraDevice, CameraFrame, CameraShared};
use crate::i18n::tr;

/// The first time a camera is opened, macOS asks the user for access.
pub const OPENING_ASKS_USER: bool = true;

fn discovery() -> Retained<AVCaptureDeviceDiscoverySession> {
    unsafe {
        let types = NSArray::from_slice(&[AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureDeviceTypeExternal, AVCaptureDeviceTypeContinuityCamera]);
        AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(&types, AVMediaTypeVideo, AVCaptureDevicePosition::Unspecified)
    }
}

pub fn list_devices() -> Vec<CameraDevice> {
    unsafe { discovery().devices() }
        .iter()
        .map(|d| CameraDevice { id: unsafe { d.uniqueID() }.to_string(), name: unsafe { d.localizedName() }.to_string() })
        .collect()
}

/// Whether the app may use the camera, asking the user the first time.
fn access() -> Result<(), String> {
    let video = unsafe { AVMediaTypeVideo }.ok_or("no video media type")?;
    let denied = || {
        tr!(
            "Obs Lite no tiene acceso a la cámara: actívalo en Ajustes del Sistema > Privacidad y seguridad > Cámara",
            "Obs Lite has no access to the camera: turn it on in System Settings > Privacy & Security > Camera"
        )
        .to_owned()
    };
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) } {
        AVAuthorizationStatus::Authorized => Ok(()),
        AVAuthorizationStatus::NotDetermined => {
            let (tx, rx) = mpsc::channel();
            let tx = Mutex::new(Some(tx));
            let block = RcBlock::new(move |granted: Bool| {
                if let Some(tx) = tx.lock().unwrap().take() {
                    let _ = tx.send(granted.as_bool());
                }
            });
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &block) };
            // The user may take any time to answer.
            if rx.recv().unwrap_or(false) { Ok(()) } else { Err(denied()) }
        }
        _ => Err(denied()),
    }
}

type OnFrame = Box<dyn Fn(CameraFrame) + Send + Sync>;

define_class!(
    /// Receives the camera's pictures.
    #[unsafe(super(NSObject))]
    #[name = "ObsLiteCameraOutput"]
    #[ivars = OnFrame]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Output {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(&self, _output: &AVCaptureOutput, sample: &CMSampleBuffer, _connection: &AVCaptureConnection) {
            if let Some(frame) = unsafe { sample.image_buffer() }.and_then(|b| to_frame(&b)) {
                (self.ivars())(frame);
            }
        }
    }
);

impl Output {
    fn new(on_frame: OnFrame) -> Retained<Self> {
        let this = Self::alloc().set_ivars(on_frame);
        unsafe { msg_send![super(this), init] }
    }
}

/// A BGRA picture as a tightly packed camera frame.
fn to_frame(buffer: &CFRetained<CVPixelBuffer>) -> Option<CameraFrame> {
    unsafe {
        if CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let base = CVPixelBufferGetBaseAddress(buffer) as *const u8;
        let (width, height, stride) = (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer), CVPixelBufferGetBytesPerRow(buffer));
        let frame = (!base.is_null() && stride >= width * 4 && height > 0).then(|| {
            let data = std::slice::from_raw_parts(base, stride * (height - 1) + width * 4);
            let bgra = data.chunks(stride).take(height).flat_map(|r| &r[..width * 4]).copied().collect();
            CameraFrame { width: width as u32, height: height as u32, bgra }
        });
        CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly);
        frame
    }
}

/// An AVFoundation object used from the camera thread and the queue it delivers on.
struct Objc<T>(Retained<T>);
unsafe impl<T> Send for Objc<T> {}
unsafe impl<T> Sync for Objc<T> {}

/// Captures from `device` (the first camera if empty) until asked to stop, handing every
/// picture to `shared`.
pub fn capture(device: &str, shared: &CameraShared, repaint: Option<&eframe::egui::Context>) -> Result<(), String> {
    let found = access().map(|()| {
        let devices = unsafe { discovery().devices() };
        devices.iter().find(|d| device.is_empty() || unsafe { d.uniqueID() }.to_string() == device)
    });
    shared.set_opened();
    let camera = found?.ok_or_else(|| tr!("cámara no encontrada", "camera not found").to_owned())?;
    // Removed while the user was being asked: nothing to start.
    if shared.stopped() {
        return Ok(());
    }
    let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&camera) }.map_err(|e| e.localizedDescription().to_string())?;
    let session = Objc(unsafe { AVCaptureSession::new() });
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    unsafe {
        if !session.0.canAddInput(&input) {
            return Err(tr!("no se pudo abrir la cámara", "could not open the camera").to_owned());
        }
        session.0.addInput(&input);
        // Plenty for an overlay, and cameras offer it at full frame rate.
        if session.0.canSetSessionPreset(AVCaptureSessionPreset1280x720) {
            session.0.setSessionPreset(AVCaptureSessionPreset1280x720);
        }
        let format = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
        let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
        let settings = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[&*format as &AnyObject]);
        output.setVideoSettings(Some(&settings));
        output.setAlwaysDiscardsLateVideoFrames(true);
    }
    // The pictures come on a queue of their own; they are handed over from there.
    let (tx, rx) = mpsc::sync_channel::<CameraFrame>(2);
    let receiver = Output::new(Box::new(move |frame| {
        let _ = tx.try_send(frame);
    }));
    let queue = DispatchQueue::new("io.github.25dark25.obslite.camera", None);
    unsafe {
        output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*receiver)), Some(&queue));
        if !session.0.canAddOutput(&output) {
            return Err(tr!("no se pudo abrir la cámara", "could not open the camera").to_owned());
        }
        session.0.addOutput(&output);
        session.0.startRunning();
    }
    let running = Arc::new(session);
    let mut result = Ok(());
    while !shared.stopped() {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(frame) => shared.deliver(frame, repaint),
            // Unplugged, or taken by another application.
            Err(_) if !unsafe { running.0.isRunning() } => {
                result = Err(tr!("la cámara dejó de enviar imágenes", "the camera stopped sending pictures").to_owned());
                break;
            }
            Err(_) => {}
        }
    }
    // Releases the camera (its light goes off).
    unsafe {
        running.0.stopRunning();
        output.setSampleBufferDelegate_queue(None, None);
    }
    result
}
