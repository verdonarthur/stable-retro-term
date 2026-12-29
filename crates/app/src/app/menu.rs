use std::ops::Range;

use retro_renderer::scene::{Rect, Scene};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::{AppResult, State};
use crate::input::{Action, shortcuts};
use crate::layout::PaneId;
use crate::panel::{Line, columns_of};
use crate::ui;

/// The rows that stay visible before a list gives up its title, hint, and padding.
const MIN_ROWS: usize = 3;
/// Rows that one wheel step scrolls, when that many are visible.
const WHEEL_ROWS: usize = 3;

#[derive(Default)]
pub(super) enum Menu {
    #[default]
    Closed,
    List(List),
    /// The shortcut list. It returns to the menu that opened it.
    Shortcuts {
        scroll: usize,
        source: List,
    },
}

#[derive(Clone, Copy)]
pub(super) struct List {
    kind: Kind,
    selected: usize,
    /// The first visible row, when the rows do not fit.
    first: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Panel,
    Context([f64; 2]),
    ClosePane(PaneId),
}

struct Row {
    label: &'static str,
    keys: String,
    choice: Choice,
}

#[derive(Clone)]
enum Choice {
    Run(Action),
    Shortcuts,
    Dismiss,
}

/// Where one list is on the screen. Drawing and the mouse use the same values.
struct Placement {
    area: Rect,
    padding: [u32; 2],
    lines: Vec<Line>,
    /// The index in `lines` of the first visible row.
    top: usize,
    visible: Range<usize>,
}

impl Menu {
    pub(super) fn is_open(&self) -> bool {
        !matches!(self, Self::Closed)
    }

    pub(super) fn open(&mut self, anchor: Option<[f64; 2]>) {
        *self = Self::List(List::new(anchor.map_or(Kind::Panel, Kind::Context)));
    }

    pub(super) fn confirm_close(&mut self, pane: PaneId) {
        *self = Self::List(List::new(Kind::ClosePane(pane)));
    }

    /// Drops a question about a pane that is gone. Returns true when that closed the menu.
    pub(super) fn pane_closed(&mut self, pane: PaneId) -> bool {
        let asked = matches!(self, Self::List(list) if list.kind == Kind::ClosePane(pane));
        if asked {
            *self = Self::Closed;
        }
        asked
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
            *self = Self::Closed;
            return (None, true);
        }
        if let Some(action @ Action::Zoom(_)) = shortcuts::action(&key, modifiers) {
            return (Some(action), false);
        }
        match self {
            Self::Closed => (None, false),
            Self::Shortcuts { scroll, source } => {
                if shortcuts::closes_help(&key) {
                    *self = Self::List(*source);
                    return (None, true);
                }
                let (limit, page) = help_scroll(window, cell);
                let offset = (*scroll).min(limit);
                *scroll = match key {
                    Key::Named(NamedKey::ArrowUp) => offset.saturating_sub(1),
                    Key::Named(NamedKey::ArrowDown) => (offset + 1).min(limit),
                    Key::Named(NamedKey::PageUp) => offset.saturating_sub(page),
                    Key::Named(NamedKey::PageDown) => (offset + page).min(limit),
                    Key::Named(NamedKey::Home) => 0,
                    Key::Named(NamedKey::End) => limit,
                    _ => return (None, false),
                };
                (None, true)
            }
            Self::List(list) => {
                if shortcuts::settings_toggle(&key, modifiers) {
                    *self = Self::Closed;
                    return (Some(Action::Settings), true);
                }
                let last = list.rows().len() - 1;
                let visible = list
                    .place(window, cell)
                    .map_or(0..1, |placement| placement.visible);
                let page = visible.len();
                let selected = list.selected;
                let next = match key {
                    Key::Named(NamedKey::ArrowUp) => selected.checked_sub(1).unwrap_or(last),
                    Key::Named(NamedKey::ArrowDown) if selected == last => 0,
                    Key::Named(NamedKey::ArrowDown) => selected + 1,
                    Key::Named(NamedKey::PageUp) => selected.saturating_sub(page),
                    Key::Named(NamedKey::PageDown) => (selected + page).min(last),
                    Key::Named(NamedKey::Home) => 0,
                    Key::Named(NamedKey::End) => last,
                    Key::Named(NamedKey::Enter) => return (self.choose(selected), true),
                    Key::Named(NamedKey::Escape) => {
                        *self = Self::Closed;
                        return (None, true);
                    }
                    _ => return (None, false),
                };
                list.first = visible.start;
                list.selected = next;
                (None, true)
            }
        }
    }

    /// Highlights the row under the pointer. Returns true when the highlight moved.
    pub(super) fn hover(&mut self, window: Rect, cell: [u32; 2], pointer: [f64; 2]) -> bool {
        let Self::List(list) = self else { return false };
        let Some(placement) = list.place(window, cell) else {
            return false;
        };
        match placement.row_at(cell, pointer) {
            Some(row) if row != list.selected => {
                list.first = placement.visible.start;
                list.selected = row;
                true
            }
            _ => false,
        }
    }

    /// Scrolls the visible rows. Positive steps go up.
    pub(super) fn wheel(
        &mut self,
        window: Rect,
        cell: [u32; 2],
        pointer: Option<[f64; 2]>,
        steps: i32,
    ) {
        let scrolled = |from: usize, limit: usize, page: usize| {
            let rows = steps.unsigned_abs() as usize * WHEEL_ROWS.min(page);
            if steps > 0 {
                from.saturating_sub(rows)
            } else {
                (from + rows).min(limit)
            }
        };
        match self {
            Self::Closed => {}
            Self::Shortcuts { scroll, .. } => {
                let (limit, page) = help_scroll(window, cell);
                *scroll = scrolled((*scroll).min(limit), limit, page);
            }
            Self::List(list) => {
                let Some(Placement { visible, .. }) = list.place(window, cell) else {
                    return;
                };
                let limit = list.rows().len() - visible.len();
                list.first = scrolled(visible.start, limit, visible.len());
                list.selected = list
                    .selected
                    .clamp(list.first, list.first + visible.len() - 1);
                if let Some(pointer) = pointer {
                    self.hover(window, cell, pointer);
                }
            }
        }
    }

    /// Runs the row under the pointer. A click outside a list closes it.
    pub(super) fn click(
        &mut self,
        window: Rect,
        cell: [u32; 2],
        pointer: Option<[f64; 2]>,
    ) -> Option<Action> {
        let pointer = pointer?;
        match self {
            Self::Closed => None,
            Self::Shortcuts { source, .. } => {
                if ui::contains(split_help(window, cell).0, pointer) {
                    *self = Self::List(*source);
                }
                None
            }
            Self::List(list) => {
                let placement = list.place(window, cell);
                let row = placement
                    .as_ref()
                    .and_then(|placement| placement.row_at(cell, pointer));
                if let Some(row) = row {
                    return self.choose(row);
                }
                if !placement.is_some_and(|placement| ui::contains(placement.area, pointer)) {
                    *self = Self::Closed;
                }
                None
            }
        }
    }

    fn choose(&mut self, row: usize) -> Option<Action> {
        let Self::List(mut list) = std::mem::take(self) else {
            return None;
        };
        match list.rows().swap_remove(row).choice {
            Choice::Run(action) => Some(action),
            Choice::Dismiss => None,
            Choice::Shortcuts => {
                list.selected = row;
                *self = Self::Shortcuts {
                    scroll: 0,
                    source: list,
                };
                None
            }
        }
    }

    pub(super) fn draw(&self, scene: &mut Scene, window: Rect, cell: [u32; 2]) {
        match self {
            Self::Closed => {}
            Self::Shortcuts { scroll, .. } => {
                let (back, body) = split_help(window, cell);
                ui::full_panel(scene, body, &shortcut_lines(), cell, *scroll);
                let line = Line::new(" ← Back to the menu (Esc)").selected(true);
                if back.height > 0 {
                    ui::draw_panel(scene, back, &[line], cell, [0, 0]);
                }
            }
            Self::List(list) => {
                if let Some(placement) = list.place(window, cell) {
                    ui::draw_panel(
                        scene,
                        placement.area,
                        &placement.lines,
                        cell,
                        placement.padding,
                    );
                }
            }
        }
    }
}

impl List {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            selected: 0,
            first: 0,
        }
    }

    fn title(&self) -> Option<&'static str> {
        matches!(self.kind, Kind::ClosePane(_)).then_some(" Close this pane and stop its programs?")
    }

    fn rows(&self) -> Vec<Row> {
        if let Kind::ClosePane(pane) = self.kind {
            let row = |label, choice| Row {
                label,
                keys: String::new(),
                choice,
            };
            return vec![
                row("Keep open", Choice::Dismiss),
                row("Close pane", Choice::Run(Action::CloseConfirmed(pane))),
            ];
        }
        shortcuts::menu_rows(matches!(self.kind, Kind::Context(_)))
            .into_iter()
            .map(|row| Row {
                label: row.label,
                keys: row.keys,
                choice: row.action.map_or(Choice::Shortcuts, Choice::Run),
            })
            .collect()
    }

    /// Fits the list in the window. The title, the hint, the padding, and the shortcut keys go
    /// first. Then the rows scroll. `None` when the window is smaller than one cell.
    fn place(&self, window: Rect, cell: [u32; 2]) -> Option<Placement> {
        let [cell_width, line_height] = cell;
        let columns = (window.width / cell_width) as usize;
        let window_rows = (window.height / line_height) as usize;
        if columns == 0 || window_rows == 0 {
            return None;
        }
        let rows = self.rows();

        let mut spare = window_rows.saturating_sub(rows.len().min(MIN_ROWS));
        let mut take = |count: usize| {
            let fits = spare >= count;
            if fits {
                spare -= count;
            }
            fits
        };
        let title = self.title().filter(|_| take(1));
        let has_hint = take(1);
        let row_padding = usize::from(take(2));
        let used = usize::from(title.is_some()) + usize::from(has_hint) + 2 * row_padding;
        let count = rows.len().min(window_rows - used);
        let first = self
            .first
            .min(self.selected)
            .max((self.selected + 1).saturating_sub(count))
            .min(rows.len() - count);
        let visible = first..first + count;

        let widest = |text: fn(&Row) -> &str| {
            rows.iter()
                .map(|row| columns_of(text(row)))
                .max()
                .unwrap_or(0)
        };
        let label_width = widest(|row| row.label);
        let keys_width = widest(|row| &row.keys);
        let column_padding = usize::from(columns >= label_width + 2);
        let inner = columns - 2 * column_padding;
        let show_keys = keys_width > 0 && inner >= label_width + keys_width + 3;
        let indent = if inner > label_width { " " } else { "" };

        let mut lines: Vec<_> = title.map(Line::new).into_iter().collect();
        let top = lines.len();
        lines.extend(visible.clone().map(|index| {
            let Row { label, keys, .. } = &rows[index];
            let text = if show_keys {
                format!("{indent}{label:<label_width$} {keys:<keys_width$} ")
            } else {
                format!("{indent}{label}")
            };
            Line::new(text).selected(index == self.selected)
        }));
        if has_hint {
            lines.push(Line::new(if count < rows.len() {
                format!(
                    " {}–{} of {}  Esc close",
                    first + 1,
                    visible.end,
                    rows.len()
                )
            } else {
                " Up/Down select  Enter run  Esc close".into()
            }));
        }

        let width = lines
            .iter()
            .map(|line| columns_of(&line.text))
            .max()
            .unwrap_or(0)
            .min(inner)
            + 2 * column_padding;
        let height = count + used;
        let mut area = Rect {
            x: window.x + ((columns - width) / 2) as u32 * cell_width,
            y: window.y + ((window_rows - height) / 2) as u32 * line_height,
            width: width as u32 * cell_width,
            height: height as u32 * line_height,
        };
        if let Kind::Context([x, y]) = self.kind {
            area.x = (x as u32).min(window.width - area.width);
            area.y = (y as u32).min(window.height - area.height);
        }
        Some(Placement {
            area,
            padding: [column_padding as u32, row_padding as u32],
            lines,
            top,
            visible,
        })
    }
}

impl Placement {
    /// The row under `point`. The title, the hint, and the padding are not rows.
    fn row_at(&self, cell: [u32; 2], point: [f64; 2]) -> Option<usize> {
        let (_, line) = ui::cell_at(self.area, cell, point)?;
        let offset = line.checked_sub(self.padding[1] as usize + self.top)?;
        (offset < self.visible.len()).then(|| self.visible.start + offset)
    }
}

/// The back control above the shortcut list, and the rest of the window. A window with one row
/// has no back control.
fn split_help(window: Rect, cell: [u32; 2]) -> (Rect, Rect) {
    let height = if window.height < 2 * cell[1] {
        0
    } else {
        cell[1]
    };
    (
        Rect { height, ..window },
        Rect {
            y: window.y + height,
            height: window.height - height,
            ..window
        },
    )
}

/// The last scroll position and the rows on one page of the shortcut list.
fn help_scroll(window: Rect, cell: [u32; 2]) -> (usize, usize) {
    let (_, body) = split_help(window, cell);
    let (_, rows) = ui::full_panel_size(body, cell);
    (
        ui::full_panel_scroll_limit(body, &shortcut_lines(), cell),
        rows.max(1),
    )
}

fn shortcut_lines() -> Vec<Line> {
    shortcuts::help_rows()
        .map(|(label, keys)| Line::new(format!(" {label:<21} {keys}")))
        .collect()
}

impl State {
    pub(super) fn open_menu(&mut self, anchor: Option<[f64; 2]>) -> AppResult<()> {
        self.menu.open(anchor);
        self.menu_opened()
    }

    pub(super) fn menu_opened(&mut self) -> AppResult<()> {
        self.release_mouse()?;
        self.selection_start = None;
        self.wheel_fraction = 0.0;
        self.scheduler.invalidate();
        // An unfinished composition would keep the menu keys.
        self.ime.clear_preedit();
        self.window.set_ime_allowed(false);
        // A menu also draws in a window that is too small for a terminal.
        self.resize_current()
    }

    pub(super) fn menu_closed(&mut self) -> AppResult<()> {
        self.ime.reset_cursor();
        self.window.set_ime_allowed(true);
        self.scheduler.invalidate();
        self.resize_current()
    }

    /// Runs what a menu row or key asked for.
    pub(super) fn menu_action(&mut self, action: Option<Action>) -> AppResult<bool> {
        self.scheduler.invalidate();
        if !self.menu.is_open() {
            self.menu_closed()?;
        }
        action.map_or(Ok(false), |action| self.action(action))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Zoom;

    const WINDOW: Rect = Rect {
        x: 0,
        y: 0,
        width: 640,
        height: 800,
    };
    const CELL: [u32; 2] = [8, 20];
    const SHORT: Rect = Rect {
        height: 160,
        ..WINDOW
    };

    fn press(menu: &mut Menu, key: NamedKey, window: Rect) -> Option<Action> {
        menu.key(Key::Named(key), ModifiersState::empty(), window, CELL)
            .0
    }

    fn list(menu: &Menu) -> &List {
        match menu {
            Menu::List(list) => list,
            _ => panic!("expected an open list"),
        }
    }

    fn selected(menu: &Menu) -> &'static str {
        let list = list(menu);
        list.rows()[list.selected].label
    }

    /// A point on the visible row `offset`.
    fn row_point(menu: &Menu, window: Rect, offset: usize) -> [f64; 2] {
        let placement = list(menu).place(window, CELL).unwrap();
        let line = placement.padding[1] as usize + placement.top + offset;
        [
            f64::from(placement.area.x) + 12.0,
            f64::from(placement.area.y) + line as f64 * 20.0 + 5.0,
        ]
    }

    #[test]
    fn menus_run_rows_by_keyboard_and_mouse() {
        let mut menu = Menu::default();
        menu.open(None);
        assert_eq!(
            press(&mut menu, NamedKey::Enter, WINDOW),
            Some(Action::Copy)
        );
        assert!(!menu.is_open());

        menu.open(Some([10.0, 10.0]));
        press(&mut menu, NamedKey::ArrowDown, WINDOW);
        assert_eq!(
            press(&mut menu, NamedKey::Enter, WINDOW),
            Some(Action::Paste)
        );

        menu.open(Some([10.0, 10.0]));
        let point = row_point(&menu, WINDOW, 2);
        assert!(menu.hover(WINDOW, CELL, point));
        assert!(!menu.hover(WINDOW, CELL, point));
        assert_eq!(selected(&menu), "New tab");
        assert_eq!(menu.click(WINDOW, CELL, Some(point)), Some(Action::NewTab));
        assert!(!menu.is_open());
    }

    #[test]
    fn padding_and_hints_do_nothing_and_a_click_outside_closes() {
        let mut menu = Menu::default();
        menu.open(Some([0.0, 0.0]));
        let area = list(&menu).place(WINDOW, CELL).unwrap().area;
        let bottom = f64::from(area.height);
        for y in [5.0, bottom - 25.0, bottom - 5.0] {
            assert_eq!(menu.click(WINDOW, CELL, Some([20.0, y])), None);
            assert!(menu.is_open(), "{y}");
        }
        assert_eq!(menu.click(WINDOW, CELL, Some([20.0, bottom + 5.0])), None);
        assert!(!menu.is_open());
    }

    #[test]
    fn a_short_window_scrolls_and_keeps_the_selection_visible() {
        let mut menu = Menu::default();
        menu.open(None);
        let last = list(&menu).rows().len() - 1;
        let visible = |menu: &Menu| list(menu).place(SHORT, CELL).unwrap().visible;
        assert_eq!(visible(&menu), 0..5);

        press(&mut menu, NamedKey::PageDown, SHORT);
        assert_eq!((list(&menu).selected, visible(&menu)), (5, 1..6));
        press(&mut menu, NamedKey::ArrowUp, SHORT);
        assert_eq!((list(&menu).selected, visible(&menu)), (4, 1..6));
        press(&mut menu, NamedKey::End, SHORT);
        assert_eq!((list(&menu).selected, visible(&menu).end), (last, last + 1));
        press(&mut menu, NamedKey::ArrowDown, SHORT);
        assert_eq!((list(&menu).selected, visible(&menu)), (0, 0..5));

        menu.wheel(SHORT, CELL, None, -1);
        assert_eq!((list(&menu).selected, visible(&menu)), (3, 3..8));
        let point = row_point(&menu, SHORT, 1);
        menu.hover(SHORT, CELL, point);
        assert_eq!(visible(&menu), 3..8);
        assert_eq!(
            menu.click(SHORT, CELL, Some(point)),
            Some(Action::Split(crate::layout::Axis::Rows))
        );
    }

    #[test]
    fn menus_open_in_every_window_that_holds_one_cell() {
        for (columns, rows) in [(42, 30), (41, 30), (22, 4), (12, 2), (1, 1)] {
            let window = Rect {
                width: columns * 8 + 3,
                height: rows * 20 + 7,
                ..WINDOW
            };
            for anchor in [
                None,
                Some([0.0, 0.0]),
                Some([
                    f64::from(window.width) - 1.0,
                    f64::from(window.height) - 1.0,
                ]),
            ] {
                let mut menu = Menu::default();
                menu.open(anchor);
                press(&mut menu, NamedKey::End, window);
                let Placement { area, lines, .. } = list(&menu).place(window, CELL).unwrap();
                assert!(area.x + area.width <= window.width, "{window:?}");
                assert!(area.y + area.height <= window.height, "{window:?}");
                assert_eq!(lines.iter().filter(|line| line.selected).count(), 1);
                let mut scene = Scene::new(retro_renderer::scene::Rgb(0, 0, 0), 14, 20);
                menu.draw(&mut scene, window, CELL);
                assert!(!scene.glyphs.is_empty());
            }
        }
        let sub_cell = Rect { width: 7, ..WINDOW };
        let mut menu = Menu::default();
        menu.open(None);
        assert!(list(&menu).place(sub_cell, CELL).is_none());
        press(&mut menu, NamedKey::ArrowDown, sub_cell);
        press(&mut menu, NamedKey::Escape, sub_cell);
        assert!(!menu.is_open());
    }

    #[test]
    fn shortcut_help_scrolls_and_returns_to_its_menu() {
        for anchor in [None, Some([10.0, 10.0])] {
            for by_mouse in [true, false] {
                let mut menu = Menu::default();
                menu.open(anchor);
                press(&mut menu, NamedKey::End, SHORT);
                let before = list(&menu).place(SHORT, CELL).unwrap().visible;
                assert_eq!(press(&mut menu, NamedKey::Enter, SHORT), None);
                assert!(matches!(menu, Menu::Shortcuts { scroll: 0, .. }));

                let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
                assert_eq!(
                    menu.key(Key::Character("t"), ctrl_shift, SHORT, CELL),
                    (None, false)
                );
                press(&mut menu, NamedKey::ArrowDown, SHORT);
                assert!(matches!(menu, Menu::Shortcuts { scroll: 1, .. }));
                menu.wheel(SHORT, CELL, None, -1);
                assert!(matches!(menu, Menu::Shortcuts { scroll: 4, .. }));
                press(&mut menu, NamedKey::End, SHORT);
                let limit = help_scroll(SHORT, CELL).0;
                assert!(matches!(menu, Menu::Shortcuts { scroll, .. } if scroll == limit));
                press(&mut menu, NamedKey::Home, SHORT);
                assert!(matches!(menu, Menu::Shortcuts { scroll: 0, .. }));

                menu.click(SHORT, CELL, Some([20.0, 50.0]));
                assert!(matches!(menu, Menu::Shortcuts { .. }));
                if by_mouse {
                    menu.click(SHORT, CELL, Some([20.0, 5.0]));
                } else {
                    press(&mut menu, NamedKey::Escape, SHORT);
                }
                assert_eq!(selected(&menu), "Keyboard shortcuts");
                assert_eq!(list(&menu).place(SHORT, CELL).unwrap().visible, before);
            }
        }
    }

    #[test]
    fn the_wheel_reaches_every_row_when_only_one_fits() {
        let window = Rect {
            height: 20,
            ..WINDOW
        };
        let mut menu = Menu::default();
        menu.open(Some([0.0, 0.0]));
        for row in 1..list(&menu).rows().len() {
            menu.wheel(window, CELL, None, -1);
            assert_eq!(list(&menu).selected, row);
        }
    }

    #[test]
    fn shortcut_help_shows_text_in_a_short_window() {
        for (columns, rows) in [(80, 1), (80, 2), (80, 3), (80, 4), (3, 5), (1, 5)] {
            let window = Rect {
                width: columns * 8,
                height: rows * 20,
                ..WINDOW
            };
            let menu = Menu::Shortcuts {
                scroll: 0,
                source: List::new(Kind::Panel),
            };
            let mut scene = Scene::new(retro_renderer::scene::Rgb(0, 0, 0), 14, 20);
            menu.draw(&mut scene, window, CELL);
            let back = usize::from(rows > 1);
            assert!(scene.glyphs.len() > back, "{columns}x{rows}");
        }
    }

    #[test]
    fn closing_a_pane_needs_a_confirmation_for_that_pane() {
        let pane = PaneId(7);
        let mut menu = Menu::default();
        menu.confirm_close(pane);
        assert_eq!(press(&mut menu, NamedKey::Enter, WINDOW), None);
        assert!(!menu.is_open());

        menu.confirm_close(pane);
        press(&mut menu, NamedKey::ArrowDown, WINDOW);
        assert_eq!(
            press(&mut menu, NamedKey::Enter, WINDOW),
            Some(Action::CloseConfirmed(pane))
        );

        menu.confirm_close(pane);
        let point = row_point(&menu, WINDOW, 1);
        assert_eq!(
            menu.click(WINDOW, CELL, Some(point)),
            Some(Action::CloseConfirmed(pane))
        );

        menu.confirm_close(pane);
        assert_eq!(menu.click(WINDOW, CELL, Some([1.0, 1.0])), None);
        assert!(!menu.is_open());

        menu.confirm_close(pane);
        assert!(!menu.pane_closed(PaneId(8)));
        assert!(menu.is_open());
        assert!(menu.pane_closed(pane));
        assert!(!menu.is_open());
    }

    #[test]
    fn modal_shortcuts_take_priority_and_keep_their_modifier_exceptions() {
        let mut menu = Menu::default();
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let super_chord = ctrl_shift | ModifiersState::SUPER;
        let character = |menu: &mut Menu, text, modifiers| {
            menu.key(Key::Character(text), modifiers, WINDOW, CELL)
        };
        menu.open(None);
        assert_eq!(character(&mut menu, "p", super_chord), (None, true));
        assert!(!menu.is_open());

        menu.open(None);
        assert_eq!(
            character(&mut menu, "p", super_chord | ModifiersState::ALT),
            (None, false)
        );
        assert_eq!(character(&mut menu, "t", ctrl_shift), (None, false));
        assert_eq!(
            character(&mut menu, "-", ModifiersState::CONTROL),
            (Some(Action::Zoom(Zoom::Out)), false)
        );
        assert!(menu.is_open());
        assert_eq!(
            character(&mut menu, "S", super_chord | ModifiersState::ALT),
            (Some(Action::Settings), true)
        );
        assert!(!menu.is_open());
    }
}
