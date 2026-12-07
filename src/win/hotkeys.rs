//! Global hotkeys through RegisterHotKey (the global-hotkey crate), and a key alone for
//! push-to-talk (Ctrl, Alt, Shift or Caps Lock) through raw input, which RegisterHotKey cannot take.

use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

use eframe::egui::Key;
use global_hotkey::hotkey::{self, Code, HotKey};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CAPITAL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_RCONTROL, VK_RMENU, VK_RSHIFT,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD,
    RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, KillTimer, MSG, PM_NOREMOVE, PeekMessageW, PostMessageW,
    RI_KEY_BREAK, RI_KEY_E0, RI_KEY_E1, SetTimer, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_QUIT, WM_TIMER,
};
use windows::core::w;

use crate::hotkeys::Binding;

/// Whether `key` can be part of a global hotkey.
pub fn supports(key: Key) -> bool {
    code(key).is_some()
}

/// Whether `key` can be a hotkey by itself, for push-to-talk: Ctrl, Alt and Shift on either side,
/// and Caps Lock, which type nothing when held.
pub fn alone(key: Key) -> bool {
    lone_key(key).is_some()
}

/// A key watched alone, as raw input and Windows name it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LoneKey {
    scan_code: u16,
    /// Whether raw input sends it with the E0 flag: the right-hand Ctrl and Alt.
    e0: bool,
    /// The key's own code, to ask Windows whether it is down.
    virtual_key: VIRTUAL_KEY,
}

const CTRL: u16 = 0x1D;
const ALT: u16 = 0x38;

fn lone_key(key: Key) -> Option<LoneKey> {
    let (scan_code, e0, virtual_key) = match key {
        Key::ControlLeft => (CTRL, false, VK_LCONTROL),
        Key::ControlRight => (CTRL, true, VK_RCONTROL),
        Key::AltLeft => (ALT, false, VK_LMENU),
        Key::AltRight => (ALT, true, VK_RMENU),
        Key::ShiftLeft => (0x2A, false, VK_LSHIFT),
        Key::ShiftRight => (0x36, false, VK_RSHIFT),
        Key::CapsLock => (0x3A, false, VK_CAPITAL),
        _ => return None,
    };
    Some(LoneKey { scan_code, e0, virtual_key })
}

/// The key of a hotkey that is a key alone ("ControlLeft").
fn lone_key_of(text: &str) -> Option<LoneKey> {
    lone_key(Key::from_name(text)?)
}

/// Whether a key event (scan code, flags, time) is the left Ctrl Windows makes up for AltGr: it
/// comes right before the right Alt, at the same time and in the same direction. A left Ctrl
/// pressed by hand comes on its own.
fn is_altgr_ctrl((scan_code, flags, time): (u16, u16, u32), next: Option<(u16, u16, u32)>) -> bool {
    let (e0, e1, up) = (RI_KEY_E0 as u16, RI_KEY_E1 as u16, RI_KEY_BREAK as u16);
    let Some((next_code, next_flags, next_time)) = next else { return false };
    scan_code == CTRL && flags & (e0 | e1) == 0 && next_code == ALT && next_flags & e0 != 0 && (flags ^ next_flags) & up == 0 && next_time == time
}

/// Turns raw key events into presses and releases of the keys watched alone.
struct LoneKeys {
    /// Each key watched and its binding index.
    keys: Vec<(LoneKey, usize)>,
    held: Vec<bool>,
    /// Whether Windows has said a held key is down: some layouts (Korean) give Right Alt and Right
    /// Ctrl other key codes, and then only raw input tells when they are let go.
    seen_down: Vec<bool>,
}

impl LoneKeys {
    fn new(keys: Vec<(LoneKey, usize)>) -> Self {
        let held = vec![false; keys.len()];
        Self { keys, seen_down: held.clone(), held }
    }

    /// The binding index and whether it went down, for a key event that changes a watched key.
    /// A held key repeats its press, which does not count. Pause sends a left Ctrl with the E1
    /// flag, and the number pad's arrows a Shift with E0 (with Num Lock on): neither is the key.
    fn event(&mut self, scan_code: u16, flags: u16) -> Option<(usize, bool)> {
        let flags = u32::from(flags);
        if flags & RI_KEY_E1 != 0 {
            return None;
        }
        let e0 = flags & RI_KEY_E0 != 0;
        let down = flags & RI_KEY_BREAK == 0;
        let watched = self.keys.iter().position(|&(key, _)| key.scan_code == scan_code && key.e0 == e0)?;
        if self.held[watched] == down {
            return None;
        }
        self.held[watched] = down;
        self.seen_down[watched] = false;
        Some((self.keys[watched].1, down))
    }

    fn any_held(&self) -> bool {
        self.held.contains(&true)
    }

    /// The binding indexes of held keys that `is_down` says are up although no release came: one
    /// let go on another desktop (a UAC prompt, Ctrl+Alt+Del) never reaches raw input. Only keys
    /// `is_down` has seen down since they were pressed.
    fn missed_releases(&mut self, is_down: impl Fn(LoneKey) -> bool) -> Vec<usize> {
        let mut released = Vec::new();
        for i in 0..self.keys.len() {
            let (key, index) = self.keys[i];
            if !self.held[i] {
                continue;
            }
            if is_down(key) {
                self.seen_down[i] = true;
            } else if self.seen_down[i] {
                self.held[i] = false;
                self.seen_down[i] = false;
                released.push(index);
            }
        }
        released
    }
}

/// Whether Windows says the key is down now.
fn key_is_down(key: LoneKey) -> bool {
    // The top bit is set while the key is down.
    let state = unsafe { GetAsyncKeyState(i32::from(key.virtual_key.0)) };
    state < 0
}

/// How often a held key is checked, in case its release never comes (as global-hotkey does).
const HELD_CHECK_MS: u32 = 50;

/// Watches keys alone: Windows sends this thread every key going down or up (raw input, with no
/// hook), only while one is set. Nothing is polled, except a held key every 50 ms until it is let
/// go. Dropping it stops the thread.
struct LoneListener {
    window: isize,
    thread: Option<JoinHandle<()>>,
}

impl LoneListener {
    fn start(keys: Vec<(LoneKey, usize)>, on_key: Arc<dyn Fn(usize, bool) + Send + Sync>) -> Result<Self, String> {
        let (ready, started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("hotkeys-alone".into())
            .spawn(move || {
                // A message-only window: never shown, it only receives the keyboard's raw input.
                let window = match unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) } {
                    Ok(window) => window,
                    Err(e) => return drop(ready.send(Err(e.to_string()))),
                };
                // Generic desktop page, keyboard; also while another window has the focus. There is
                // one keyboard registration per process, so this replaces winit's: eframe uses only
                // winit's mouse device events (check that again when updating eframe or winit).
                let keyboard = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_INPUTSINK, hwndTarget: window };
                if let Err(e) = unsafe { RegisterRawInputDevices(&[keyboard], size_of::<RAWINPUTDEVICE>() as u32) } {
                    let _ = unsafe { DestroyWindow(window) };
                    return drop(ready.send(Err(e.to_string())));
                }
                let _ = ready.send(Ok(window.0 as isize));
                let mut keys = LoneKeys::new(keys);
                let mut message = MSG::default();
                while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
                    let was_held = keys.any_held();
                    if message.message == WM_INPUT
                        && let Some((scan_code, flags)) = read_key(message.lParam)
                        && !(scan_code == CTRL && is_altgr_ctrl((scan_code, flags, message.time), next_key(window)))
                        && let Some((index, down)) = keys.event(scan_code, flags)
                    {
                        on_key(index, down);
                    } else if message.message == WM_TIMER {
                        for index in keys.missed_releases(key_is_down) {
                            on_key(index, false);
                        }
                    }
                    match (was_held, keys.any_held()) {
                        (false, true) => drop(unsafe { SetTimer(Some(window), 1, HELD_CHECK_MS, None) }),
                        (true, false) => drop(unsafe { KillTimer(Some(window), 1) }),
                        _ => {}
                    }
                    // The window's own procedure frees the input's data.
                    unsafe { DispatchMessageW(&message) };
                }
                let remove = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_REMOVE, hwndTarget: HWND::default() };
                let _ = unsafe { RegisterRawInputDevices(&[remove], size_of::<RAWINPUTDEVICE>() as u32) };
                let _ = unsafe { DestroyWindow(window) };
            })
            .map_err(|e| e.to_string())?;
        match started.recv() {
            Ok(Ok(window)) => Ok(Self { window, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err("the key listener ended".into()),
        }
    }
}

impl Drop for LoneListener {
    fn drop(&mut self) {
        // Wait for the thread only if it was told to stop; otherwise it is left to itself.
        let told = unsafe { PostMessageW(Some(HWND(self.window as _)), WM_QUIT, WPARAM(0), LPARAM(0)) }.is_ok();
        if let Some(thread) = self.thread.take()
            && told
        {
            let _ = thread.join();
        }
    }
}

/// The scan code and flags of a keyboard's raw input, or `None` for any other device.
fn read_key(input: LPARAM) -> Option<(u16, u16)> {
    let mut data = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let read = unsafe {
        GetRawInputData(HRAWINPUT(input.0 as _), RID_INPUT, Some(&mut data as *mut RAWINPUT as _), &mut size, size_of::<RAWINPUTHEADER>() as u32)
    };
    if read == u32::MAX || data.header.dwType != RIM_TYPEKEYBOARD.0 {
        return None;
    }
    let keyboard = unsafe { data.data.keyboard };
    Some((keyboard.MakeCode, keyboard.Flags))
}

/// The scan code, flags and time of the next keyboard input waiting for `window`, left waiting.
/// Windows queues both keys of AltGr before this thread wakes for the first.
fn next_key(window: HWND) -> Option<(u16, u16, u32)> {
    let mut next = MSG::default();
    if !unsafe { PeekMessageW(&mut next, Some(window), WM_INPUT, WM_INPUT, PM_NOREMOVE) }.as_bool() {
        return None;
    }
    let (scan_code, flags) = read_key(next.lParam)?;
    Some((scan_code, flags, next.time))
}

/// Parses "Ctrl+Alt+R" into a hotkey that can be registered.
fn parse(text: &str) -> Option<HotKey> {
    let mut parts: Vec<&str> = text.split('+').collect();
    let key = Key::from_name(parts.pop()?)?;
    let mut mods = hotkey::Modifiers::empty();
    for part in parts {
        mods |= match part {
            "Ctrl" => hotkey::Modifiers::CONTROL,
            "Alt" => hotkey::Modifiers::ALT,
            "Shift" => hotkey::Modifiers::SHIFT,
            _ => return None,
        };
    }
    Some(HotKey::new((!mods.is_empty()).then_some(mods), code(key)?))
}

fn code(key: Key) -> Option<Code> {
    // Named differently in egui and in keyboard-types.
    let renamed = match key {
        Key::ArrowUp => Some(Code::ArrowUp),
        Key::ArrowDown => Some(Code::ArrowDown),
        Key::ArrowLeft => Some(Code::ArrowLeft),
        Key::ArrowRight => Some(Code::ArrowRight),
        Key::Equals => Some(Code::Equal),
        Key::OpenBracket => Some(Code::BracketLeft),
        Key::CloseBracket => Some(Code::BracketRight),
        Key::Backtick => Some(Code::Backquote),
        _ => None,
    };
    if renamed.is_some() {
        return renamed;
    }
    let name = key.name();
    let code = match name.as_bytes() {
        [c] if c.is_ascii_uppercase() => format!("Key{name}"),
        [c] if c.is_ascii_digit() => format!("Digit{name}"),
        _ => name.to_owned(),
    };
    code.parse().ok()
}

pub struct GlobalHotkeys {
    manager: GlobalHotKeyManager,
    /// Registered hotkeys and the index of their binding, shared with the event handler.
    bound: Arc<Mutex<Vec<(HotKey, usize)>>>,
    on_key: Arc<dyn Fn(usize, bool) + Send + Sync>,
    /// Watches the keys bound alone, while there are any.
    lone: Option<LoneListener>,
}

impl GlobalHotkeys {
    /// Starts listening; `on_key` gets the index (in the last `bind`) of a hotkey and whether it
    /// was pressed (`true`) or let go. Letting go is noticed by checking the key every 50 ms,
    /// only while it is held.
    pub fn new(on_key: impl Fn(usize, bool) + Send + Sync + 'static) -> Result<Self, String> {
        let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        let bound: Arc<Mutex<Vec<(HotKey, usize)>>> = Arc::default();
        let handler_bound = bound.clone();
        let on_key: Arc<dyn Fn(usize, bool) + Send + Sync> = Arc::new(on_key);
        let handler_on_key = on_key.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            let index = handler_bound.lock().unwrap().iter().find(|(hotkey, _)| hotkey.id() == event.id).map(|(_, i)| *i);
            if let Some(index) = index {
                handler_on_key(index, event.state == HotKeyState::Pressed);
            }
        }));
        Ok(Self { manager, bound, on_key, lone: None })
    }

    /// Replaces the registered hotkeys; returns the ones that could not be registered.
    pub fn bind(&mut self, bindings: &[Binding]) -> Vec<String> {
        self.unbind();
        let mut bound = Vec::new();
        let mut failed = Vec::new();
        let mut lone = Vec::new();
        for (index, binding) in bindings.iter().enumerate() {
            // A key alone only for push-to-talk, even if settings.json gives one to another hotkey.
            if binding.id == crate::hotkeys::PUSH_TO_TALK
                && let Some(key) = lone_key_of(&binding.text)
            {
                lone.push((key, index));
                continue;
            }
            match parse(&binding.text) {
                Some(hotkey) if self.manager.register(hotkey).is_ok() => bound.push((hotkey, index)),
                _ => failed.push(binding.text.clone()),
            }
        }
        *self.bound.lock().unwrap() = bound;
        if !lone.is_empty() {
            let texts: Vec<String> = lone.iter().map(|&(_, index)| bindings[index].text.clone()).collect();
            match LoneListener::start(lone, self.on_key.clone()) {
                Ok(listener) => self.lone = Some(listener),
                Err(_) => failed.extend(texts),
            }
        }
        failed
    }

    /// Registration happens in `bind`, which reports failures itself.
    pub fn take_error(&self) -> Option<String> {
        None
    }

    /// Every registered hotkey has its key (see `bind`).
    pub fn take_unassigned(&self) -> Vec<usize> {
        Vec::new()
    }

    /// Releases every hotkey, so the combinations reach the focused window again.
    pub fn unbind(&mut self) {
        self.lone = None;
        let bound = std::mem::take(&mut *self.bound.lock().unwrap());
        let hotkeys: Vec<HotKey> = bound.iter().map(|(hotkey, _)| *hotkey).collect();
        let _ = self.manager.unregister_all(&hotkeys);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trips_to_a_registrable_hotkey() {
        let expected = HotKey::new(Some(hotkey::Modifiers::CONTROL | hotkey::Modifiers::ALT), Code::KeyR);
        assert_eq!(parse("Ctrl+Alt+R"), Some(expected));
        assert_eq!(parse("Ctrl+Shift+5"), Some(HotKey::new(Some(hotkey::Modifiers::CONTROL | hotkey::Modifiers::SHIFT), Code::Digit5)));
        assert_eq!(parse("F9"), Some(HotKey::new(None, Code::F9)));
        // Keys egui and keyboard-types name differently.
        assert_eq!(parse("Ctrl+Alt+Up"), Some(HotKey::new(Some(hotkey::Modifiers::CONTROL | hotkey::Modifiers::ALT), Code::ArrowUp)));
        for key in [Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight, Key::Equals, Key::OpenBracket, Key::CloseBracket, Key::Backtick] {
            assert!(supports(key), "{key:?}");
        }
    }

    #[test]
    fn ctrl_alt_shift_and_caps_lock_can_be_hotkeys_alone() {
        let key = |text| lone_key_of(text).map(|k| (k.scan_code, k.e0));
        assert_eq!(key("ControlLeft"), Some((0x1D, false)));
        assert_eq!(key("ControlRight"), Some((0x1D, true)));
        assert_eq!(key("AltLeft"), Some((0x38, false)));
        assert_eq!(key("AltRight"), Some((0x38, true)));
        assert_eq!(key("ShiftLeft"), Some((0x2A, false)));
        assert_eq!(key("ShiftRight"), Some((0x36, false)));
        assert_eq!(key("CapsLock"), Some((0x3A, false)));
        assert_eq!(key("Ctrl+Alt+R"), None);
        assert_eq!(key("F9"), None);
        assert!(alone(Key::ControlLeft) && alone(Key::AltRight) && alone(Key::ShiftRight) && alone(Key::CapsLock));
        assert!(!alone(Key::F9) && !alone(Key::Space) && !alone(Key::Escape));
    }

    #[test]
    fn a_key_alone_goes_down_once_and_up_once() {
        let (e0, up) = (RI_KEY_E0 as u16, RI_KEY_BREAK as u16);
        let mut keys = LoneKeys::new(vec![(lone_key(Key::AltRight).unwrap(), 6)]);
        assert_eq!(keys.event(0x38, e0), Some((6, true)), "Right Alt pressed");
        assert_eq!(keys.event(0x38, e0), None, "held: Windows repeats the press");
        // A left Ctrl, and a left Alt (no E0), are other keys.
        assert_eq!(keys.event(0x1D, 0), None);
        assert_eq!(keys.event(0x38, 0), None);
        assert_eq!(keys.event(0x38, e0 | up), Some((6, false)), "let go");
        assert_eq!(keys.event(0x38, e0 | up), None);
    }

    #[test]
    fn the_left_and_right_keys_are_told_apart() {
        let (e0, e1, up) = (RI_KEY_E0 as u16, RI_KEY_E1 as u16, RI_KEY_BREAK as u16);
        let watched = [Key::ControlLeft, Key::ShiftLeft, Key::CapsLock].map(|k| (lone_key(k).unwrap(), 6));
        let mut keys = LoneKeys::new(watched.to_vec());
        // Right Ctrl, Pause (E1 then Num Lock's code) and the Shift the number pad's arrows send.
        for (code, flags) in [(0x1D, e0), (0x1D, e1), (0x45, 0), (0x2A, e0), (0x2A, e0 | up), (0x36, 0)] {
            assert_eq!(keys.event(code, flags), None, "{code:#x} {flags:#x}");
        }
        assert_eq!(keys.event(0x1D, 0), Some((6, true)), "Left Ctrl pressed");
        assert_eq!(keys.event(0x1D, up), Some((6, false)));
        assert_eq!(keys.event(0x2A, 0), Some((6, true)), "Left Shift pressed");
        assert_eq!(keys.event(0x2A, up), Some((6, false)));
        assert_eq!(keys.event(0x3A, 0), Some((6, true)), "Caps Lock pressed");
        assert_eq!(keys.event(0x3A, up), Some((6, false)));
    }

    #[test]
    fn the_left_ctrl_of_altgr_is_not_a_left_ctrl() {
        let (e0, up) = (RI_KEY_E0 as u16, RI_KEY_BREAK as u16);
        // AltGr: a left Ctrl, then the right Alt at the same time, going the same way.
        assert!(is_altgr_ctrl((0x1D, 0, 500), Some((0x38, e0, 500))));
        assert!(is_altgr_ctrl((0x1D, up, 900), Some((0x38, e0 | up, 900))));
        // A left Ctrl pressed by hand: nothing after it, or another key, or later.
        assert!(!is_altgr_ctrl((0x1D, 0, 500), None));
        assert!(!is_altgr_ctrl((0x1D, 0, 500), Some((0x38, 0, 500))), "left Alt");
        assert!(!is_altgr_ctrl((0x1D, 0, 500), Some((0x38, e0, 516))), "Right Alt pressed after it");
        assert!(!is_altgr_ctrl((0x1D, 0, 500), Some((0x38, e0 | up, 500))), "Right Alt let go");
        assert!(!is_altgr_ctrl((0x1D, e0, 500), Some((0x38, e0, 500))), "right Ctrl");
    }

    #[test]
    fn a_key_alone_let_go_out_of_sight_is_let_go() {
        let e0 = RI_KEY_E0 as u16;
        let mut keys = LoneKeys::new(vec![(lone_key(Key::AltRight).unwrap(), 6), (lone_key(Key::ControlRight).unwrap(), 2)]);
        assert!(!keys.any_held());
        assert_eq!(keys.event(0x38, e0), Some((6, true)));
        assert!(keys.any_held());
        // Windows has not said it is down yet (another layout may give it another key code).
        assert_eq!(keys.missed_releases(|_| false), Vec::<usize>::new());
        assert_eq!(keys.missed_releases(|key| key.virtual_key == VK_RMENU), Vec::<usize>::new(), "still down");
        // Let go on another desktop: no release came, but Windows says it is up.
        assert_eq!(keys.missed_releases(|_| false), vec![6]);
        assert!(!keys.any_held());
        assert_eq!(keys.event(0x38, e0), Some((6, true)), "the next press counts");
    }

    #[test]
    fn invalid_text_is_rejected() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("Ctrl+Alt+"), None);
        assert_eq!(parse("Hyper+R"), None);
    }
}
