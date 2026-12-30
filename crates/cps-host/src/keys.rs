//! Keyboard tracking for the GPU window.
//!
//! Provides both [`Keys`] (tracking `winit` [`KeyCode`] values per step) and
//! [`Keyboard`] (mapping physical keys to the binding vocabulary [`Key`],
//! gating on window focus, and collecting typed text and room-code chords).

use std::collections::HashSet;

use winit::keyboard::{Key as LogicalKey, NamedKey, PhysicalKey};
pub use winit::keyboard::KeyCode;

/// The most typed keys kept between game frames.
const TYPED_MAX: usize = 32;

/// Platform-independent key vocabulary used by TOML bindings files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Key0,
    Key1,
    Key2,
    Key3,
    Key4,
    Key5,
    Key6,
    Key7,
    Key8,
    Key9,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    Down,
    Left,
    Right,
    Up,
    Apostrophe,
    Backquote,
    Backslash,
    Comma,
    Equal,
    LeftBracket,
    Minus,
    Period,
    RightBracket,
    Semicolon,
    Slash,
    Backspace,
    Delete,
    End,
    Enter,
    Escape,
    Home,
    Insert,
    Menu,
    PageDown,
    PageUp,
    Pause,
    Space,
    Tab,
    NumLock,
    CapsLock,
    ScrollLock,
    LeftShift,
    RightShift,
    LeftCtrl,
    RightCtrl,
    NumPad0,
    NumPad1,
    NumPad2,
    NumPad3,
    NumPad4,
    NumPad5,
    NumPad6,
    NumPad7,
    NumPad8,
    NumPad9,
    NumPadDot,
    NumPadSlash,
    NumPadAsterisk,
    NumPadMinus,
    NumPadPlus,
    NumPadEnter,
    LeftAlt,
    RightAlt,
    LeftSuper,
    RightSuper,
    Unknown,
}

/// A key typed while text entry is open: a character or an editing key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypedKey {
    Char(char),
    Erase,
    EraseAhead,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
    Escape,
}

/// Held and newly pressed [`KeyCode`] values for a step.
#[derive(Clone, Debug, Default)]
pub struct Keys {
    held: HashSet<KeyCode>,
    pressed: Vec<KeyCode>,
}

impl Keys {
    /// Record a key going down or up. Repeats are not recorded as new presses.
    pub fn key(&mut self, key: KeyCode, down: bool, repeat: bool) {
        if down {
            if !repeat && self.held.insert(key) {
                self.pressed.push(key);
            }
        } else {
            self.held.remove(&key);
        }
    }

    /// Clear held keys when the window loses focus.
    pub fn lose_focus(&mut self) {
        self.held.clear();
    }

    pub fn held(&self, key: KeyCode) -> bool {
        self.held.contains(&key)
    }

    pub fn pressed(&self, key: KeyCode) -> bool {
        self.pressed.contains(&key)
    }

    pub fn end_step(&mut self) {
        self.pressed.clear();
    }
}

/// Convert a logical key event and its text into [`TypedKey`] entries.
pub fn typed_keys(logical: &LogicalKey, text: Option<&str>, repeat: bool) -> Vec<TypedKey> {
    let named = match logical {
        LogicalKey::Named(NamedKey::Backspace) => Some(TypedKey::Erase),
        LogicalKey::Named(NamedKey::Delete) => Some(TypedKey::EraseAhead),
        LogicalKey::Named(NamedKey::ArrowLeft) => Some(TypedKey::Left),
        LogicalKey::Named(NamedKey::ArrowRight) => Some(TypedKey::Right),
        LogicalKey::Named(NamedKey::ArrowUp) => Some(TypedKey::Up),
        LogicalKey::Named(NamedKey::ArrowDown) => Some(TypedKey::Down),
        LogicalKey::Named(NamedKey::Home) => Some(TypedKey::Home),
        LogicalKey::Named(NamedKey::End) => Some(TypedKey::End),
        LogicalKey::Named(NamedKey::Enter) => {
            return if repeat {
                Vec::new()
            } else {
                vec![TypedKey::Enter]
            }
        }
        LogicalKey::Named(NamedKey::Escape) => {
            return if repeat {
                Vec::new()
            } else {
                vec![TypedKey::Escape]
            }
        }
        _ => None,
    };
    match named {
        Some(key) => vec![key],
        None => text
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_control())
            .map(TypedKey::Char)
            .collect(),
    }
}

/// Every `winit` key code with a binding name, paired with its [`Key`].
pub const CODES: &[(KeyCode, Key)] = &[
    (KeyCode::Digit0, Key::Key0),
    (KeyCode::Digit1, Key::Key1),
    (KeyCode::Digit2, Key::Key2),
    (KeyCode::Digit3, Key::Key3),
    (KeyCode::Digit4, Key::Key4),
    (KeyCode::Digit5, Key::Key5),
    (KeyCode::Digit6, Key::Key6),
    (KeyCode::Digit7, Key::Key7),
    (KeyCode::Digit8, Key::Key8),
    (KeyCode::Digit9, Key::Key9),
    (KeyCode::KeyA, Key::A),
    (KeyCode::KeyB, Key::B),
    (KeyCode::KeyC, Key::C),
    (KeyCode::KeyD, Key::D),
    (KeyCode::KeyE, Key::E),
    (KeyCode::KeyF, Key::F),
    (KeyCode::KeyG, Key::G),
    (KeyCode::KeyH, Key::H),
    (KeyCode::KeyI, Key::I),
    (KeyCode::KeyJ, Key::J),
    (KeyCode::KeyK, Key::K),
    (KeyCode::KeyL, Key::L),
    (KeyCode::KeyM, Key::M),
    (KeyCode::KeyN, Key::N),
    (KeyCode::KeyO, Key::O),
    (KeyCode::KeyP, Key::P),
    (KeyCode::KeyQ, Key::Q),
    (KeyCode::KeyR, Key::R),
    (KeyCode::KeyS, Key::S),
    (KeyCode::KeyT, Key::T),
    (KeyCode::KeyU, Key::U),
    (KeyCode::KeyV, Key::V),
    (KeyCode::KeyW, Key::W),
    (KeyCode::KeyX, Key::X),
    (KeyCode::KeyY, Key::Y),
    (KeyCode::KeyZ, Key::Z),
    (KeyCode::F1, Key::F1),
    (KeyCode::F2, Key::F2),
    (KeyCode::F3, Key::F3),
    (KeyCode::F4, Key::F4),
    (KeyCode::F5, Key::F5),
    (KeyCode::F6, Key::F6),
    (KeyCode::F7, Key::F7),
    (KeyCode::F8, Key::F8),
    (KeyCode::F9, Key::F9),
    (KeyCode::F10, Key::F10),
    (KeyCode::F11, Key::F11),
    (KeyCode::F12, Key::F12),
    (KeyCode::F13, Key::F13),
    (KeyCode::F14, Key::F14),
    (KeyCode::F15, Key::F15),
    (KeyCode::ArrowDown, Key::Down),
    (KeyCode::ArrowLeft, Key::Left),
    (KeyCode::ArrowRight, Key::Right),
    (KeyCode::ArrowUp, Key::Up),
    (KeyCode::Quote, Key::Apostrophe),
    (KeyCode::Backquote, Key::Backquote),
    (KeyCode::Backslash, Key::Backslash),
    (KeyCode::Comma, Key::Comma),
    (KeyCode::Equal, Key::Equal),
    (KeyCode::BracketLeft, Key::LeftBracket),
    (KeyCode::Minus, Key::Minus),
    (KeyCode::Period, Key::Period),
    (KeyCode::BracketRight, Key::RightBracket),
    (KeyCode::Semicolon, Key::Semicolon),
    (KeyCode::Slash, Key::Slash),
    (KeyCode::Backspace, Key::Backspace),
    (KeyCode::Delete, Key::Delete),
    (KeyCode::End, Key::End),
    (KeyCode::Enter, Key::Enter),
    (KeyCode::Escape, Key::Escape),
    (KeyCode::Home, Key::Home),
    (KeyCode::Insert, Key::Insert),
    (KeyCode::ContextMenu, Key::Menu),
    (KeyCode::PageDown, Key::PageDown),
    (KeyCode::PageUp, Key::PageUp),
    (KeyCode::Pause, Key::Pause),
    (KeyCode::Space, Key::Space),
    (KeyCode::Tab, Key::Tab),
    (KeyCode::NumLock, Key::NumLock),
    (KeyCode::CapsLock, Key::CapsLock),
    (KeyCode::ScrollLock, Key::ScrollLock),
    (KeyCode::ShiftLeft, Key::LeftShift),
    (KeyCode::ShiftRight, Key::RightShift),
    (KeyCode::ControlLeft, Key::LeftCtrl),
    (KeyCode::ControlRight, Key::RightCtrl),
    (KeyCode::Numpad0, Key::NumPad0),
    (KeyCode::Numpad1, Key::NumPad1),
    (KeyCode::Numpad2, Key::NumPad2),
    (KeyCode::Numpad3, Key::NumPad3),
    (KeyCode::Numpad4, Key::NumPad4),
    (KeyCode::Numpad5, Key::NumPad5),
    (KeyCode::Numpad6, Key::NumPad6),
    (KeyCode::Numpad7, Key::NumPad7),
    (KeyCode::Numpad8, Key::NumPad8),
    (KeyCode::Numpad9, Key::NumPad9),
    (KeyCode::NumpadDecimal, Key::NumPadDot),
    (KeyCode::NumpadDivide, Key::NumPadSlash),
    (KeyCode::NumpadMultiply, Key::NumPadAsterisk),
    (KeyCode::NumpadSubtract, Key::NumPadMinus),
    (KeyCode::NumpadAdd, Key::NumPadPlus),
    (KeyCode::NumpadEnter, Key::NumPadEnter),
    (KeyCode::AltLeft, Key::LeftAlt),
    (KeyCode::AltRight, Key::RightAlt),
    (KeyCode::SuperLeft, Key::LeftSuper),
    (KeyCode::SuperRight, Key::RightSuper),
];

/// Map a `winit` physical key to its [`Key`] if it has a binding name.
pub fn key_from_physical(key: PhysicalKey) -> Option<Key> {
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    CODES.iter().find(|&&(c, _)| c == code).map(|&(_, k)| k)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomCodeShortcut {
    Copy,
    Paste,
}

/// Focus-gated keyboard state in the [`Key`] vocabulary, plus typed text and
/// room-code copy/paste chords.
#[derive(Clone, Debug, Default)]
pub struct Keyboard {
    held: Vec<Key>,
    pressed: Option<Key>,
    typed: Vec<TypedKey>,
    focused: bool,
    copy_room_code: bool,
    paste_room_code: bool,
    room_code_shortcut: Option<RoomCodeShortcut>,
}

impl Keyboard {
    /// A keyboard whose window opens focused.
    pub fn focused() -> Self {
        Keyboard {
            focused: true,
            ..Keyboard::default()
        }
    }

    /// Record a physical key going down or up. Repeats hold without pressing.
    pub fn key(&mut self, key: PhysicalKey, down: bool, repeat: bool) {
        let Some(key) = key_from_physical(key) else {
            return;
        };
        if !self.focused {
            return;
        }
        if down {
            if !self.held.contains(&key) {
                self.held.push(key);
            }
            if !repeat && self.pressed.is_none() {
                self.pressed = Some(key);
            }
        } else {
            self.held.retain(|&k| k != key);
        }
    }

    /// Record a key press's text, repeats included.
    pub fn text(&mut self, logical: &LogicalKey, text: Option<&str>, repeat: bool) {
        if !self.focused {
            return;
        }
        let room = TYPED_MAX.saturating_sub(self.typed.len());
        self.typed
            .extend(typed_keys(logical, text, repeat).into_iter().take(room));
    }

    pub fn set_room_code_shortcuts(&mut self, copy: bool, paste: bool) {
        self.copy_room_code = copy;
        self.paste_room_code = paste;
    }

    /// Consume Ctrl+C or Ctrl+V only when enabled for the current screen.
    pub fn room_code_key(&mut self, logical: &LogicalKey, repeat: bool) -> bool {
        if !self.focused
            || !(self.is_down(Key::LeftCtrl) || self.is_down(Key::RightCtrl))
            || [Key::LeftAlt, Key::RightAlt, Key::LeftSuper, Key::RightSuper]
                .into_iter()
                .any(|key| self.is_down(key))
        {
            return false;
        }
        let LogicalKey::Character(letter) = logical else {
            return false;
        };
        let shortcut = if self.copy_room_code && letter.eq_ignore_ascii_case("c") {
            RoomCodeShortcut::Copy
        } else if self.paste_room_code && letter.eq_ignore_ascii_case("v") {
            RoomCodeShortcut::Paste
        } else {
            return false;
        };
        if !repeat {
            self.room_code_shortcut = Some(shortcut);
        }
        true
    }

    pub fn take_room_code_shortcut(&mut self) -> Option<RoomCodeShortcut> {
        self.room_code_shortcut.take()
    }

    /// Update window focus. Losing focus clears all held keys and queues.
    pub fn focus(&mut self, focused: bool) {
        self.focused = focused;
        if !focused {
            self.held.clear();
            self.pressed = None;
            self.typed.clear();
            self.room_code_shortcut = None;
        }
    }

    pub fn take_typed(&mut self) -> Vec<TypedKey> {
        std::mem::take(&mut self.typed)
    }

    pub fn has_focus(&self) -> bool {
        self.focused
    }

    pub fn is_down(&self, key: Key) -> bool {
        self.held.contains(&key)
    }

    pub fn take_pressed(&mut self) -> Option<Key> {
        self.pressed.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::{key_names, key_to_name, name_to_key, BindingsTable};

    #[test]
    fn every_binding_name_has_one_winit_code() {
        for name in key_names() {
            let key = name_to_key(name).unwrap();
            let codes: Vec<_> = CODES.iter().filter(|&&(_, k)| k == key).collect();
            assert_eq!(codes.len(), 1, "{name}: {codes:?}");
        }
        assert_eq!(CODES.len(), key_names().count());
    }

    #[test]
    fn physical_keys_map_to_expected_binding_names() {
        for (code, name) in [
            (KeyCode::KeyA, "A"),
            (KeyCode::KeyZ, "Z"),
            (KeyCode::Digit1, "Key1"),
            (KeyCode::Digit5, "Key5"),
            (KeyCode::Enter, "Enter"),
            (KeyCode::NumpadEnter, "NumPadEnter"),
            (KeyCode::Backspace, "Backspace"),
            (KeyCode::Space, "Space"),
            (KeyCode::Escape, "Escape"),
            (KeyCode::ArrowRight, "Right"),
            (KeyCode::Quote, "Apostrophe"),
            (KeyCode::BracketLeft, "LeftBracket"),
            (KeyCode::ContextMenu, "Menu"),
            (KeyCode::ControlRight, "RightCtrl"),
            (KeyCode::NumpadDecimal, "NumPadDot"),
        ] {
            let key = key_from_physical(PhysicalKey::Code(code)).unwrap();
            assert_eq!(key_to_name(key).unwrap(), name);
        }
        assert_eq!(key_from_physical(PhysicalKey::Code(KeyCode::PrintScreen)), None);
    }

    #[test]
    fn bindings_round_trip_every_key_name() {
        let defaults = BindingsTable::default();
        for name in key_names() {
            let key = name_to_key(name).unwrap();
            let mut table = defaults;
            let taken = defaults.entries().iter().any(|&(_, k)| k == key)
                || defaults.menu.all().contains(&key);
            if key == Key::Escape || taken {
                continue;
            }
            table.p1.buttons[0] = key;
            let back = BindingsTable::from_toml(&table.to_toml()).unwrap();
            assert_eq!(back.p1.buttons[0], key, "{name}");
            let &(code, _) = CODES.iter().find(|&&(_, k)| k == key).unwrap();
            assert_eq!(key_from_physical(PhysicalKey::Code(code)), Some(key), "{name}");
        }
    }

    #[test]
    fn focus_gates_keyboard_and_keys_tracks_taps() {
        let a = PhysicalKey::Code(KeyCode::KeyA);
        let mut keys = Keyboard::focused();
        keys.key(a, true, false);
        assert!(keys.is_down(Key::A));
        assert_eq!(keys.take_pressed(), Some(Key::A));
        assert_eq!(keys.take_pressed(), None);
        keys.key(a, true, true);
        assert_eq!(keys.take_pressed(), None);
        keys.focus(false);
        assert!(!keys.is_down(Key::A));
        keys.key(PhysicalKey::Code(KeyCode::KeyS), true, false);
        assert!(!keys.is_down(Key::S));

        let mut kc = Keys::default();
        kc.key(KeyCode::Enter, true, false);
        kc.key(KeyCode::Enter, false, false);
        assert!(kc.pressed(KeyCode::Enter));
        assert!(!kc.held(KeyCode::Enter));
        kc.end_step();
        assert!(!kc.pressed(KeyCode::Enter));
    }

    #[test]
    fn room_code_chords_require_focus_and_enabled_flags() {
        let copy = LogicalKey::Character("c".into());
        let paste = LogicalKey::Character("V".into());
        let mut keys = Keyboard::focused();
        keys.key(PhysicalKey::Code(KeyCode::ControlLeft), true, false);
        assert!(!keys.room_code_key(&copy, false));
        keys.set_room_code_shortcuts(true, false);
        assert!(keys.room_code_key(&copy, false));
        assert_eq!(keys.take_room_code_shortcut(), Some(RoomCodeShortcut::Copy));
        keys.set_room_code_shortcuts(false, true);
        keys.key(PhysicalKey::Code(KeyCode::AltRight), true, false);
        assert!(!keys.room_code_key(&paste, false));
        keys.key(PhysicalKey::Code(KeyCode::AltRight), false, false);
        assert!(keys.room_code_key(&paste, false));
        assert_eq!(keys.take_room_code_shortcut(), Some(RoomCodeShortcut::Paste));
    }

    #[test]
    fn typed_keys_handle_editing_and_cap_queue() {
        use winit::keyboard::SmolStr;
        let ch = |c: &str| LogicalKey::Character(SmolStr::new(c));
        assert_eq!(typed_keys(&ch("a"), Some("a"), false), [TypedKey::Char('a')]);
        assert!(typed_keys(&LogicalKey::Named(NamedKey::Enter), Some("\r"), true).is_empty());
        assert_eq!(
            typed_keys(&LogicalKey::Named(NamedKey::Backspace), Some("\u{8}"), true),
            [TypedKey::Erase]
        );
        let mut keys = Keyboard::focused();
        for _ in 0..100 {
            keys.text(&ch("q"), Some("q"), false);
        }
        assert_eq!(keys.take_typed().len(), TYPED_MAX);
        assert!(keys.take_typed().is_empty());
    }
}
