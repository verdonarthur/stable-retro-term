use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::Action;
use crate::layout::{Axis, Direction};

#[derive(Clone, Copy)]
enum Modifiers {
    Ctrl,
    CtrlShift,
    Alt,
}

impl Modifiers {
    fn state(self) -> ModifiersState {
        match self {
            Self::Ctrl => ModifiersState::CONTROL,
            Self::CtrlShift => ModifiersState::CONTROL | ModifiersState::SHIFT,
            Self::Alt => ModifiersState::ALT,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl",
            Self::CtrlShift => "Ctrl+Shift",
            Self::Alt => "Alt",
        }
    }
}

use Modifiers::{Alt, Ctrl, CtrlShift};
use NamedKey::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Escape, PageDown, PageUp, Tab};

#[derive(Clone, Copy)]
enum ShortcutKey {
    Letter(&'static str),
    Tab,
    PageUp,
    PageDown,
    Escape,
}

impl ShortcutKey {
    fn matches(self, key: &Key<&str>) -> bool {
        match self {
            Self::Letter(expected) => {
                matches!(key, Key::Character(actual) if expected.eq_ignore_ascii_case(actual))
            }
            Self::Tab => *key == Key::Named(Tab),
            Self::PageUp => *key == Key::Named(PageUp),
            Self::PageDown => *key == Key::Named(PageDown),
            Self::Escape => *key == Key::Named(Escape),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Letter(letter) => letter,
            Self::Tab => "Tab",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
            Self::Escape => "Esc",
        }
    }
}

struct Chord(Modifiers, ShortcutKey);

impl Chord {
    fn matches(&self, key: &Key<&str>, modifiers: ModifiersState) -> bool {
        modifiers == self.0.state() && self.1.matches(key)
    }

    fn label(&self) -> String {
        format!("{}+{}", self.0.label(), self.1.label())
    }
}

use ShortcutKey::Letter;

const PANEL: Chord = Chord(CtrlShift, Letter("P"));
const SETTINGS: Chord = Chord(CtrlShift, Letter("S"));
const CLOSE_HELP: ShortcutKey = ShortcutKey::Escape;

pub(crate) fn menu_toggle(key: &Key<&str>, mut modifiers: ModifiersState) -> bool {
    // The open menu also accepts Super with the panel chord.
    modifiers.remove(ModifiersState::SUPER);
    modifiers &= ModifiersState::all();
    PANEL.matches(key, modifiers)
}

pub(crate) fn settings_toggle(key: &Key<&str>, mut modifiers: ModifiersState) -> bool {
    // Quick Settings and the regular menu also accept Alt and Super.
    modifiers.remove(ModifiersState::ALT | ModifiersState::SUPER);
    modifiers &= ModifiersState::all();
    SETTINGS.matches(key, modifiers)
}

pub(crate) fn closes_help(key: &Key<&str>) -> bool {
    CLOSE_HELP.matches(key)
}

enum Binding {
    Chord(Chord, Action),
    Arrows(Modifiers, fn(Direction) -> Action),
}

impl Binding {
    fn action(&self, key: &Key<&str>, modifiers: ModifiersState) -> Option<Action> {
        match self {
            Self::Chord(chord, action) => chord.matches(key, modifiers).then(|| action.clone()),
            Self::Arrows(required, action) if modifiers == required.state() => {
                let direction = match key {
                    Key::Named(ArrowLeft) => Direction::Left,
                    Key::Named(ArrowRight) => Direction::Right,
                    Key::Named(ArrowUp) => Direction::Up,
                    Key::Named(ArrowDown) => Direction::Down,
                    _ => return None,
                };
                Some(action(direction))
            }
            Self::Arrows(..) => None,
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Chord(chord, _) => chord.label(),
            Self::Arrows(modifiers, _) => format!("{}+Arrow", modifiers.label()),
        }
    }
}

#[derive(Clone, Copy)]
enum Menu {
    Context,
    Any,
    Hidden,
}

struct Shortcut(&'static str, Menu, &'static [Binding]);

use Binding::Chord as Bind;
use Menu::{Any, Context, Hidden};

static SHORTCUTS: &[Shortcut] = &[
    Shortcut(
        "Copy",
        Context,
        &[Bind(Chord(CtrlShift, Letter("C")), Action::Copy)],
    ),
    Shortcut(
        "Paste",
        Context,
        &[Bind(Chord(CtrlShift, Letter("V")), Action::Paste)],
    ),
    Shortcut(
        "New tab",
        Any,
        &[Bind(Chord(CtrlShift, Letter("T")), Action::NewTab)],
    ),
    Shortcut(
        "Split side by side",
        Any,
        &[Bind(
            Chord(CtrlShift, Letter("E")),
            Action::Split(Axis::Columns),
        )],
    ),
    Shortcut(
        "Split top and bottom",
        Any,
        &[Bind(
            Chord(CtrlShift, Letter("O")),
            Action::Split(Axis::Rows),
        )],
    ),
    Shortcut("Quick Settings", Any, &[Bind(SETTINGS, Action::Settings)]),
    Shortcut("Action panel", Hidden, &[Bind(PANEL, Action::Panel)]),
    Shortcut(
        "Reload config",
        Hidden,
        &[Bind(Chord(CtrlShift, Letter("R")), Action::ReloadConfig)],
    ),
    Shortcut(
        "Close pane",
        Hidden,
        &[Bind(Chord(CtrlShift, Letter("W")), Action::ClosePane)],
    ),
    Shortcut(
        "Next / previous tab",
        Hidden,
        &[
            Bind(Chord(Ctrl, ShortcutKey::Tab), Action::NextTab),
            Bind(Chord(CtrlShift, ShortcutKey::Tab), Action::PreviousTab),
        ],
    ),
    Shortcut(
        "Next / previous tab",
        Hidden,
        &[
            Bind(Chord(Ctrl, ShortcutKey::PageDown), Action::NextTab),
            Bind(Chord(Ctrl, ShortcutKey::PageUp), Action::PreviousTab),
        ],
    ),
    Shortcut(
        "Next / previous pane",
        Hidden,
        &[
            Bind(Chord(Alt, ShortcutKey::PageDown), Action::CyclePane(true)),
            Bind(Chord(Alt, ShortcutKey::PageUp), Action::CyclePane(false)),
        ],
    ),
    Shortcut(
        "Focus adjacent pane",
        Hidden,
        &[Binding::Arrows(Alt, Action::Focus)],
    ),
    Shortcut(
        "Resize pane",
        Hidden,
        &[Binding::Arrows(CtrlShift, Action::Resize)],
    ),
];

pub(crate) fn action(key: &Key<&str>, modifiers: ModifiersState) -> Option<Action> {
    let modifiers = modifiers & ModifiersState::all();
    if modifiers.is_empty() {
        return None;
    }
    SHORTCUTS
        .iter()
        .flat_map(|row| row.2)
        .find_map(|binding| binding.action(key, modifiers))
}

pub(crate) struct MenuRow {
    pub(crate) label: &'static str,
    binding: Option<(&'static Chord, &'static Action)>,
}

impl MenuRow {
    pub(crate) fn keys(&self) -> String {
        self.binding
            .map_or_else(String::new, |(chord, _)| chord.label())
    }

    pub(crate) fn action(&self) -> Action {
        self.binding
            .map_or(Action::Shortcuts, |(_, action)| action.clone())
    }
}

pub(crate) fn menu_rows(context: bool) -> impl Iterator<Item = MenuRow> {
    SHORTCUTS
        .iter()
        .filter_map(move |Shortcut(label, menu, bindings)| {
            let visible = matches!(menu, Any) || (context && matches!(menu, Context));
            if visible && let [Binding::Chord(chord, action)] = bindings {
                Some(MenuRow {
                    label,
                    binding: Some((chord, action)),
                })
            } else {
                None
            }
        })
        .chain(std::iter::once(MenuRow {
            label: "Keyboard shortcuts",
            binding: None,
        }))
}

pub(crate) fn help_rows() -> impl Iterator<Item = (&'static str, String)> {
    SHORTCUTS
        .iter()
        .map(|Shortcut(label, _, bindings)| {
            (
                *label,
                bindings
                    .iter()
                    .map(Binding::label)
                    .collect::<Vec<_>>()
                    .join(" / "),
            )
        })
        .chain(std::iter::once((
            "Close shortcut list",
            CLOSE_HELP.label().into(),
        )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_keeps_aliases_and_groups_with_labels_from_their_bindings() {
        let rows: Vec<_> = help_rows().map(|(_, keys)| keys).collect();
        assert_eq!(
            rows,
            [
                "Ctrl+Shift+C",
                "Ctrl+Shift+V",
                "Ctrl+Shift+T",
                "Ctrl+Shift+E",
                "Ctrl+Shift+O",
                "Ctrl+Shift+S",
                "Ctrl+Shift+P",
                "Ctrl+Shift+R",
                "Ctrl+Shift+W",
                "Ctrl+Tab / Ctrl+Shift+Tab",
                "Ctrl+PageDown / Ctrl+PageUp",
                "Alt+PageDown / Alt+PageUp",
                "Alt+Arrow",
                "Ctrl+Shift+Arrow",
                "Esc",
            ]
        );
    }
}
