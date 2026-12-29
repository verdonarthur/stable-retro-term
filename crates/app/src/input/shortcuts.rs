use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::{Action, Zoom};
use crate::layout::{Axis, Direction};

#[derive(Clone, Copy)]
enum Modifiers {
    Ctrl,
    /// Ctrl for a symbol that needs Shift on some keyboard layouts.
    CtrlSymbol,
    CtrlShift,
    Alt,
}

impl Modifiers {
    fn matches(self, modifiers: ModifiersState) -> bool {
        match self {
            Self::Ctrl => modifiers == ModifiersState::CONTROL,
            Self::CtrlSymbol => modifiers - ModifiersState::SHIFT == ModifiersState::CONTROL,
            Self::CtrlShift => modifiers == ModifiersState::CONTROL | ModifiersState::SHIFT,
            Self::Alt => modifiers == ModifiersState::ALT,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ctrl | Self::CtrlSymbol => "Ctrl",
            Self::CtrlShift => "Ctrl+Shift",
            Self::Alt => "Alt",
        }
    }
}

use Modifiers::{Alt, Ctrl, CtrlShift, CtrlSymbol};
use NamedKey::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Escape, PageDown, PageUp, Tab};

#[derive(Clone, Copy)]
enum ShortcutKey {
    Letter(&'static str),
    /// A character and its name.
    Symbol(&'static str, &'static str),
    Tab,
    PageUp,
    PageDown,
    Escape,
}

impl ShortcutKey {
    fn matches(self, key: &Key<&str>) -> bool {
        match self {
            Self::Letter(expected) | Self::Symbol(expected, _) => {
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
            Self::Letter(name) | Self::Symbol(_, name) => name,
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
        self.0.matches(modifiers) && self.1.matches(key)
    }

    fn label(&self) -> String {
        format!("{}+{}", self.0.label(), self.1.label())
    }
}

use ShortcutKey::{Letter, Symbol};

const PANEL: Chord = Chord(CtrlShift, Letter("P"));
const SETTINGS: Chord = Chord(CtrlShift, Letter("S"));
const CLOSE_HELP: ShortcutKey = ShortcutKey::Escape;
const CLOSE_PANE: &str = "Close pane…";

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
            Self::Arrows(required, action) if required.matches(modifiers) => {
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

    fn actions(&self) -> Vec<(String, Action)> {
        match self {
            Self::Chord(chord, action) => vec![(chord.label(), action.clone())],
            Self::Arrows(modifiers, action) => [
                ("Left", Direction::Left),
                ("Right", Direction::Right),
                ("Up", Direction::Up),
                ("Down", Direction::Down),
            ]
            .map(|(arrow, direction)| (format!("{}+{arrow}", modifiers.label()), action(direction)))
            .into(),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Chord(chord, _) => chord.label(),
            Self::Arrows(modifiers, _) => format!("{}+Arrow", modifiers.label()),
        }
    }
}

/// The action panel lists every shortcut except its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Context,
    Panel,
    Hidden,
}

struct Shortcut(&'static str, Menu, &'static [Binding]);

use Binding::Chord as Bind;
use Menu::{Context, Hidden, Panel};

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
        Context,
        &[Bind(Chord(CtrlShift, Letter("T")), Action::NewTab)],
    ),
    Shortcut(
        "Split side by side",
        Context,
        &[Bind(
            Chord(CtrlShift, Letter("E")),
            Action::Split(Axis::Columns),
        )],
    ),
    Shortcut(
        "Split top and bottom",
        Context,
        &[Bind(
            Chord(CtrlShift, Letter("O")),
            Action::Split(Axis::Rows),
        )],
    ),
    Shortcut(
        CLOSE_PANE,
        Context,
        &[Bind(Chord(CtrlShift, Letter("W")), Action::ClosePane)],
    ),
    Shortcut(
        "Quick Settings",
        Context,
        &[Bind(SETTINGS, Action::Settings)],
    ),
    Shortcut(
        "Zoom in",
        Panel,
        &[
            Bind(
                Chord(CtrlSymbol, Symbol("+", "Plus")),
                Action::Zoom(Zoom::In),
            ),
            Bind(Chord(CtrlSymbol, Symbol("=", "=")), Action::Zoom(Zoom::In)),
        ],
    ),
    Shortcut(
        "Zoom out",
        Panel,
        &[Bind(
            Chord(CtrlSymbol, Symbol("-", "Minus")),
            Action::Zoom(Zoom::Out),
        )],
    ),
    Shortcut(
        "Reset zoom",
        Panel,
        &[Bind(
            Chord(CtrlSymbol, Symbol("0", "0")),
            Action::Zoom(Zoom::Reset),
        )],
    ),
    Shortcut("Action panel", Hidden, &[Bind(PANEL, Action::Panel)]),
    Shortcut(
        "Reload config",
        Panel,
        &[Bind(Chord(CtrlShift, Letter("R")), Action::ReloadConfig)],
    ),
    Shortcut(
        "Next / previous tab",
        Panel,
        &[
            Bind(Chord(Ctrl, ShortcutKey::Tab), Action::NextTab),
            Bind(Chord(CtrlShift, ShortcutKey::Tab), Action::PreviousTab),
        ],
    ),
    Shortcut(
        "Next / previous tab",
        Panel,
        &[
            Bind(Chord(Ctrl, ShortcutKey::PageDown), Action::NextTab),
            Bind(Chord(Ctrl, ShortcutKey::PageUp), Action::PreviousTab),
        ],
    ),
    Shortcut(
        "Next / previous pane",
        Panel,
        &[
            Bind(Chord(Alt, ShortcutKey::PageDown), Action::CyclePane(true)),
            Bind(Chord(Alt, ShortcutKey::PageUp), Action::CyclePane(false)),
        ],
    ),
    Shortcut(
        "Focus adjacent pane",
        Panel,
        &[Binding::Arrows(Alt, Action::Focus)],
    ),
    Shortcut(
        "Resize pane",
        Panel,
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
    pub(crate) keys: String,
    /// `None` opens the shortcut list.
    pub(crate) action: Option<Action>,
}

/// One row for each action. An action with several keys shows the first one.
pub(crate) fn menu_rows(context: bool) -> Vec<MenuRow> {
    let mut rows: Vec<MenuRow> = Vec::new();
    for Shortcut(label, menu, bindings) in SHORTCUTS {
        if *menu == Hidden || (context && *menu != Context) {
            continue;
        }
        for (keys, action) in bindings.iter().flat_map(Binding::actions) {
            if rows.iter().all(|row| row.action.as_ref() != Some(&action)) {
                rows.push(MenuRow {
                    label: action_label(&action).unwrap_or(label),
                    keys,
                    action: Some(action),
                });
            }
        }
    }
    rows.push(MenuRow {
        label: "Keyboard shortcuts",
        keys: String::new(),
        action: None,
    });
    rows
}

/// The label of an action that shares its row in the shortcut list with other actions.
fn action_label(action: &Action) -> Option<&'static str> {
    use Direction::{Down, Left, Right, Up};
    Some(match action {
        Action::NextTab => "Next tab",
        Action::PreviousTab => "Previous tab",
        Action::CyclePane(true) => "Next pane",
        Action::CyclePane(false) => "Previous pane",
        Action::Focus(Left) => "Focus pane left",
        Action::Focus(Right) => "Focus pane right",
        Action::Focus(Up) => "Focus pane above",
        Action::Focus(Down) => "Focus pane below",
        Action::Resize(Left) => "Move divider left",
        Action::Resize(Right) => "Move divider right",
        Action::Resize(Up) => "Move divider up",
        Action::Resize(Down) => "Move divider down",
        _ => return None,
    })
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
            "Leave shortcut list",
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
                "Ctrl+Shift+W",
                "Ctrl+Shift+S",
                "Ctrl+Plus / Ctrl+=",
                "Ctrl+Minus",
                "Ctrl+0",
                "Ctrl+Shift+P",
                "Ctrl+Shift+R",
                "Ctrl+Tab / Ctrl+Shift+Tab",
                "Ctrl+PageDown / Ctrl+PageUp",
                "Alt+PageDown / Alt+PageUp",
                "Alt+Arrow",
                "Ctrl+Shift+Arrow",
                "Esc",
            ]
        );
    }

    #[test]
    fn menus_list_each_action_once() {
        let labels =
            |context| -> Vec<_> { menu_rows(context).iter().map(|row| row.label).collect() };
        assert_eq!(
            labels(true),
            [
                "Copy",
                "Paste",
                "New tab",
                "Split side by side",
                "Split top and bottom",
                CLOSE_PANE,
                "Quick Settings",
                "Keyboard shortcuts",
            ]
        );
        let panel = labels(false);
        let mut unique = panel.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), panel.len());
        for label in [
            "Zoom in",
            "Previous pane",
            "Focus pane left",
            "Move divider up",
        ] {
            assert!(panel.contains(&label), "{label}");
        }
        assert!(!panel.contains(&"Action panel"));
        let rows = menu_rows(false);
        let zoom = rows.iter().find(|row| row.label == "Zoom in").unwrap();
        assert_eq!(zoom.keys, "Ctrl+Plus");
    }
}
