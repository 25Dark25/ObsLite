use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2, IDXGISwapChain1,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_STYLE, GetWindowLongPtrW, HTTRANSPARENT, PostMessageW, RegisterClassW, SW_HIDE,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WM_APP, WM_ERASEBKGND, WM_NCHITTEST,
    WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
};
use windows::core::{Interface, Result, w};

use super::capture::Shared;

static CHILD: AtomicIsize = AtomicIsize::new(0);
static SHOWN: AtomicBool = AtomicBool::new(false);
static PENDING: AtomicBool = AtomicBool::new(false);

struct Swap {
    chain: IDXGISwapChain1,
    device: ID3D11Device,
    size: [usize; 2],
    format: DXGI_FORMAT,
}

struct State {
    child: HWND,
    source: Option<Arc<Shared>>,
    rect: [i32; 4],
    swap: Option<Swap>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub fn wake() -> bool {
    if !SHOWN.load(Ordering::Acquire) {
        return false;
    }
    if !PENDING.swap(true, Ordering::AcqRel) {
        let _ = unsafe { PostMessageW(Some(HWND(CHILD.load(Ordering::Acquire) as *mut _)), WM_APP, WPARAM(0), LPARAM(0)) };
    }
    true
}

pub fn place(parent: isize, target: Option<(Arc<Shared>, [i32; 4])>) -> bool {
    STATE.with_borrow_mut(|state| {
        let Some((source, rect)) = target else {
            hide(state.as_ref());
            return false;
        };
        if state.is_none() {
            match unsafe { create_child(HWND(parent as *mut _)) } {
                Ok(child) => *state = Some(State { child, source: None, rect: [0; 4], swap: None }),
                Err(_) => return false,
            }
        }
        let s = state.as_mut().expect("created above");
        s.source = Some(source);
        if s.rect != rect || !SHOWN.load(Ordering::Acquire) {
            if unsafe { present(s) }.is_err() {
                hide(Some(s));
                return false;
            }
            let [x, y, width, height] = rect;
            let _ = unsafe { SetWindowPos(s.child, None, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW) };
            s.rect = rect;
            SHOWN.store(true, Ordering::Release);
        }
        true
    })
}

pub fn destroy() {
    SHOWN.store(false, Ordering::Release);
    if let Some(state) = STATE.with_borrow_mut(Option::take) {
        let _ = unsafe { DestroyWindow(state.child) };
    }
}

fn hide(state: Option<&State>) {
    if SHOWN.swap(false, Ordering::AcqRel)
        && let Some(state) = state
    {
        let _ = unsafe { ShowWindow(state.child, SW_HIDE) };
    }
}

unsafe fn create_child(parent: HWND) -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance.into(), lpszClassName: w!("ObsLitePreview"), ..Default::default() };
        RegisterClassW(&class);
        SetWindowLongPtrW(parent, GWL_STYLE, GetWindowLongPtrW(parent, GWL_STYLE) | WS_CLIPCHILDREN.0 as isize);
        let child = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("ObsLitePreview"),
            None,
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            1,
            1,
            Some(parent),
            None,
            Some(instance.into()),
            None,
        )?;
        CHILD.store(child.0 as isize, Ordering::Release);
        Ok(child)
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_APP => {
            PENDING.store(false, Ordering::Release);
            STATE.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut()
                    && let Some(state) = state.as_mut()
                    && SHOWN.load(Ordering::Acquire)
                {
                    let _ = unsafe { present(state) };
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

unsafe fn present(state: &mut State) -> Result<()> {
    let (texture, device, size) = {
        let guard = state.source.as_ref().expect("set by place").gpu_preview.lock().unwrap();
        let preview = guard.as_ref().ok_or_else(windows::core::Error::empty)?;
        let ready = preview.ready.ok_or_else(windows::core::Error::empty)?;
        (preview.slots[ready].0.clone(), preview.device.0.clone(), preview.size)
    };
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        if ![DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R10G10B10A2_UNORM].contains(&desc.Format) {
            return Err(windows::core::Error::empty());
        }
        if state.swap.as_ref().is_none_or(|s| s.device != device || s.format != desc.Format) {
            state.swap = None;
            state.swap = Some(Swap { chain: create_swap_chain(&device, state.child, &desc)?, device: device.clone(), size, format: desc.Format });
        }
        let swap = state.swap.as_mut().expect("set above");
        if swap.size != size {
            swap.chain.ResizeBuffers(0, desc.Width, desc.Height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            swap.size = size;
        }
        let back: ID3D11Texture2D = swap.chain.GetBuffer(0)?;
        device.GetImmediateContext()?.CopyResource(&back, &texture);
        swap.chain.Present(0, DXGI_PRESENT(0)).ok()
    }
}

unsafe fn create_swap_chain(device: &ID3D11Device, child: HWND, texture: &D3D11_TEXTURE2D_DESC) -> Result<IDXGISwapChain1> {
    unsafe {
        let factory: IDXGIFactory2 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: texture.Width,
            Height: texture.Height,
            Format: texture.Format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let chain = factory.CreateSwapChainForHwnd(device, child, &desc, None, None)?;
        factory.MakeWindowAssociation(child, DXGI_MWA_NO_ALT_ENTER)?;
        Ok(chain)
    }
}
