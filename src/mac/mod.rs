//! macOS implementation: ScreenCaptureKit for screens, windows and desktop audio, VideoToolbox
//! and AudioToolbox for H.264 and AAC, an Audio Queue for microphones, AVFoundation for webcams
//! and Carbon hot keys for global hotkeys.

pub mod audio;
pub mod camera;
pub mod capture;
pub mod encoder;
mod fmp4;
pub mod hotkeys;
mod sck;
pub mod sys;

use crate::i18n::tr;

/// Error for what the macOS version cannot do yet.
fn not_yet() -> String {
    tr!("todavía no disponible en macOS", "not available on macOS yet").to_owned()
}

/// The value of `key` in the attachments of a sample buffer's first sample.
fn attachment(
    sample: &objc2_core_media::CMSampleBuffer,
    key: &objc2_core_foundation::CFString,
) -> Option<objc2_core_foundation::CFRetained<objc2_core_foundation::CFType>> {
    use objc2_core_foundation::{CFArray, CFDictionary, CFString, CFType};
    let attachments = unsafe { sample.sample_attachments_array(false) }?;
    // An array of dictionaries, one a sample, keyed by strings.
    let attachments: &CFArray<CFDictionary> = unsafe { attachments.cast_unchecked() };
    let first = attachments.get(0)?;
    let first: &CFDictionary<CFString, CFType> = unsafe { first.cast_unchecked() };
    first.get(key)
}
