use retro_renderer::scene::{Rect, Scene};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::input::{Action, shortcuts};
use crate::ui;

#[derive(Default)]
pub(super) enum Menu {
    #[default]
    Closed,
    Actions {
        selected: usize,
        anchor: Option<[f64; 2]>,
    },
    Shortcuts {
        scroll: usize,
    },
}

impl Menu {
    pub(super) fn is_open(&self) -> bool {
        !matches!(self, Self::Closed)
    }

    pub(super) fn close(&mut self) {
        *self = Self::Closed;
    }

    pub(super) fn open(&mut self, window: Rect, cell: [u32; 2], anchor: Option<[f64; 2]>) {
        if panel(window, cell, &action_lines(0, anchor.is_some()), anchor).is_some() {
            *self = Self::Actions {
                selected: 0,
                anchor,
            };
        } else if let Self::Shortcuts { scroll } = *self {
            // A context menu that cannot fit leaves the previous menu selection.
            *self = Self::Actions {
                selected: scroll,
                anchor: None,
            };
        }
    }

    pub(super) fn show_shortcuts(&mut self) {
        *self = Self::Shortcuts { scroll: 0 };
    }

    /// Handles a key in an open menu. The second result requests a redraw.
    pub(super) fn key(
        &mut self,
        key: Key<&str>,
        modifiers: ModifiersState,
        window: Rect,
        cell: [u32; 2],
    ) -> (Option<Action>, bool) {
        if shortcuts::menu_toggle(&key, modifiers) {
            return (Some(Action::Panel), false);
        }
        match self {
            Self::Closed => (None, false),
            Self::Shortcuts { scroll } => {
                if shortcuts::closes_help(&key) {
                    return (Some(Action::Panel), false);
                }
                let limit = ui::full_panel_scroll_limit(window, &shortcut_lines(), cell);
                let offset = (*scroll).min(limit);
                *scroll = match key {
                    Key::Named(NamedKey::ArrowUp) => offset.saturating_sub(1),
                    Key::Named(NamedKey::ArrowDown) => (offset + 1).min(limit),
                    _ => return (None, false),
                };
                (None, true)
            }
            Self::Actions { selected, anchor } => {
                let rows = || shortcuts::menu_rows(anchor.is_some());
                if shortcuts::settings_toggle(&key, modifiers) {
                    self.close();
                    return (Some(Action::Settings), true);
                }
                let action = match key {
                    Key::Named(NamedKey::ArrowUp) => {
                        let count = rows().count();
                        *selected = (*selected + count - 1) % count;
                        None
                    }
                    Key::Named(NamedKey::ArrowDown) => {
                        *selected = (*selected + 1) % rows().count();
                        None
                    }
                    Key::Named(NamedKey::Enter) => {
                        let action = rows().nth(*selected).map(|row| row.action());
                        self.close();
                        action
                    }
                    Key::Named(NamedKey::Escape) => {
                        self.close();
                        None
                    }
                    _ => None,
                };
                (action, true)
            }
        }
    }

    pub(super) fn click(
        &mut self,
        window: Rect,
        cell: [u32; 2],
        pointer: Option<[f64; 2]>,
    ) -> Option<Action> {
        let Self::Actions { selected, anchor } = std::mem::take(self) else {
            return None;
        };
        let context = anchor.is_some();
        let panel = panel(window, cell, &action_lines(selected, context), anchor)?;
        let [x, y] = pointer?;
        let height = cell[1];
        if x >= f64::from(panel.x)
            && x < f64::from(panel.x + panel.width)
            && y >= f64::from(panel.y + height)
        {
            let row = ((y - f64::from(panel.y)) / f64::from(height)) as usize - 1;
            shortcuts::menu_rows(context)
                .nth(row)
                .map(|row| row.action())
        } else {
            None
        }
    }

    pub(super) fn draw(&self, scene: &mut Scene, window: Rect, cell: [u32; 2]) {
        match *self {
            Self::Closed => {}
            Self::Shortcuts { scroll } => {
                ui::full_panel(scene, window, &shortcut_lines(), cell, scroll);
            }
            Self::Actions { selected, anchor } => {
                let lines = action_lines(selected, anchor.is_some());
                if let Some(panel) = panel(window, cell, &lines, anchor) {
                    ui::settings_panel(scene, panel, &lines, cell);
                }
            }
        }
    }
}

fn action_lines(selected: usize, context: bool) -> Vec<(String, bool)> {
    shortcuts::menu_rows(context)
        .enumerate()
        .map(|(index, row)| {
            let (label, keys) = (row.label, row.keys());
            (format!(" {label:<21} {keys}"), index == selected)
        })
        .collect()
}

fn shortcut_lines() -> Vec<(String, bool)> {
    shortcuts::help_rows()
        .map(|(label, keys)| (format!(" {label:<21} {keys}"), false))
        .collect()
}

fn panel(
    window: Rect,
    cell: [u32; 2],
    lines: &[(String, bool)],
    anchor: Option<[f64; 2]>,
) -> Option<Rect> {
    let mut panel = ui::settings_box(window, lines, cell)?;
    if let Some([x, y]) = anchor {
        panel.x = (x as u32).min(window.width.saturating_sub(panel.width));
        panel.y = (y as u32).min(window.height.saturating_sub(panel.height));
    }
    Some(panel)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Rect = Rect {
        x: 0,
        y: 0,
        width: 640,
        height: 400,
    };
    const CELL: [u32; 2] = [8, 20];

    #[test]
    fn action_and_context_menus_keep_their_keyboard_and_click_order() {
        let mut menu = Menu::default();
        let press = |menu: &mut Menu, named| {
            menu.key(Key::Named(named), ModifiersState::empty(), WINDOW, CELL)
        };
        menu.open(WINDOW, CELL, None);
        assert_eq!(
            press(&mut menu, NamedKey::Enter),
            (Some(Action::NewTab), true)
        );
        assert!(!menu.is_open());

        menu.open(WINDOW, CELL, None);
        assert_eq!(press(&mut menu, NamedKey::ArrowUp), (None, true));
        assert_eq!(
            press(&mut menu, NamedKey::Enter),
            (Some(Action::Shortcuts), true)
        );

        menu.open(WINDOW, CELL, Some([10.0, 10.0]));
        assert_eq!(press(&mut menu, NamedKey::ArrowDown), (None, true));
        assert_eq!(
            press(&mut menu, NamedKey::Enter),
            (Some(Action::Paste), true)
        );

        menu.open(WINDOW, CELL, Some([10.0, 10.0]));
        assert_eq!(
            menu.click(WINDOW, CELL, Some([11.0, 30.0])),
            Some(Action::Copy)
        );
        assert!(!menu.is_open());
    }

    #[test]
    fn shortcut_help_scrolls_and_dismisses_without_running_terminal_shortcuts() {
        let mut menu = Menu::default();
        menu.show_shortcuts();
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        assert_eq!(
            menu.key(Key::Character("t"), ctrl_shift, WINDOW, CELL),
            (None, false)
        );
        assert_eq!(
            menu.key(
                Key::Named(NamedKey::ArrowDown),
                ModifiersState::empty(),
                WINDOW,
                CELL
            ),
            (None, true)
        );
        let short_window = Rect {
            height: 100,
            ..WINDOW
        };
        menu.key(
            Key::Named(NamedKey::ArrowDown),
            ModifiersState::empty(),
            short_window,
            CELL,
        );
        assert!(matches!(menu, Menu::Shortcuts { scroll: 1 }));
        assert_eq!(
            menu.key(
                Key::Named(NamedKey::Escape),
                ModifiersState::ALT,
                WINDOW,
                CELL
            ),
            (Some(Action::Panel), false)
        );
        assert_eq!(menu.click(WINDOW, CELL, Some([11.0, 30.0])), None);
        assert!(!menu.is_open());
    }

    #[test]
    fn modal_shortcuts_take_priority_and_keep_their_modifier_exceptions() {
        let mut menu = Menu::default();
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let super_chord = ctrl_shift | ModifiersState::SUPER;
        menu.open(WINDOW, CELL, None);
        assert_eq!(
            menu.key(Key::Character("p"), super_chord, WINDOW, CELL),
            (Some(Action::Panel), false)
        );
        assert_eq!(
            menu.key(
                Key::Character("p"),
                super_chord | ModifiersState::ALT,
                WINDOW,
                CELL
            ),
            (None, true)
        );
        assert_eq!(
            menu.key(Key::Character("t"), ctrl_shift, WINDOW, CELL),
            (None, true)
        );
        assert_eq!(
            menu.key(
                Key::Character("S"),
                super_chord | ModifiersState::ALT,
                WINDOW,
                CELL
            ),
            (Some(Action::Settings), true)
        );
        assert!(!menu.is_open());
    }
}
