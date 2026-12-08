//! Global hotkeys through the system's hot keys (the global-hotkey crate, which uses Carbon's
//! RegisterEventHotKey: no Accessibility permission is needed). A key alone cannot be one.

use std::sync::{Arc, Mutex};

use eframe::egui::Key;
use global_hotkey::hotkey::{self, Code, HotKey};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::hotkeys::Binding;

/// Whether `key` can be part of a global hotkey.
pub fn supports(key: Key) -> bool {
    code(key).is_some()
}

/// A key alone (for push-to-talk) cannot be a hotkey on macOS.
pub fn alone(_key: Key) -> bool {
    false
}

/// Only asked about keys alone, which macOS does not have.
pub fn other_key_down() -> bool {
    false
}

/// The hotkey for a combination as Settings stores it ("Ctrl+Alt+R", "Shift+Cmd+F9").
fn parse(text: &str) -> Option<HotKey> {
    let mut parts: Vec<&str> = text.split('+').collect();
    let key = Key::from_name(parts.pop()?)?;
    let mut mods = hotkey::Modifiers::empty();
    for part in parts {
        mods |= match part {
            "Ctrl" => hotkey::Modifiers::CONTROL,
            "Alt" => hotkey::Modifiers::ALT,
            "Shift" => hotkey::Modifiers::SHIFT,
            "Cmd" => hotkey::Modifiers::META,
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
}

impl GlobalHotkeys {
    /// Starts listening (on the main thread, whose run loop delivers the keys); `on_key` gets the
    /// index (in the last `bind`) of a hotkey and whether it was pressed (`true`) or let go.
    pub fn new(on_key: impl Fn(usize, bool) + Send + Sync + 'static) -> Result<Self, String> {
        let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        let bound: Arc<Mutex<Vec<(HotKey, usize)>>> = Arc::default();
        let handler_bound = bound.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            let index = handler_bound.lock().unwrap().iter().find(|(hotkey, _)| hotkey.id() == event.id).map(|(_, i)| *i);
            if let Some(index) = index {
                on_key(index, event.state == HotKeyState::Pressed);
            }
        }));
        Ok(Self { manager, bound })
    }

    /// Replaces the registered hotkeys; returns the ones that could not be registered.
    pub fn bind(&mut self, bindings: &[Binding]) -> Vec<String> {
        self.unbind();
        let mut bound = Vec::new();
        let mut failed = Vec::new();
        for (index, binding) in bindings.iter().enumerate() {
            match parse(&binding.text) {
                Some(hotkey) if self.manager.register(hotkey).is_ok() => bound.push((hotkey, index)),
                _ => failed.push(binding.text.clone()),
            }
        }
        *self.bound.lock().unwrap() = bound;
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
        let bound = std::mem::take(&mut *self.bound.lock().unwrap());
        let hotkeys: Vec<HotKey> = bound.iter().map(|(hotkey, _)| *hotkey).collect();
        let _ = self.manager.unregister_all(&hotkeys);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_combinations_become_hotkeys() {
        let ctrl_alt = Some(hotkey::Modifiers::CONTROL | hotkey::Modifiers::ALT);
        assert_eq!(parse("Ctrl+Alt+R"), Some(HotKey::new(ctrl_alt, Code::KeyR)));
        assert_eq!(parse("Cmd+Shift+5"), Some(HotKey::new(Some(hotkey::Modifiers::META | hotkey::Modifiers::SHIFT), Code::Digit5)));
        assert_eq!(parse("F9"), Some(HotKey::new(None, Code::F9)));
        assert_eq!(parse("Hyper+R"), None);
        assert!(!alone(Key::A));
    }
}
