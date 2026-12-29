use retro_terminal::KeyboardModes;
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

use crate::layout::{Axis, Direction, PaneId};
use crate::settings;

pub(crate) mod shortcuts;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Copy,
    Paste,
    ReloadConfig,
    Settings,
    Panel,
    Zoom(Zoom),
    CyclePane(bool),
    NewTab,
    /// Asks before it closes the focused pane.
    ClosePane,
    CloseConfirmed(PaneId),
    NextTab,
    PreviousTab,
    Split(Axis),
    Focus(Direction),
    Resize(Direction),
    Bytes(Vec<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Zoom {
    In,
    Out,
    Reset,
}

/// The keys pressed in a menu or a panel and not released yet. Their repeats must not reach the
/// shell after the menu closes.
#[derive(Default)]
pub(crate) struct ModalKeys(Vec<PhysicalKey>);

impl ModalKeys {
    /// Records a pressed key. Returns true when the event must be dropped.
    pub(crate) fn blocks(&mut self, key: PhysicalKey, repeat: bool, modal: bool) -> bool {
        if !repeat {
            self.release(key);
            if modal {
                self.0.push(key);
            }
        }
        repeat && !modal && self.0.contains(&key)
    }

    pub(crate) fn release(&mut self, key: PhysicalKey) {
        self.0.retain(|&held| held != key);
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// A held key must not confirm, leave, or reopen a menu or a panel.
pub(crate) fn ignores_repeat(key: &Key<&str>, modifiers: ModifiersState) -> bool {
    match key {
        Key::Named(NamedKey::Enter | NamedKey::Escape | NamedKey::Space) => true,
        Key::Character(_) => {
            modifiers.control_key()
                && !matches!(shortcuts::action(key, modifiers), Some(Action::Zoom(_)))
        }
        _ => false,
    }
}

pub(crate) fn key(
    key: Key<&str>,
    text: Option<&str>,
    physical: PhysicalKey,
    modifiers: ModifiersState,
    modes: KeyboardModes,
) -> Option<Action> {
    use NamedKey as Named;
    let ctrl = modifiers.control_key();
    let shift = modifiers.shift_key();
    let alt = modifiers.alt_key();
    if modifiers.super_key() {
        return None;
    }
    if let Some(action) = shortcuts::action(&key, modifiers) {
        return Some(action);
    }
    if modes.application_keypad
        && modifiers.is_empty()
        && let Some(suffix) = keypad(physical)
    {
        return Some(Action::Bytes(vec![0x1b, b'O', suffix]));
    }
    let modifier = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    if let Key::Named(named) = key
        && let Some((code, kind)) = special(named)
    {
        let bytes = if modifier > 1 {
            format!("\x1b[{};{modifier}{}", code.unwrap_or(1), kind as char).into_bytes()
        } else if let Some(code) = code {
            format!("\x1b[{code}{}", kind as char).into_bytes()
        } else {
            let application = matches!(named, Named::F1 | Named::F2 | Named::F3 | Named::F4)
                || modes.application_cursor;
            vec![0x1b, if application { b'O' } else { b'[' }, kind]
        };
        return Some(Action::Bytes(bytes));
    }
    let mut bytes = match key {
        Key::Named(Named::Enter) => vec![b'\r'],
        Key::Named(Named::Tab) if shift => return Some(Action::Bytes(b"\x1b[Z".to_vec())),
        Key::Named(Named::Tab) => vec![b'\t'],
        Key::Named(Named::Escape) => vec![0x1b],
        Key::Named(Named::Backspace) => vec![if ctrl { 8 } else { 127 }],
        Key::Named(Named::Space) if ctrl => vec![0],
        Key::Character(character) if ctrl => vec![control_byte(character)?],
        Key::Character(character) => text.unwrap_or(character).as_bytes().to_vec(),
        Key::Named(Named::Space) => vec![b' '],
        _ => return None,
    };
    if alt {
        bytes.insert(0, 0x1b);
    }
    Some(Action::Bytes(bytes))
}

/// Keys of the open settings panel. Ctrl+Shift+S closes it like Escape.
pub(crate) fn settings_key(key: Key<&str>, modifiers: ModifiersState) -> Option<settings::Key> {
    use settings::Key as Panel;
    if shortcuts::settings_toggle(&key, modifiers) {
        return Some(Panel::Escape);
    }
    match key {
        Key::Named(NamedKey::Tab) if modifiers.shift_key() => Some(Panel::PreviousCategory),
        Key::Named(NamedKey::Tab) => Some(Panel::NextCategory),
        Key::Named(NamedKey::Home) => Some(Panel::First),
        Key::Named(NamedKey::End) => Some(Panel::Last),
        Key::Named(NamedKey::Space) => Some(Panel::Activate),
        Key::Named(NamedKey::ArrowUp) => Some(Panel::Up),
        Key::Named(NamedKey::ArrowDown) => Some(Panel::Down),
        Key::Named(NamedKey::ArrowLeft) => Some(Panel::Left),
        Key::Named(NamedKey::ArrowRight) => Some(Panel::Right),
        Key::Named(NamedKey::Enter) => Some(Panel::Enter),
        Key::Named(NamedKey::Escape) => Some(Panel::Escape),
        _ => None,
    }
}

pub(crate) fn settings_text_key(
    key: Key<&str>,
    modifiers: ModifiersState,
) -> Option<settings::Key> {
    if modifiers.control_key() || modifiers.alt_key() || modifiers.super_key() {
        return None;
    }
    match key {
        Key::Named(NamedKey::Backspace) => Some(settings::Key::Backspace),
        Key::Character(text) if text.len() == 1 => {
            Some(settings::Key::Character(char::from(text.as_bytes()[0])))
        }
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn name_entry_maps_typing_and_backspace_without_capturing_shortcuts() {
    let none = ModifiersState::empty();
    assert_eq!(
        settings_text_key(Key::Character("a"), none),
        Some(settings::Key::Character('a'))
    );
    assert_eq!(
        settings_text_key(Key::Named(NamedKey::Backspace), none),
        Some(settings::Key::Backspace)
    );
    assert_eq!(
        settings_text_key(Key::Character("a"), ModifiersState::CONTROL),
        None
    );
    assert_eq!(settings_key(Key::Character("a"), none), None);
}

fn control_byte(character: &str) -> Option<u8> {
    let [byte] = *character.as_bytes() else {
        return None;
    };
    match byte.to_ascii_uppercase() {
        b'@'..=b'_' => Some(byte.to_ascii_uppercase() & 0x1f),
        b' ' | b'2' => Some(0),
        b'3'..=b'7' => Some(byte - b'3' + 27),
        b'?' | b'8' => Some(127),
        _ => None,
    }
}

fn keypad(physical: PhysicalKey) -> Option<u8> {
    use KeyCode::*;
    Some(match physical {
        PhysicalKey::Code(Numpad0) => b'p',
        PhysicalKey::Code(Numpad1) => b'q',
        PhysicalKey::Code(Numpad2) => b'r',
        PhysicalKey::Code(Numpad3) => b's',
        PhysicalKey::Code(Numpad4) => b't',
        PhysicalKey::Code(Numpad5) => b'u',
        PhysicalKey::Code(Numpad6) => b'v',
        PhysicalKey::Code(Numpad7) => b'w',
        PhysicalKey::Code(Numpad8) => b'x',
        PhysicalKey::Code(Numpad9) => b'y',
        PhysicalKey::Code(NumpadDecimal) => b'n',
        PhysicalKey::Code(NumpadComma) => b'l',
        PhysicalKey::Code(NumpadAdd) => b'k',
        PhysicalKey::Code(NumpadSubtract) => b'm',
        PhysicalKey::Code(NumpadMultiply) => b'j',
        PhysicalKey::Code(NumpadDivide) => b'o',
        PhysicalKey::Code(NumpadEqual) => b'X',
        PhysicalKey::Code(NumpadEnter) => b'M',
        _ => return None,
    })
}

fn special(key: NamedKey) -> Option<(Option<u8>, u8)> {
    use NamedKey::*;
    Some(match key {
        ArrowUp => (None, b'A'),
        ArrowDown => (None, b'B'),
        ArrowRight => (None, b'C'),
        ArrowLeft => (None, b'D'),
        Home => (None, b'H'),
        End => (None, b'F'),
        F1 => (None, b'P'),
        F2 => (None, b'Q'),
        F3 => (None, b'R'),
        F4 => (None, b'S'),
        Insert => (Some(2), b'~'),
        Delete => (Some(3), b'~'),
        PageUp => (Some(5), b'~'),
        PageDown => (Some(6), b'~'),
        F5 => (Some(15), b'~'),
        F6 => (Some(17), b'~'),
        F7 => (Some(18), b'~'),
        F8 => (Some(19), b'~'),
        F9 => (Some(20), b'~'),
        F10 => (Some(21), b'~'),
        F11 => (Some(23), b'~'),
        F12 => (Some(24), b'~'),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_take_precedence_over_terminal_control_keys() {
        let physical = PhysicalKey::Code(KeyCode::KeyC);
        let modes = KeyboardModes::default();
        let ctrl = ModifiersState::CONTROL;
        assert_eq!(
            key(Key::Character("c"), None, physical, ctrl, modes),
            Some(Action::Bytes(vec![3]))
        );
        assert_eq!(
            key(
                Key::Character("C"),
                None,
                physical,
                ctrl | ModifiersState::SHIFT,
                modes
            ),
            Some(Action::Copy)
        );
        assert_eq!(
            key(
                Key::Character("V"),
                None,
                PhysicalKey::Code(KeyCode::KeyV),
                ctrl | ModifiersState::SHIFT,
                modes
            ),
            Some(Action::Paste)
        );
        let reload = PhysicalKey::Code(KeyCode::KeyR);
        assert_eq!(
            key(
                Key::Character("R"),
                None,
                reload,
                ctrl | ModifiersState::SHIFT,
                modes
            ),
            Some(Action::ReloadConfig)
        );
        assert_eq!(
            key(Key::Character("r"), None, reload, ctrl, modes),
            Some(Action::Bytes(vec![0x12]))
        );
    }

    #[test]
    fn tab_and_split_shortcuts_take_precedence_and_plain_keys_keep_their_bytes() {
        let modes = KeyboardModes::default();
        let ctrl = ModifiersState::CONTROL;
        let ctrl_shift = ctrl | ModifiersState::SHIFT;
        let alt = ModifiersState::ALT;
        let code = PhysicalKey::Code(KeyCode::KeyT);
        let character = |text, modifiers| key(Key::Character(text), None, code, modifiers, modes);
        let named = |named, modifiers| key(Key::Named(named), None, code, modifiers, modes);
        assert_eq!(character("T", ctrl_shift), Some(Action::NewTab));
        assert_eq!(character("W", ctrl_shift), Some(Action::ClosePane));
        assert_eq!(
            character("E", ctrl_shift),
            Some(Action::Split(Axis::Columns))
        );
        assert_eq!(character("O", ctrl_shift), Some(Action::Split(Axis::Rows)));
        assert_eq!(named(NamedKey::Tab, ctrl), Some(Action::NextTab));
        assert_eq!(named(NamedKey::Tab, ctrl_shift), Some(Action::PreviousTab));
        assert_eq!(
            named(NamedKey::PageDown, alt),
            Some(Action::CyclePane(true))
        );
        assert_eq!(named(NamedKey::PageUp, alt), Some(Action::CyclePane(false)));
        assert_eq!(named(NamedKey::PageDown, ctrl), Some(Action::NextTab));
        assert_eq!(named(NamedKey::PageUp, ctrl), Some(Action::PreviousTab));
        for (arrow, direction) in [
            (NamedKey::ArrowLeft, Direction::Left),
            (NamedKey::ArrowRight, Direction::Right),
            (NamedKey::ArrowUp, Direction::Up),
            (NamedKey::ArrowDown, Direction::Down),
        ] {
            assert_eq!(named(arrow, alt), Some(Action::Focus(direction)));
            assert_eq!(named(arrow, ctrl_shift), Some(Action::Resize(direction)));
        }

        assert_eq!(character("t", ctrl), Some(Action::Bytes(vec![0x14])));
        assert_eq!(character("w", ctrl), Some(Action::Bytes(vec![0x17])));
        assert_eq!(
            named(NamedKey::ArrowLeft, ctrl),
            Some(Action::Bytes(b"\x1b[1;5D".to_vec()))
        );
        assert_eq!(
            named(NamedKey::ArrowLeft, ModifiersState::SHIFT),
            Some(Action::Bytes(b"\x1b[1;2D".to_vec()))
        );
        assert_eq!(
            named(NamedKey::PageDown, ModifiersState::empty()),
            Some(Action::Bytes(b"\x1b[6~".to_vec()))
        );
        assert_eq!(
            named(NamedKey::PageDown, ctrl_shift),
            Some(Action::Bytes(b"\x1b[6;6~".to_vec()))
        );
        assert_eq!(
            named(NamedKey::ArrowUp, alt | ModifiersState::SHIFT),
            Some(Action::Bytes(b"\x1b[1;4A".to_vec()))
        );
    }

    #[test]
    fn zoom_keys_accept_shift_and_leave_the_other_chords_to_the_shell() {
        let ctrl = ModifiersState::CONTROL;
        let ctrl_shift = ctrl | ModifiersState::SHIFT;
        let press = |text, modifiers| {
            key(
                Key::Character(text),
                Some(text),
                PhysicalKey::Code(KeyCode::Minus),
                modifiers,
                KeyboardModes::default(),
            )
        };
        for modifiers in [ctrl, ctrl_shift] {
            for (text, zoom) in [
                ("+", Zoom::In),
                ("=", Zoom::In),
                ("-", Zoom::Out),
                ("0", Zoom::Reset),
            ] {
                assert_eq!(press(text, modifiers), Some(Action::Zoom(zoom)), "{text}");
            }
        }
        assert_eq!(press("_", ctrl_shift), Some(Action::Bytes(vec![0x1f])));
        assert_eq!(
            press("-", ModifiersState::ALT),
            Some(Action::Bytes(b"\x1b-".to_vec()))
        );
        assert_eq!(press("-", ctrl | ModifiersState::ALT), None);
        assert_eq!(press("-", ctrl | ModifiersState::SUPER), None);
        assert_eq!(
            press("0", ModifiersState::empty()),
            Some(Action::Bytes(b"0".to_vec()))
        );
    }

    #[test]
    fn a_key_held_past_the_end_of_a_menu_does_not_reach_the_shell() {
        let (enter, other) = (
            PhysicalKey::Code(KeyCode::Enter),
            PhysicalKey::Code(KeyCode::KeyA),
        );
        let mut keys = ModalKeys::default();
        assert!(!keys.blocks(enter, false, true));
        assert!(keys.blocks(enter, true, false));
        // Another key, such as Shift, does not end the hold.
        assert!(!keys.blocks(other, false, false));
        assert!(keys.blocks(enter, true, false));
        assert!(!keys.blocks(other, true, false));
        // After a release, a new press and its repeats belong to the shell.
        keys.release(enter);
        assert!(!keys.blocks(enter, false, false));
        assert!(!keys.blocks(enter, true, false));
    }

    #[test]
    fn a_held_key_moves_and_zooms_but_does_not_confirm() {
        let none = ModifiersState::empty();
        let ctrl = ModifiersState::CONTROL;
        let ctrl_shift = ctrl | ModifiersState::SHIFT;
        for (key, modifiers) in [
            (Key::Named(NamedKey::Enter), none),
            (Key::Named(NamedKey::Escape), none),
            (Key::Named(NamedKey::Space), none),
            (Key::Character("W"), ctrl_shift),
        ] {
            assert!(ignores_repeat(&key, modifiers), "{key:?}");
        }
        for (key, modifiers) in [
            (Key::Named(NamedKey::ArrowDown), none),
            (Key::Named(NamedKey::Backspace), none),
            (Key::Character("a"), none),
            (Key::Character("+"), ctrl),
        ] {
            assert!(!ignores_repeat(&key, modifiers), "{key:?}");
        }
    }

    #[test]
    fn settings_shortcut_and_panel_keys() {
        let modes = KeyboardModes::default();
        let code = PhysicalKey::Code(KeyCode::KeyP);
        let ctrl = ModifiersState::CONTROL;
        let ctrl_shift = ctrl | ModifiersState::SHIFT;
        assert_eq!(
            key(Key::Character("P"), None, code, ctrl_shift, modes),
            Some(Action::Panel)
        );
        assert_eq!(
            key(
                Key::Character("S"),
                None,
                PhysicalKey::Code(KeyCode::KeyS),
                ctrl_shift,
                modes
            ),
            Some(Action::Settings)
        );
        assert_eq!(
            key(Key::Character("p"), None, code, ctrl, modes),
            Some(Action::Bytes(vec![0x10]))
        );
        let none = ModifiersState::empty();
        for (named, expected) in [
            (NamedKey::ArrowUp, settings::Key::Up),
            (NamedKey::ArrowDown, settings::Key::Down),
            (NamedKey::ArrowLeft, settings::Key::Left),
            (NamedKey::ArrowRight, settings::Key::Right),
            (NamedKey::Enter, settings::Key::Enter),
            (NamedKey::Escape, settings::Key::Escape),
            (NamedKey::Tab, settings::Key::NextCategory),
            (NamedKey::Home, settings::Key::First),
            (NamedKey::End, settings::Key::Last),
            (NamedKey::Space, settings::Key::Activate),
        ] {
            assert_eq!(settings_key(Key::Named(named), none), Some(expected));
        }
        assert_eq!(
            settings_key(Key::Named(NamedKey::Tab), ModifiersState::SHIFT),
            Some(settings::Key::PreviousCategory)
        );
        assert_eq!(
            settings_key(Key::Character("S"), ctrl_shift),
            Some(settings::Key::Escape)
        );
        assert_eq!(settings_key(Key::Character("s"), none), None);
        assert_eq!(settings_key(Key::Character("q"), ctrl_shift), None);
    }

    #[test]
    fn shortcuts_use_logical_characters_and_terminal_modifiers_stay_exact() {
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let physical = PhysicalKey::Code(KeyCode::KeyS);
        let terminal = |character, modifiers| {
            key(
                Key::Character(character),
                None,
                physical,
                modifiers,
                KeyboardModes::default(),
            )
        };
        assert_eq!(terminal("c", ctrl_shift), Some(Action::Copy));
        assert_eq!(terminal("z", ctrl_shift), Some(Action::Bytes(vec![26])));
        assert_eq!(
            terminal("s", ctrl_shift | ModifiersState::ALT),
            Some(Action::Bytes(vec![0x1b, 19]))
        );
        assert_eq!(terminal("s", ctrl_shift | ModifiersState::SUPER), None);
        assert_eq!(
            settings_key(
                Key::Character("s"),
                ctrl_shift | ModifiersState::ALT | ModifiersState::SUPER
            ),
            Some(settings::Key::Escape)
        );
    }

    #[test]
    fn applications_can_switch_cursor_and_keypad_modes() {
        let modes = KeyboardModes {
            application_cursor: true,
            application_keypad: true,
        };
        let arrow = Key::Named(NamedKey::ArrowUp);
        let physical = PhysicalKey::Code(KeyCode::ArrowUp);
        assert_eq!(
            key(
                arrow.clone(),
                None,
                physical,
                ModifiersState::empty(),
                KeyboardModes::default()
            ),
            Some(Action::Bytes(b"\x1b[A".to_vec()))
        );
        assert_eq!(
            key(
                arrow.clone(),
                None,
                physical,
                ModifiersState::empty(),
                modes
            ),
            Some(Action::Bytes(b"\x1bOA".to_vec()))
        );
        assert_eq!(
            key(arrow, None, physical, ModifiersState::CONTROL, modes),
            Some(Action::Bytes(b"\x1b[1;5A".to_vec()))
        );
        assert_eq!(
            key(
                Key::Character("3"),
                Some("3"),
                PhysicalKey::Code(KeyCode::Numpad3),
                ModifiersState::empty(),
                modes
            ),
            Some(Action::Bytes(b"\x1bOs".to_vec()))
        );
    }
}
