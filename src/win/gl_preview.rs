use std::ffi::c_void;
use std::sync::Arc;

use eframe::glow::{self, HasContext};
use eframe::egui;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::OpenGL::wglGetProcAddress;
use windows::core::{BOOL, Interface, s};

use super::capture::GpuPreview;
use super::encoder::Com;

const ACCESS_READ_ONLY: u32 = 0;

type OpenDevice = unsafe extern "system" fn(*mut c_void) -> HANDLE;
type CloseDevice = unsafe extern "system" fn(HANDLE) -> BOOL;
type RegisterObject = unsafe extern "system" fn(HANDLE, *mut c_void, u32, u32, u32) -> HANDLE;
type UnregisterObject = unsafe extern "system" fn(HANDLE, HANDLE) -> BOOL;
type LockObjects = unsafe extern "system" fn(HANDLE, i32, *mut HANDLE) -> BOOL;

struct Wgl {
    open: OpenDevice,
    close: CloseDevice,
    register: RegisterObject,
    unregister: UnregisterObject,
    lock: LockObjects,
    unlock: LockObjects,
}

struct Attached {
    device: HANDLE,
    _d3d: Com<ID3D11Device>,
    generation: u64,
    objects: Vec<(HANDLE, Com<ID3D11Texture2D>)>,
    locked: Option<usize>,
}

pub struct GlPreview {
    gl: Arc<glow::Context>,
    wgl: Wgl,
    textures: Vec<(glow::Texture, egui::TextureId)>,
    attached: Option<Attached>,
}

impl GlPreview {
    pub fn new(gl: Arc<glow::Context>) -> Option<Self> {
        unsafe {
            let wgl = Wgl {
                open: std::mem::transmute::<unsafe extern "system" fn() -> isize, OpenDevice>(wglGetProcAddress(s!("wglDXOpenDeviceNV"))?),
                close: std::mem::transmute::<unsafe extern "system" fn() -> isize, CloseDevice>(wglGetProcAddress(s!("wglDXCloseDeviceNV"))?),
                register: std::mem::transmute::<unsafe extern "system" fn() -> isize, RegisterObject>(wglGetProcAddress(s!("wglDXRegisterObjectNV"))?),
                unregister: std::mem::transmute::<unsafe extern "system" fn() -> isize, UnregisterObject>(wglGetProcAddress(s!("wglDXUnregisterObjectNV"))?),
                lock: std::mem::transmute::<unsafe extern "system" fn() -> isize, LockObjects>(wglGetProcAddress(s!("wglDXLockObjectsNV"))?),
                unlock: std::mem::transmute::<unsafe extern "system" fn() -> isize, LockObjects>(wglGetProcAddress(s!("wglDXUnlockObjectsNV"))?),
            };
            Some(Self { gl, wgl, textures: Vec::new(), attached: None })
        }
    }

    pub fn show(&mut self, frame: &mut eframe::Frame, preview: &mut GpuPreview) -> Result<Option<(egui::TextureId, egui::Vec2)>, String> {
        if self.attached.as_ref().is_none_or(|a| a.generation != preview.generation) {
            self.detach();
            self.attach(frame, preview)?;
        }
        let Some(ready) = preview.ready else { return Ok(None) };
        let attached = self.attached.as_mut().expect("attached above");
        if attached.locked != Some(ready) {
            unsafe {
                if let Some(old) = attached.locked.take() {
                    let _ = (self.wgl.unlock)(attached.device, 1, &mut attached.objects[old].0);
                }
                if !(self.wgl.lock)(attached.device, 1, &mut attached.objects[ready].0).as_bool() {
                    return Err("wglDXLockObjectsNV failed".into());
                }
                let gl = &self.gl;
                gl.bind_texture(glow::TEXTURE_2D, Some(self.textures[ready].0));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_SWIZZLE_A, glow::ONE as i32);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            attached.locked = Some(ready);
            preview.shown = Some(ready);
        }
        Ok(Some((self.textures[ready].1, egui::vec2(preview.size[0] as f32, preview.size[1] as f32))))
    }

    fn attach(&mut self, frame: &mut eframe::Frame, preview: &GpuPreview) -> Result<(), String> {
        unsafe {
            let device = (self.wgl.open)(preview.device.0.as_raw());
            if device.is_invalid() {
                return Err("wglDXOpenDeviceNV failed".into());
            }
            while self.textures.len() < preview.slots.len() {
                let texture = self.gl.create_texture()?;
                self.textures.push((texture, frame.register_native_glow_texture(texture)));
            }
            let mut objects = Vec::new();
            for (slot, (texture, _)) in preview.slots.iter().zip(&self.textures) {
                let object = (self.wgl.register)(device, slot.0.as_raw(), texture.0.get(), glow::TEXTURE_2D, ACCESS_READ_ONLY);
                if object.is_invalid() {
                    for (registered, _) in &objects {
                        let _ = (self.wgl.unregister)(device, *registered);
                    }
                    let _ = (self.wgl.close)(device);
                    return Err("wglDXRegisterObjectNV failed".into());
                }
                objects.push((object, slot.clone()));
            }
            self.attached = Some(Attached { device, _d3d: preview.device.clone(), generation: preview.generation, objects, locked: None });
        }
        Ok(())
    }

    pub fn detach(&mut self) {
        let Some(mut attached) = self.attached.take() else { return };
        unsafe {
            if let Some(locked) = attached.locked {
                let _ = (self.wgl.unlock)(attached.device, 1, &mut attached.objects[locked].0);
            }
            for (object, _) in &attached.objects {
                let _ = (self.wgl.unregister)(attached.device, *object);
            }
            let _ = (self.wgl.close)(attached.device);
        }
    }
}
