//! Stateless scene helpers for window controls: the tab bar, the pane dividers, and the settings panel.

use retro_renderer::scene::{Cluster, Glyph, Rect, Rgb, Scene};

use crate::config::{self, TabPosition};
use crate::layout;
use crate::panel::{Line, columns_of, truncate};
use crate::settings::{self, Category, CategoryFooter, Key, Settings};

const DIVIDER: Rgb = Rgb(48, 48, 48);
/// Marks the focused pane. The contrast with `DIVIDER` does not depend on the theme.
const FOCUS: Rgb = Rgb(240, 240, 240);
const TAB: Rgb = Rgb(40, 40, 40);
const TAB_TEXT: Rgb = Rgb(200, 200, 200);
const RUNNING_MARKER: &str = "●";

pub(crate) fn quick_settings_scene(
    window: Rect,
    font_size: u16,
    (width, height): (u16, u16),
    settings: Option<&Settings>,
) -> Scene {
    let mut scene = Scene::new(TAB, font_size, height);
    let cell = [u32::from(width), u32::from(height)];
    draw_panel(
        &mut scene,
        window,
        &settings_lines(window, settings, cell),
        cell,
        panel_padding(window, cell),
    );
    scene
}

/// The key of the control under `point` in the panel that `quick_settings_scene` draws.
pub(crate) fn settings_key_at(
    window: Rect,
    settings: Option<&Settings>,
    cell: [u32; 2],
    point: [f64; 2],
) -> Option<Key> {
    let (column, row) = cell_at(window, cell, point)?;
    let padding = panel_padding(window, cell);
    settings_lines(window, settings, cell)
        .get(row.checked_sub(padding[1] as usize)?)?
        .key_at(column.checked_sub(padding[0] as usize)?)
}

/// The lines that fit in the window.
fn settings_lines(window: Rect, settings: Option<&Settings>, cell: [u32; 2]) -> Vec<Line> {
    let (columns, rows) = full_panel_size(window, cell);
    if columns == 0 || rows == 0 {
        return Vec::new();
    }
    let lines = match settings {
        Some(settings) => match settings.category() {
            Some(category) => return category_lines(&category, columns, rows),
            None => settings.lines(),
        },
        None => vec![Line::new(" Loading settings…"), settings::close_button()],
    };
    // The last line has the buttons. Keep it on screen when the text above does not fit.
    let (buttons, text) = lines.split_last().expect("a panel has a last line");
    let buttons = buttons.wrap(columns);
    if rows <= buttons.len() {
        return visible_lines(&lines, columns, rows, 0);
    }
    let mut visible = visible_lines(text, columns, rows - buttons.len(), 0);
    visible.extend(buttons);
    visible
}

/// The column and row of `point` in `area`.
pub(crate) fn cell_at(area: Rect, cell: [u32; 2], [x, y]: [f64; 2]) -> Option<(usize, usize)> {
    contains(area, [x, y]).then(|| {
        (
            ((x - f64::from(area.x)) / f64::from(cell[0])) as usize,
            ((y - f64::from(area.y)) / f64::from(cell[1])) as usize,
        )
    })
}

pub(crate) fn contains(area: Rect, [x, y]: [f64; 2]) -> bool {
    x >= f64::from(area.x)
        && x < f64::from(area.x + area.width)
        && y >= f64::from(area.y)
        && y < f64::from(area.y + area.height)
}

pub(crate) struct TabStyle {
    pub position: TabPosition,
    /// Cells per tab at the left or right.
    pub height: u32,
    /// Columns before the label.
    pub padding: u32,
    pub border: bool,
    pub background: Rgb,
    pub foreground: Rgb,
    pub active_background: Rgb,
    pub active_foreground: Rgb,
    pub border_color: Rgb,
    pub running: Rgb,
}

impl TabStyle {
    pub fn new(tabs: &config::Tabs) -> Self {
        let color = |config::Color(retro_terminal::Rgb(red, green, blue)): &config::Color| {
            Rgb(*red, *green, *blue)
        };
        let colors = &tabs.colors;
        Self {
            position: tabs.position,
            height: u32::from(tabs.height),
            padding: u32::from(tabs.padding),
            border: tabs.border,
            background: color(&colors.background),
            foreground: color(&colors.foreground),
            active_background: color(&colors.active_background),
            active_foreground: color(&colors.active_foreground),
            border_color: color(&colors.border),
            running: color(&colors.running),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TabLabel {
    pub text: String,
    pub active: bool,
    pub running: bool,
}

/// Splits `window` into the tab bar of `thickness` pixels and the rest.
pub(crate) fn split_tab_bar(window: Rect, position: TabPosition, thickness: u32) -> (Rect, Rect) {
    let horizontal = thickness.min(window.height);
    let vertical = thickness.min(window.width);
    let (top, bottom, left, right) = (
        Rect {
            height: horizontal,
            ..window
        },
        Rect {
            y: window.y + window.height - horizontal,
            height: horizontal,
            ..window
        },
        Rect {
            width: vertical,
            ..window
        },
        Rect {
            x: window.x + window.width - vertical,
            width: vertical,
            ..window
        },
    );
    match position {
        TabPosition::Top => (
            top,
            Rect {
                y: window.y + horizontal,
                height: window.height - horizontal,
                ..window
            },
        ),
        TabPosition::Bottom => (
            bottom,
            Rect {
                height: window.height - horizontal,
                ..window
            },
        ),
        TabPosition::Left => (
            left,
            Rect {
                x: window.x + vertical,
                width: window.width - vertical,
                ..window
            },
        ),
        TabPosition::Right => (
            right,
            Rect {
                width: window.width - vertical,
                ..window
            },
        ),
    }
}

/// The tabs that fit in the bar. Tab `first` is in `slots[0]`.
pub(crate) struct TabRects {
    pub first: usize,
    slots: Vec<Rect>,
}

impl TabRects {
    /// The index of the tab under `point`.
    pub fn tab_at(&self, point: [f64; 2]) -> Option<usize> {
        tab_at(point, &self.slots).map(|slot| self.first + slot)
    }
}

/// Equal-width tabs in whole cells at the top or bottom; stacked tabs of `style.height` cells at
/// the left or right. When not every tab fits, the visible tabs end at the active tab.
pub(crate) fn tab_rects(
    bar: Rect,
    count: usize,
    active: usize,
    style: &TabStyle,
    cell: [u32; 2],
) -> TabRects {
    let [cell_width, line_height] = cell;
    let vertical = style.position.is_vertical();
    let height = (style.height * line_height).min(bar.height);
    let capacity = if vertical {
        bar.height.checked_div(height).unwrap_or(0)
    } else {
        bar.width / cell_width
    };
    let visible = count.min(capacity as usize) as u32;
    let first = (active + 1).saturating_sub(visible as usize);
    let width = if vertical {
        bar.width
    } else {
        capacity / visible.max(1) * cell_width
    };
    let slots = (0..visible)
        .map(|slot| {
            if vertical {
                Rect {
                    y: bar.y + slot * height,
                    height,
                    ..bar
                }
            } else {
                Rect {
                    x: bar.x + slot * width,
                    width,
                    ..bar
                }
            }
        })
        .collect();
    TabRects { first, slots }
}

/// The active tab uses the active colors; a running tab starts with a marker. `labels` start at
/// tab `tabs.first`.
pub(crate) fn tab_bar(
    scene: &mut Scene,
    bar: Rect,
    tabs: &TabRects,
    labels: impl Iterator<Item = TabLabel>,
    style: &TabStyle,
    cell: [u32; 2],
) {
    let [cell_width, line_height] = cell;
    scene.fill(bar, style.background);
    for (tab, label) in tabs.slots.iter().zip(labels) {
        let (background, color) = if label.active {
            (style.active_background, style.active_foreground)
        } else {
            (style.background, style.foreground)
        };
        scene.fill(*tab, background);
        let mut x = tab.x + style.padding * cell_width;
        let mut columns = (tab.width / cell_width).saturating_sub(style.padding) as usize;
        let row = Rect {
            y: tab.y + tab.height.saturating_sub(line_height) / 2,
            height: line_height.min(tab.height),
            ..*tab
        };
        let mut text = |text: String, color, x| {
            let width = columns_of(&text) as u32 * cell_width;
            if width > 0 {
                scene.glyphs.push(Glyph {
                    bounds: Rect { x, width, ..row },
                    color,
                    cluster: Cluster {
                        text: text.into(),
                        bold: label.active,
                        italic: false,
                    },
                });
            }
        };
        if label.running && columns >= 2 {
            text(RUNNING_MARKER.into(), style.running, x);
            x += 2 * cell_width;
            columns -= 2;
        }
        text(truncate(&label.text, columns), color, x);
    }
    if style.border {
        tab_borders(scene, bar, &tabs.slots, style);
    }
}

/// One-pixel lines between tabs and on the bar edge that faces the terminal.
fn tab_borders(scene: &mut Scene, bar: Rect, tabs: &[Rect], style: &TabStyle) {
    let vertical = style.position.is_vertical();
    for tab in tabs.iter().take(tabs.len().saturating_sub(1)) {
        let line = if vertical {
            Rect {
                y: tab.y + tab.height - 1,
                height: 1,
                ..*tab
            }
        } else {
            Rect {
                x: tab.x + tab.width - 1,
                width: 1,
                ..*tab
            }
        };
        scene.fill(line, style.border_color);
    }
    let edge = match style.position {
        TabPosition::Top => Rect {
            y: bar.y + bar.height.saturating_sub(1),
            height: 1,
            ..bar
        },
        TabPosition::Bottom => Rect { height: 1, ..bar },
        TabPosition::Left => Rect {
            x: bar.x + bar.width.saturating_sub(1),
            width: 1,
            ..bar
        },
        TabPosition::Right => Rect { width: 1, ..bar },
    };
    scene.fill(edge, style.border_color);
}

/// The tab under `point`.
pub(crate) fn tab_at(point: [f64; 2], tabs: &[Rect]) -> Option<usize> {
    tabs.iter().position(|tab| contains(*tab, point))
}

/// Draws the dividers. The half next to the `focused` pane is bright along that pane.
pub(crate) fn dividers(
    scene: &mut Scene,
    dividers: &[layout::Rect],
    focused: Option<layout::Rect>,
) {
    for divider in dividers {
        let area = Rect {
            x: divider.x,
            y: divider.y,
            width: divider.width,
            height: divider.height,
        };
        scene.fill(area, DIVIDER);
        if let Some(stripe) = focused.and_then(|pane| focus_stripe(area, pane)) {
            scene.fill(stripe, FOCUS);
        }
    }
}

fn focus_stripe(divider: Rect, pane: layout::Rect) -> Option<Rect> {
    // The start and length that two spans share.
    let shared = |start: u32, length: u32, other: u32, other_length: u32| {
        let from = start.max(other);
        let to = (start + length).min(other + other_length);
        (from < to).then(|| (from, to - from))
    };
    let (right, bottom) = (divider.x + divider.width, divider.y + divider.height);
    let before = pane.x + pane.width == divider.x;
    if before || pane.x == right {
        let (y, height) = shared(divider.y, divider.height, pane.y, pane.height)?;
        let width = divider.width / 2;
        let x = if before { divider.x } else { right - width };
        return Some(Rect {
            x,
            y,
            width,
            height,
        });
    }
    let above = pane.y + pane.height == divider.y;
    if above || pane.y == bottom {
        let (x, width) = shared(divider.x, divider.width, pane.x, pane.width)?;
        let height = divider.height / 2;
        let y = if above { divider.y } else { bottom - height };
        return Some(Rect {
            x,
            y,
            width,
            height,
        });
    }
    None
}

/// Uses the whole of `area` and wraps text before choosing the visible rows.
pub(crate) fn full_panel(
    scene: &mut Scene,
    area: Rect,
    lines: &[Line],
    cell: [u32; 2],
    scroll: usize,
) {
    let (columns, rows) = full_panel_size(area, cell);
    let visible = if columns == 0 || rows == 0 {
        Vec::new()
    } else {
        visible_lines(lines, columns, rows, scroll)
    };
    draw_panel(scene, area, &visible, cell, panel_padding(area, cell));
}

/// The wrapped rows from `scroll`, or the rows that end at the selected one.
fn visible_lines(lines: &[Line], columns: usize, rows: usize, scroll: usize) -> Vec<Line> {
    let mut wrapped = wrap_panel(lines, columns);
    let start = wrapped
        .iter()
        .rposition(|line| line.selected)
        .map_or(scroll, |index| (index + 1).saturating_sub(rows))
        .min(wrapped.len().saturating_sub(rows));
    wrapped.drain(..start);
    wrapped.truncate(rows);
    wrapped
}

pub(crate) fn full_panel_scroll_limit(window: Rect, lines: &[Line], cell: [u32; 2]) -> usize {
    let (columns, rows) = full_panel_size(window, cell);
    wrap_panel(lines, columns.max(1)).len().saturating_sub(rows)
}

/// The padding in cells of a panel that covers `area`. A small panel uses all cells for text.
fn panel_padding(area: Rect, [width, height]: [u32; 2]) -> [u32; 2] {
    [
        u32::from(area.width / width >= 16),
        u32::from(area.height / height >= 6),
    ]
}

/// The text columns and rows of a panel that covers `area`.
pub(crate) fn full_panel_size(area: Rect, cell: [u32; 2]) -> (usize, usize) {
    let [x, y] = panel_padding(area, cell);
    // Padding also leaves one column for fractional font advances.
    (
        (area.width / cell[0] - 3 * x) as usize,
        (area.height / cell[1] - 2 * y) as usize,
    )
}

fn category_lines(category: &Category, columns: usize, rows: usize) -> Vec<Line> {
    let selected = category
        .items
        .iter()
        .position(|line| line.selected)
        .expect("a settings category has a selected item");
    let items: Vec<_> = category
        .items
        .iter()
        .map(|line| line.wrap(columns))
        .collect();
    let wrap = |text: &str| Line::new(text).wrap(columns);
    let strip = category.strip.as_ref().map(|strip| {
        if columns_of(&strip.full.text) <= columns {
            strip.full.clone()
        } else {
            strip.narrow.fit(columns)
        }
    });
    let title = wrap(&category.title);
    let mut header = title.clone();
    header.extend(
        strip
            .iter()
            .flat_map(|strip| [Line::default(), strip.clone()]),
    );
    let CategoryFooter {
        details,
        status,
        help,
        ..
    } = &category.footer;
    let essentials: Vec<_> = status
        .iter()
        .flat_map(|status| wrap(status))
        .chain(help.wrap(columns))
        .collect();
    let details: Vec<_> = details.iter().flat_map(|text| wrap(text)).collect();
    let mut footer = vec![Line::default()];
    if !details.is_empty() {
        footer.extend(details);
        footer.push(Line::default());
    }
    footer.extend_from_slice(&essentials);

    if let Some(list) = fit_category(&items, selected, columns, rows, &header, &footer) {
        return list;
    }
    header.retain(|line| !line.text.is_empty());
    footer.retain(|line| !line.text.is_empty());
    let strip: Vec<_> = strip.into_iter().collect();
    fit_category(&items, selected, columns, rows, &header, &footer)
        .or_else(|| fit_category(&items, selected, columns, rows, &strip, &essentials))
        .unwrap_or_else(|| compact_category(category, selected, columns, rows))
}

fn fit_category(
    items: &[Vec<Line>],
    selected: usize,
    columns: usize,
    rows: usize,
    header: &[Line],
    footer: &[Line],
) -> Option<Vec<Line>> {
    let available = rows.checked_sub(header.len() + footer.len())?;
    let total = items.len();
    if items.iter().map(Vec::len).sum::<usize>() <= available {
        return Some(
            header
                .iter()
                .chain(items.iter().flatten())
                .chain(footer)
                .cloned()
                .collect(),
        );
    }

    // Try earlier starts first so equal-sized ranges keep the earlier items visible.
    let mut best = 0..0;
    let mut top = Vec::new();
    for start in 0..=selected {
        let mut height = 0;
        for (index, item) in items.iter().enumerate().skip(start) {
            height += item.len();
            if height > available {
                break;
            }
            let end = index + 1;
            if end <= selected || end - start <= best.len() {
                continue;
            }
            let cue = Line::new(range_text(start, end, total)).wrap(columns);
            if height + cue.len() + usize::from(end < total) <= available {
                best = start..end;
                top = cue;
            }
        }
    }
    if best.is_empty() {
        return None;
    }
    let bottom = (best.end < total).then(|| Line::new(" ↓"));
    Some(
        header
            .iter()
            .cloned()
            .chain(top)
            .chain(items[best].iter().flatten().cloned())
            .chain(bottom)
            .chain(footer.iter().cloned())
            .collect(),
    )
}

fn range_text(start: usize, end: usize, total: usize) -> String {
    let arrow = if start > 0 { "↑ " } else { "" };
    format!(" {arrow}{}–{end} of {total}", start + 1)
}

fn compact_category(
    category: &Category,
    selected: usize,
    columns: usize,
    rows: usize,
) -> Vec<Line> {
    let CategoryFooter {
        status,
        help,
        short_help,
        ..
    } = &category.footer;
    // Buttons that do not fit side by side take two rows.
    let buttons = if columns_of(&help.text) <= columns {
        vec![help.clone()]
    } else {
        short_help.wrap(columns)
    };
    let strip_rows = usize::from(category.strip.is_some());
    let line = &category.items[selected];
    let wrapped = line.wrap(columns);
    let item = if wrapped.len() + strip_rows + buttons.len() <= rows {
        wrapped
    } else {
        vec![line.fit(columns)]
    };
    let mut remaining = rows - item.len();
    let help = if buttons.len() + strip_rows <= remaining {
        remaining -= buttons.len();
        buttons
    } else {
        let count = remaining.saturating_sub(strip_rows).max(1).min(remaining);
        remaining -= count;
        buttons.into_iter().take(count).collect()
    };
    let mut take_line = |line: &Line| {
        if remaining == 0 {
            return None;
        }
        remaining -= 1;
        Some(line.compact(columns))
    };
    let strip = category
        .strip
        .as_ref()
        .and_then(|strip| take_line(&strip.narrow.fit(columns)));
    let status = status.as_ref().and_then(|text| take_line(&Line::new(text)));
    let total = category.items.len();
    let top = (total > 1)
        .then(|| Line::new(range_text(selected, selected + 1, total)))
        .and_then(|line| take_line(&line));
    let bottom = (selected + 1 < total)
        .then(|| take_line(&Line::new("↓")))
        .flatten();
    strip
        .into_iter()
        .chain(top)
        .chain(item)
        .chain(bottom)
        .chain(status)
        .chain(help)
        .collect()
}

fn wrap_panel(lines: &[Line], columns: usize) -> Vec<Line> {
    lines.iter().flat_map(|line| line.wrap(columns)).collect()
}

/// Draws the panel on top of everything pushed before; glyphs under it are removed. `padding` is
/// in cells.
pub(crate) fn draw_panel(
    scene: &mut Scene,
    panel: Rect,
    lines: &[Line],
    cell: [u32; 2],
    padding: [u32; 2],
) {
    let [cell_width, line_height] = cell;
    scene.glyphs.retain(|glyph| {
        let bounds = glyph.bounds;
        bounds.x + bounds.width <= panel.x
            || bounds.x >= panel.x + panel.width
            || bounds.y + bounds.height <= panel.y
            || bounds.y >= panel.y + panel.height
    });
    scene.fill(panel, TAB);
    let inner = (panel.width / cell_width).saturating_sub(2 * padding[0]);
    for (index, line) in lines.iter().enumerate() {
        let row = Rect {
            x: panel.x + padding[0] * cell_width,
            y: panel.y + (index as u32 + padding[1]) * line_height,
            width: inner * cell_width,
            height: line_height,
        };
        let color = if line.selected {
            scene.fill(row, TAB_TEXT);
            TAB
        } else {
            TAB_TEXT
        };
        let text = truncate(&line.text, inner as usize);
        if text.is_empty() {
            continue;
        }
        // A shaped line can advance farther than its rounded cell count.
        scene.glyphs.push(Glyph {
            bounds: row,
            color,
            cluster: Cluster {
                text: text.into(),
                bold: line.selected,
                italic: false,
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Overrides;

    fn bar(width: u32) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width,
            height: 20,
        }
    }

    #[test]
    fn quick_settings_covers_even_a_window_smaller_than_one_cell() {
        let mut settings = Settings::open(Some("config.toml".into()), None, Overrides::default());
        let window = Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 8,
        };
        let assert_covers = |scene: Scene| {
            assert_eq!(scene.fills.len(), 1);
            assert_eq!(scene.fills[0].bounds, window);
            assert!(scene.glyphs.is_empty());
        };
        assert_covers(quick_settings_scene(window, 14, (8, 20), None));
        assert_covers(quick_settings_scene(window, 14, (8, 20), Some(&settings)));
        settings.key(Key::Activate);
        assert_covers(quick_settings_scene(window, 14, (8, 20), Some(&settings)));
    }

    #[test]
    fn theme_list_keeps_the_selected_entry_visible_in_a_small_window() {
        let mut settings = Settings::open(Some("config.toml".into()), None, Overrides::default());
        settings.key(Key::Down);
        settings.key(Key::Activate);
        for _ in 0..10 {
            settings.key(Key::Down);
        }
        let selected = settings
            .lines()
            .into_iter()
            .find(|line| line.selected)
            .unwrap()
            .text;
        let window = Rect {
            x: 0,
            y: 0,
            width: 176,
            height: 20,
        };
        let scene = quick_settings_scene(window, 14, (8, 20), Some(&settings));
        assert_eq!(scene.glyphs.len(), 1);
        assert_eq!(scene.glyphs[0].cluster.text, selected.trim_start());
        assert!(scene.glyphs[0].cluster.bold);
    }

    #[test]
    fn a_long_profile_name_keeps_its_end_visible_while_typing() {
        let mut settings = Settings::open(Some("config.toml".into()), None, Overrides::default());
        settings.key(Key::Activate);
        settings.key(Key::Down);
        settings.key(Key::Enter);
        for c in "a-long-profile-name-with-the-cursor-at-the-end".chars() {
            settings.key(Key::Character(c));
        }
        let window = Rect {
            x: 0,
            y: 0,
            width: 176,
            height: 20,
        };
        let scene = quick_settings_scene(window, 14, (8, 20), Some(&settings));
        assert_eq!(scene.glyphs.len(), 1);
        assert!(scene.glyphs[0].cluster.text.ends_with("end_"));
    }

    #[test]
    fn full_panel_uses_window_and_keeps_wrapped_text() {
        let window = Rect {
            height: 100,
            ..bar(160)
        };
        let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
        let lines = vec![Line::new("Next tab Ctrl+PageDown / Ctrl+PageUp")];
        full_panel(&mut scene, window, &lines, [8, 20], 0);
        assert_eq!(scene.fills[0].bounds, window);
        assert!(
            scene
                .glyphs
                .iter()
                .any(|glyph| glyph.cluster.text.contains("Ctrl+PageUp"))
        );
    }

    fn example_category(count: usize, selected: usize) -> Category {
        Category {
            title: "General".into(),
            strip: None,
            items: (1..=count)
                .map(|index| {
                    Line::new(format!("Item {index}")).row(Key::Row(index), index == selected)
                })
                .collect(),
            footer: CategoryFooter {
                details: vec![],
                status: None,
                help: Line::new("Up/Down select  Esc cancel"),
                short_help: Line::new("Esc"),
            },
        }
    }

    fn draw_category(scene: &mut Scene, window: Rect, category: &Category, cell: [u32; 2]) {
        let (columns, rows) = full_panel_size(window, cell);
        let lines = if rows == 0 {
            Vec::new()
        } else {
            category_lines(category, columns, rows)
        };
        draw_panel(scene, window, &lines, cell, panel_padding(window, cell));
    }

    #[test]
    fn settings_category_uses_all_available_rows() {
        for count in [1, 9] {
            let category = example_category(count, count);
            let lines = category_lines(&category, 60, count + 3);
            assert_eq!(lines[1..=count], category.items);
            assert_eq!(lines.last().unwrap(), &category.footer.help);
            assert_eq!(lines.len(), count + 3);
        }
    }

    #[test]
    fn settings_category_marks_overflow_at_each_edge() {
        for (selected, range, hidden_below) in [
            (1, "1–3 of 9", true),
            (5, "↑ 3–5 of 9", true),
            (9, "↑ 6–9 of 9", false),
        ] {
            let category = example_category(9, selected);
            let lines = category_lines(&category, 60, 8);
            assert_eq!(lines[1].text.trim(), range);
            let item_count = if hidden_below { 3 } else { 4 };
            assert_eq!(
                lines[2 + item_count].text.trim(),
                if hidden_below { "↓" } else { "" }
            );
            let highlighted: Vec<_> = lines.iter().filter(|line| line.selected).collect();
            assert_eq!(highlighted, [&category.items[selected - 1]]);
            assert_eq!(lines.last().unwrap(), &category.footer.help);
        }
    }

    #[test]
    fn settings_category_counts_wrapped_items_once_and_keeps_the_footer() {
        let mut category = example_category(9, 5);
        category.items[4].text = "Selected item with a long value".into();
        category.footer.details = vec!["File /a/very/long/settings-path".into()];
        category.footer.status = Some("Status with a long explanation".into());
        let lines = category_lines(&category, 16, 17);
        assert_eq!(lines[1].text.trim(), "↑ 4–5 of 9");
        let highlighted: Vec<_> = lines
            .iter()
            .filter(|line| line.selected)
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(highlighted, ["Selected item", "with a long", "value"]);
        assert!(lines.iter().any(|line| line.text.contains("/a/very/long")));
        assert!(lines.iter().any(|line| line.text.contains("explanation")));
        assert!(lines.iter().any(|line| line.text.contains("Up/Down")));
        assert_eq!(lines.last().unwrap().text, "cancel");
        assert!(lines.len() <= 17);
    }

    #[test]
    fn settings_category_draws_in_a_window_with_at_most_one_row() {
        let mut category = example_category(9, 5);
        category.items[4].text = "界界界".into();
        for rows in [0, 1] {
            let window = Rect {
                height: rows * 20 + 10,
                ..bar(3 * 8)
            };
            let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
            draw_category(&mut scene, window, &category, [8, 20]);
            assert_eq!(scene.fills[0].bounds, window);
            if rows == 0 {
                assert!(scene.glyphs.is_empty());
            } else {
                assert_eq!(scene.glyphs.len(), 1);
                assert_eq!(scene.glyphs[0].cluster.text, "界");
                assert!(scene.glyphs[0].cluster.bold);
            }
        }
    }

    #[test]
    fn settings_category_keeps_the_selection_and_help_after_resize() {
        let mut settings = Settings::open(Some("config.toml".into()), None, Overrides::default());
        for _ in 0..9 {
            settings.key(Key::Down);
        }
        let category = settings.category().unwrap();
        for (height, count) in [(16 * 20, 4), (23 * 20, 10)] {
            let window = Rect { height, ..bar(800) };
            let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
            draw_category(&mut scene, window, &category, [8, 20]);
            let has_text = |text: &str| {
                scene
                    .glyphs
                    .iter()
                    .any(|glyph| glyph.cluster.text.contains(text))
            };
            assert_eq!(has_text("↑ 7–10 of 10"), count == 4);
            assert_eq!(has_text("Profile"), count == 10);
            assert!(has_text("Up/Down select"));
            let highlighted: Vec<_> = scene
                .glyphs
                .iter()
                .filter(|glyph| glyph.cluster.bold)
                .collect();
            assert_eq!(highlighted.len(), 1);
            assert!(highlighted[0].cluster.text.contains("Frame blue"));
        }
    }

    fn style(position: TabPosition) -> TabStyle {
        TabStyle::new(&config::Tabs {
            position,
            ..config::Tabs::default()
        })
    }

    fn label(text: &str, active: bool) -> TabLabel {
        TabLabel {
            text: text.into(),
            active,
            running: false,
        }
    }

    /// Draws the tabs as the app does: the active tab stays in view.
    fn draw_tabs(
        scene: &mut Scene,
        bar: Rect,
        labels: &[TabLabel],
        style: &TabStyle,
        cell: [u32; 2],
    ) {
        let active = labels.iter().position(|label| label.active).unwrap_or(0);
        let tabs = tab_rects(bar, labels.len(), active, style, cell);
        tab_bar(
            scene,
            bar,
            &tabs,
            labels.iter().skip(tabs.first).cloned(),
            style,
            cell,
        );
    }

    #[test]
    fn tab_bar_marks_the_active_tab_and_truncates_labels() {
        let labels = vec![
            label("1: shell", false),
            label("2: a very long title", true),
        ];
        let top = style(TabPosition::Top);
        let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
        draw_tabs(&mut scene, bar(160), &labels, &top, [8, 20]);
        assert_eq!(scene.fills.len(), 3);
        assert_eq!(scene.fills[1].color, TAB);
        assert_eq!(scene.fills[2].color, TAB_TEXT);
        assert_eq!(scene.fills[2].bounds.x, 80);
        assert_eq!(scene.glyphs[0].cluster.text, "1: shell");
        assert_eq!(scene.glyphs[1].cluster.text, "2: a very ");
        assert_eq!(scene.glyphs[1].color, TAB);
        assert_eq!(scene.glyphs[1].bounds.width, 80);
        let tabs = tab_rects(bar(160), 2, 1, &top, [8, 20]);
        assert_eq!(tabs.tab_at([79.0, 5.0]), Some(0));
        assert_eq!(tabs.tab_at([80.0, 5.0]), Some(1));
        assert_eq!(tabs.tab_at([165.0, 5.0]), None);
        assert_eq!(tabs.tab_at([10.0, 25.0]), None);

        for width in [0, 8, 12] {
            let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
            draw_tabs(&mut scene, bar(width), &labels, &top, [8, 20]);
            assert!(scene.glyphs.iter().all(|glyph| glyph.bounds.width <= 8));
        }
        let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
        draw_tabs(&mut scene, bar(16), &[label("界", true)], &top, [8, 20]);
        assert_eq!(scene.glyphs[0].bounds.width, 16);
        let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
        draw_tabs(&mut scene, bar(8), &[label("界", true)], &top, [8, 20]);
        assert!(scene.glyphs.is_empty());
    }

    #[test]
    fn tab_bar_splits_the_window_on_each_side() {
        let window = Rect {
            height: 100,
            ..bar(160)
        };
        let cases = [
            (TabPosition::Top, (0, 0, 160, 20), (0, 20, 160, 80)),
            (TabPosition::Bottom, (0, 80, 160, 20), (0, 0, 160, 80)),
            (TabPosition::Left, (0, 0, 20, 100), (20, 0, 140, 100)),
            (TabPosition::Right, (140, 0, 20, 100), (0, 0, 140, 100)),
        ];
        let rect = |(x, y, width, height)| Rect {
            x,
            y,
            width,
            height,
        };
        for (position, bar, area) in cases {
            assert_eq!(
                split_tab_bar(window, position, 20),
                (rect(bar), rect(area)),
                "{position:?}"
            );
        }
        let (bar, area) = split_tab_bar(window, TabPosition::Top, 500);
        assert_eq!((bar.height, area.height), (100, 0));
    }

    #[test]
    fn tabs_that_do_not_fit_scroll_to_the_active_tab() {
        let left = TabStyle {
            height: 2,
            ..style(TabPosition::Left)
        };
        let bar = Rect {
            x: 0,
            y: 0,
            width: 80,
            height: 100,
        };
        let tabs = tab_rects(bar, 3, 2, &left, [8, 20]);
        assert_eq!(tabs.slots.len(), 2);
        assert_eq!(tabs.tab_at([70.0, 5.0]), Some(1));
        assert_eq!(tabs.tab_at([70.0, 45.0]), Some(2));
        assert_eq!(tabs.tab_at([70.0, 85.0]), None);

        let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
        let labels = [
            label("1: a", false),
            label("2: b", false),
            label("3: c", true),
        ];
        draw_tabs(&mut scene, bar, &labels, &left, [8, 20]);
        assert_eq!(scene.glyphs.len(), 2);
        assert_eq!(scene.glyphs[1].cluster.text, "3: c");
        assert_eq!(scene.glyphs[1].bounds.y, 50);
        assert_eq!(scene.glyphs[1].bounds.height, 20);

        // Two columns at the top hold two of the three tabs.
        let top = style(TabPosition::Top);
        assert_eq!(
            tab_rects(bar, 3, 0, &top, [40, 20]).tab_at([45.0, 5.0]),
            Some(1)
        );
        let tabs = tab_rects(bar, 3, 2, &top, [40, 20]);
        assert_eq!(tabs.tab_at([5.0, 5.0]), Some(1));
        assert_eq!(tabs.tab_at([45.0, 5.0]), Some(2));
    }

    #[test]
    fn running_tabs_show_a_marker_and_padding_moves_the_label() {
        let padded = TabStyle {
            padding: 1,
            ..style(TabPosition::Top)
        };
        let labels = [TabLabel {
            running: true,
            ..label("1: vim", false)
        }];
        let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
        draw_tabs(&mut scene, bar(160), &labels, &padded, [8, 20]);
        let marker = &scene.glyphs[0];
        assert_eq!(marker.cluster.text, RUNNING_MARKER);
        assert_eq!((marker.bounds.x, marker.color), (8, padded.running));
        assert_eq!(scene.glyphs[1].cluster.text, "1: vim");
        assert_eq!(scene.glyphs[1].bounds.x, 24);
    }

    #[test]
    fn borders_separate_tabs_and_face_the_terminal() {
        let window = Rect {
            height: 100,
            ..bar(160)
        };
        let labels = [label("1", true), label("2", false)];
        for (position, edge) in [
            (TabPosition::Top, (0, 19, 160, 1)),
            (TabPosition::Bottom, (0, 80, 160, 1)),
            (TabPosition::Left, (19, 0, 1, 100)),
            (TabPosition::Right, (140, 0, 1, 100)),
        ] {
            let bordered = TabStyle {
                border: true,
                ..style(position)
            };
            let (bar, _) = split_tab_bar(window, position, 20);
            let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
            draw_tabs(&mut scene, bar, &labels, &bordered, [8, 20]);
            let borders: Vec<_> = scene
                .fills
                .iter()
                .filter(|fill| fill.color == bordered.border_color)
                .map(|fill| {
                    let b = fill.bounds;
                    (b.x, b.y, b.width, b.height)
                })
                .collect();
            assert_eq!(borders.len(), 2, "{position:?}");
            assert_eq!(borders[1], edge, "{position:?}");
        }
    }

    fn split_rect(x: u32, y: u32, width: u32, height: u32) -> layout::Rect {
        layout::Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn the_divider_half_next_to_the_focused_pane_is_bright() {
        // Left pane, and a right side that is split into two stacked panes.
        let (left, top, bottom) = (
            split_rect(0, 0, 100, 204),
            split_rect(104, 0, 96, 100),
            split_rect(104, 104, 96, 100),
        );
        let lines = [split_rect(100, 0, 4, 204), split_rect(104, 100, 96, 4)];
        for (focused, expected) in [
            (left, vec![(100, 0, 2, 204)]),
            (top, vec![(102, 0, 2, 100), (104, 100, 96, 2)]),
            (bottom, vec![(102, 104, 2, 100), (104, 102, 96, 2)]),
        ] {
            let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
            dividers(&mut scene, &lines, Some(focused));
            let fills = |color| -> Vec<_> {
                scene
                    .fills
                    .iter()
                    .filter(|fill| fill.color == color)
                    .map(|fill| {
                        let b = fill.bounds;
                        (b.x, b.y, b.width, b.height)
                    })
                    .collect()
            };
            assert_eq!(fills(DIVIDER), [(100, 0, 4, 204), (104, 100, 96, 4)]);
            assert_eq!(fills(FOCUS), expected);
        }

        let collapsed = split_rect(0, 0, 100, 0);
        let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
        dividers(&mut scene, &lines[..1], Some(collapsed));
        dividers(&mut scene, &[], Some(left));
        assert_eq!(scene.fills.len(), 1);
    }

    #[test]
    fn a_panel_removes_the_glyphs_under_it_and_marks_the_selection() {
        let mut scene = Scene::new(Rgb(0, 0, 0), 14, 20);
        let glyph = |x, y| Glyph {
            bounds: Rect {
                x,
                y,
                width: 8,
                height: 20,
            },
            color: TAB_TEXT,
            cluster: Cluster {
                text: "a".into(),
                bold: false,
                italic: false,
            },
        };
        scene.glyphs = vec![glyph(208, 140), glyph(0, 160), glyph(280, 140)];
        let panel = Rect {
            x: 200,
            y: 140,
            width: 80,
            height: 80,
        };
        let selected = Line::new("selected").row(Key::Row(0), true);
        draw_panel(
            &mut scene,
            panel,
            &[Line::new("x".repeat(20)), selected],
            [8, 20],
            [1, 1],
        );
        let texts: Vec<_> = scene
            .glyphs
            .iter()
            .map(|glyph| (glyph.bounds.x, glyph.cluster.text.as_str()))
            .collect();
        assert_eq!(
            texts,
            [(0, "a"), (280, "a"), (208, "xxxxxxxx"), (208, "selected")]
        );
        assert_eq!(scene.fills[0].bounds, panel);
        assert_eq!(
            (scene.fills[1].bounds.y, scene.fills[1].color),
            (180, TAB_TEXT)
        );
        assert_eq!(scene.glyphs[3].color, TAB);
    }

    const CELL: [u32; 2] = [8, 20];

    /// Clicks the first drawn occurrence of `text`, as the app does.
    fn click(settings: &mut Settings, window: Rect, text: &str) {
        let lines = settings_lines(window, Some(settings), CELL);
        let (row, column) = lines
            .iter()
            .enumerate()
            .find_map(|(row, line)| {
                let index = line.text.find(text)?;
                Some((row, columns_of(&line.text[..index])))
            })
            .unwrap_or_else(|| panic!("{text} is not visible in {lines:?}"));
        let point = [
            (column as f64 + 1.5) * f64::from(CELL[0]),
            (row as f64 + 1.5) * f64::from(CELL[1]),
        ];
        let key = settings_key_at(window, Some(settings), CELL, point).expect("a target");
        settings.key(key);
    }

    fn selected_text(settings: &Settings) -> String {
        let lines = settings.lines();
        lines.into_iter().find(|line| line.selected).unwrap().text
    }

    #[test]
    fn quick_settings_works_with_the_mouse_alone() {
        let mut settings = Settings::open(Some("config.toml".into()), None, Overrides::default());
        let window = Rect {
            height: 500,
            ..bar(800)
        };
        click(&mut settings, window, "Effects");
        assert!(selected_text(&settings).contains("CRT effects"));
        click(&mut settings, window, "Bloom");
        assert!(selected_text(&settings).contains("Bloom"));
        click(&mut settings, window, "General");
        click(&mut settings, window, "Contrast");
        click(&mut settings, window, "Effects");
        let crt = settings.preview().effects.crt;
        click(&mut settings, window, "CRT effects");
        assert_eq!(settings.preview().effects.crt, !crt);
        click(&mut settings, window, "CRT effects");
        click(&mut settings, window, "General");

        // The first steppers on the page belong to the Profile row.
        click(&mut settings, window, "> ");
        assert!(settings.status().contains("only one profile"));

        click(&mut settings, window, "Theme");
        click(&mut settings, window, "Theme");
        click(&mut settings, window, "neon-cyan");
        assert_eq!(settings.preview().preset, "neon-cyan");
        click(&mut settings, window, "Profile");
        click(&mut settings, window, "Profile");
        click(&mut settings, window, "[D");
        assert!(settings.status().contains("cannot be deleted"));
        click(&mut settings, window, "New profile");
        assert!(settings.accepts_text());
        click(&mut settings, window, "[Esc");
        click(&mut settings, window, "Profile");
        click(&mut settings, window, "Default (config file)");
        click(&mut settings, window, "Discard and Switch");
        assert_ne!(settings.preview().preset, "neon-cyan");
    }

    #[test]
    fn the_small_profile_list_keeps_the_delete_button() {
        let mut settings = Settings::open(Some("config.toml".into()), None, Overrides::default());
        settings.key(Key::Activate);
        let (delete, choose, back) = (Key::Character('d'), Key::Enter, Key::Escape);
        for (columns, rows, keys) in [
            (30, 5, vec![delete, choose, back]),
            (10, 3, vec![delete, choose, back]),
            (10, 2, vec![choose, back]),
            (6, 3, vec![choose, back]),
        ] {
            let window = Rect {
                height: rows * 20,
                ..bar(columns * 8)
            };
            let lines = settings_lines(window, Some(&settings), CELL);
            for key in keys {
                assert!(
                    lines.iter().any(|line| {
                        (0..columns_of(&line.text)).any(|column| line.key_at(column) == Some(key))
                    }),
                    "{key:?} at {columns}x{rows}: {lines:?}"
                );
            }
        }
    }

    #[test]
    fn a_long_choice_wraps_in_a_small_window() {
        let mut category = example_category(2, 2);
        let name = "production-workstation-west-01";
        category.items[1].text = format!(" Delete {name}");
        let text: String = category_lines(&category, 27, 4)
            .into_iter()
            .filter(|line| line.selected)
            .map(|line| line.text)
            .collect();
        assert!(text.ends_with(name), "{text}");
    }

    #[test]
    fn a_narrow_window_steps_through_the_categories_with_the_mouse() {
        let mut settings = Settings::open(Some("config.toml".into()), None, Overrides::default());
        let window = Rect {
            height: 800,
            ..bar(43 * 8)
        };
        click(&mut settings, window, "> ");
        assert!(selected_text(&settings).contains("Font size"));
        click(&mut settings, window, "< ");
        click(&mut settings, window, "< ");
        assert!(selected_text(&settings).contains("Tab position"));
    }

    #[test]
    fn small_windows_keep_the_category_and_value_controls() {
        // Below 10 columns the two buttons need a row each.
        let sizes = (6..60).flat_map(|columns| {
            let fewest = if columns < 10 { 4 } else { 3 };
            (fewest..30).map(move |rows| (columns, rows))
        });
        for (columns, rows) in sizes {
            let window = Rect {
                height: rows * 20,
                ..bar(columns * 8)
            };
            let mut settings =
                Settings::open(Some("config.toml".into()), None, Overrides::default());
            for _ in 0..5 {
                let lines = settings_lines(window, Some(&settings), CELL);
                let keys: Vec<_> = lines
                    .iter()
                    .flat_map(|line| (0..columns_of(&line.text)).filter_map(|x| line.key_at(x)))
                    .collect();
                let (text_columns, text_rows) = full_panel_size(window, CELL);
                assert!(lines.len() <= text_rows);
                assert!(
                    lines
                        .iter()
                        .all(|line| columns_of(&line.text) <= text_columns)
                );
                let found = |test: fn(&Key) -> bool| keys.iter().any(test);
                let size = format!("{columns}x{rows}");
                assert!(found(|key| matches!(key, Key::Decrease(_))), "{size}");
                assert!(found(|key| matches!(key, Key::Increase(_))), "{size}");
                assert!(
                    found(|key| matches!(key, Key::PreviousCategory | Key::Category(_))),
                    "{size}"
                );
                assert!(
                    found(|key| matches!(key, Key::NextCategory | Key::Category(_))),
                    "{size}"
                );
                assert!(found(|key| *key == Key::Enter), "{size}");
                assert!(found(|key| *key == Key::Escape), "{size}");
                settings.key(Key::NextCategory);
            }
        }
    }

    #[test]
    fn quick_settings_shows_text_in_one_and_two_rows() {
        let settings = Settings::open(Some("config.toml".into()), None, Overrides::default());
        for rows in [1, 2] {
            let window = Rect {
                height: rows * 20,
                ..bar(400)
            };
            let scene = quick_settings_scene(window, 14, (8, 20), Some(&settings));
            assert_eq!(scene.glyphs.len(), rows as usize);
            assert!(scene.glyphs.iter().any(|glyph| glyph.cluster.bold));
        }
    }

    #[test]
    fn panels_without_settings_still_close_with_the_mouse() {
        let window = Rect {
            height: 200,
            ..bar(400)
        };
        let key = |settings: Option<&Settings>, row: f64| {
            settings_key_at(window, settings, CELL, [40.0, (row + 0.5) * 20.0])
        };
        assert_eq!(key(None, 1.0), None);
        assert_eq!(key(None, 2.0), Some(Key::Escape));
        let read_only = Settings::open(None, None, Overrides::default());
        let close = settings_lines(window, Some(&read_only), CELL).len();
        assert_eq!(key(Some(&read_only), close as f64), Some(Key::Escape));
    }
}
