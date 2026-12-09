use alacritty_terminal::term::TermMode;

use crate::Position;

/// Input to the foreground program in a session.
#[derive(Clone, Copy, Debug)]
pub enum Input<'a> {
    /// UTF-8 text from normal typing or an input method.
    Text(&'a str),
    /// Pasted text, encoded according to the terminal's current paste mode.
    Paste(&'a str),
    /// Bytes already encoded by the caller, such as a keyboard escape sequence.
    Bytes(&'a [u8]),
    /// A mouse event, encoded according to the terminal's current mouse mode.
    Mouse(MouseEvent),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press(MouseButton),
    Release(MouseButton),
    /// Pointer motion, with the button that is held down, if any.
    Motion(Option<MouseButton>),
}

/// A mouse event at a zero-based grid position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    pub action: MouseAction,
    pub position: Position,
    pub ctrl: bool,
    pub alt: bool,
}

pub(crate) fn encode(input: Input<'_>, mode: TermMode) -> Vec<u8> {
    let bracketed = mode.contains(TermMode::BRACKETED_PASTE);
    match input {
        Input::Mouse(event) => encode_mouse(event, mode).unwrap_or_default(),
        Input::Text(text) => text.as_bytes().to_vec(),
        Input::Bytes(bytes) => bytes.to_vec(),
        Input::Paste(text) if bracketed => {
            let mut bytes = Vec::with_capacity(text.len() + 12);
            bytes.extend_from_slice(b"\x1b[200~");
            bytes.extend(
                text.bytes()
                    .filter(|byte| !matches!(byte, b'\x1b' | b'\x03')),
            );
            bytes.extend_from_slice(b"\x1b[201~");
            bytes
        }
        Input::Paste(text) => text.replace("\r\n", "\r").replace('\n', "\r").into_bytes(),
    }
}

fn encode_mouse(event: MouseEvent, mode: TermMode) -> Option<Vec<u8>> {
    let reported = match event.action {
        MouseAction::Press(_) | MouseAction::Release(_) => mode.intersects(TermMode::MOUSE_MODE),
        MouseAction::Motion(Some(_)) => {
            mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
        }
        MouseAction::Motion(None) => mode.contains(TermMode::MOUSE_MOTION),
    };
    if !reported {
        return None;
    }
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let (button, motion) = match event.action {
        MouseAction::Press(button) => (Some(button), false),
        MouseAction::Release(MouseButton::WheelUp | MouseButton::WheelDown) => return None,
        MouseAction::Release(button) => (sgr.then_some(button), false),
        MouseAction::Motion(button) => (button, true),
    };
    let mut code = match button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        None => 3,
        Some(MouseButton::WheelUp) => 64,
        Some(MouseButton::WheelDown) => 65,
    };
    if motion {
        code += 32;
    }
    if event.alt {
        code += 8;
    }
    if event.ctrl {
        code += 16;
    }
    let column = u32::from(event.position.column) + 1;
    let row = u32::from(event.position.row) + 1;
    if sgr {
        let suffix = if matches!(event.action, MouseAction::Release(_)) {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{column};{row}{suffix}").into_bytes());
    }
    let byte = |value: u32| u8::try_from(value + 32).ok();
    Some(vec![
        0x1b,
        b'[',
        b'M',
        byte(code)?,
        byte(column)?,
        byte(row)?,
    ])
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::term::TermMode;

    use super::{Input, MouseAction, MouseButton, MouseEvent, encode};
    use crate::Position;

    fn mouse(action: MouseAction) -> Input<'static> {
        Input::Mouse(MouseEvent {
            action,
            position: Position { row: 4, column: 9 },
            ctrl: false,
            alt: false,
        })
    }

    #[test]
    fn mouse_is_not_reported_without_a_mouse_mode() {
        assert!(
            encode(
                mouse(MouseAction::Press(MouseButton::Left)),
                TermMode::empty()
            )
            .is_empty()
        );
    }

    #[test]
    fn sgr_mouse_reports_press_release_and_modifiers() {
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(
            encode(mouse(MouseAction::Press(MouseButton::Right)), mode),
            b"\x1b[<2;10;5M"
        );
        assert_eq!(
            encode(mouse(MouseAction::Release(MouseButton::Right)), mode),
            b"\x1b[<2;10;5m"
        );
        let event = MouseEvent {
            action: MouseAction::Press(MouseButton::WheelUp),
            position: Position { row: 0, column: 0 },
            ctrl: true,
            alt: true,
        };
        assert_eq!(encode(Input::Mouse(event), mode), b"\x1b[<88;1;1M");
    }

    #[test]
    fn x10_mouse_reports_release_as_button_three() {
        let mode = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(
            encode(mouse(MouseAction::Press(MouseButton::Left)), mode),
            b"\x1b[M *%"
        );
        assert_eq!(
            encode(mouse(MouseAction::Release(MouseButton::Left)), mode),
            b"\x1b[M#*%"
        );
    }

    #[test]
    fn x10_mouse_drops_positions_that_do_not_fit_in_a_byte() {
        let event = MouseEvent {
            action: MouseAction::Press(MouseButton::Left),
            position: Position {
                row: 0,
                column: 300,
            },
            ctrl: false,
            alt: false,
        };
        assert!(encode(Input::Mouse(event), TermMode::MOUSE_REPORT_CLICK).is_empty());
    }

    #[test]
    fn motion_follows_the_tracking_mode() {
        let drag = MouseAction::Motion(Some(MouseButton::Left));
        let hover = MouseAction::Motion(None);
        let click = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert!(encode(mouse(drag), click).is_empty());
        let button = TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE;
        assert_eq!(encode(mouse(drag), button), b"\x1b[<32;10;5M");
        assert!(encode(mouse(hover), button).is_empty());
        let any = TermMode::MOUSE_MOTION | TermMode::SGR_MOUSE;
        assert_eq!(encode(mouse(hover), any), b"\x1b[<35;10;5M");
    }

    #[test]
    fn plain_paste_uses_carriage_returns() {
        assert_eq!(
            encode(Input::Paste("one\r\ntwo\nthree"), TermMode::empty()),
            b"one\rtwo\rthree"
        );
    }

    #[test]
    fn bracketed_paste_preserves_lines_and_removes_control_bytes() {
        assert_eq!(
            encode(
                Input::Paste("one\n\x1b[201~\x03two"),
                TermMode::BRACKETED_PASTE
            ),
            b"\x1b[200~one\n[201~two\x1b[201~"
        );
    }
}
