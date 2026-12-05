//! Windows implementation: Windows Graphics Capture, Direct3D 11, Media Foundation and WASAPI.

pub mod audio;
pub mod camera;
pub mod capture;
mod duplication;
pub mod encoder;
pub mod gl_preview;
pub mod native_preview;
pub mod nvenc;
pub mod hotkeys;
mod mf;
pub mod sys;
