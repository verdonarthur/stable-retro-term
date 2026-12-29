use retro_renderer::scene::{Cluster, FrameScene, Glyph, Image, NativePane, Rect, Rgb, Scene};
use retro_terminal::{CellWidth, CursorShape, GridSize, ImageStrip, Position, Snapshot, Underline};
use unicode_width::UnicodeWidthStr;

use crate::config::{Font, Rasterization};

const SELECTION: Rgb = Rgb(55, 74, 101);
const BANNER: Rgb = Rgb(120, 24, 24);

pub(crate) fn grid_size(
    [width, height]: [u32; 2],
    cell_width: u16,
    cell_height: u16,
) -> Option<GridSize> {
    let size = GridSize {
        columns: u16::try_from(width.checked_div(u32::from(cell_width))?).ok()?,
        rows: u16::try_from(height.checked_div(u32::from(cell_height))?).ok()?,
        cell_width,
        cell_height,
    };
    size.is_valid().then_some(size)
}

/// Pixel sizes at scale 1 to physical pixels.
pub(crate) fn font_metrics(scale: f64, size: f64, line_height: f64) -> (u16, u16) {
    let font = (size * scale).round().clamp(1.0, f64::from(u16::MAX)) as u16;
    let line = (line_height * scale)
        .round()
        .clamp(f64::from(font), f64::from(u16::MAX)) as u16;
    (font, line)
}

pub(crate) fn scaled_cell_width(cell_width: u16, multiplier: f32) -> u16 {
    (f64::from(cell_width) * f64::from(multiplier))
        .round()
        .max(1.0) as u16
}

pub(crate) struct FrameMetrics {
    pub window_font_size: u16,
    pub window_cell: (u16, u16),
    pub pane_cell: (u16, u16),
    pub native: Option<NativeMetrics>,
}

#[derive(Clone, Copy)]
pub(crate) struct NativeMetrics {
    pub font_size: u16,
    pub cell: (u16, u16),
}

impl FrameMetrics {
    /// How many times larger than its bitmap font a native cell is.
    pub(crate) fn native_scale(&self) -> Option<(u16, u16)> {
        let native = self.native?;
        Some((
            self.pane_cell.0 / native.cell.0,
            self.pane_cell.1 / native.cell.1,
        ))
    }

    pub(crate) fn frame(&self, snapshot: &Snapshot) -> FrameScene {
        FrameScene::new(empty(snapshot, self.window_font_size, self.window_cell.1))
    }

    pub(crate) fn add_pane(
        &self,
        frame: &mut FrameScene,
        snapshot: &Snapshot,
        origin: [u32; 2],
        cursor_visible: bool,
        overlays: Option<Overlays<'_>>,
    ) {
        if let Some(native) = self.native {
            if let Some(pane) = native_pane(snapshot, origin, native, cursor_visible, overlays) {
                frame.panes.push(pane);
            }
        } else {
            pane(
                &mut frame.chrome,
                snapshot,
                origin,
                cursor_visible,
                overlays,
            );
        }
    }
}

pub(crate) fn frame_metrics(
    scale: f64,
    font: &Font,
    native_size: Option<u16>,
    mut measure_width: impl FnMut(u16, u16) -> u16,
) -> FrameMetrics {
    let (size, line) = (font.pixels(), font.line_height());
    let (window_font_size, window_line) = font_metrics(scale, size, line);
    let window_width = measure_width(window_font_size, window_line);
    let mut pane_cell = (scaled_cell_width(window_width, font.width), window_line);
    let mut native = None;
    if let (Rasterization::Native, Some(base_size)) = (font.rasterization, native_size) {
        let (_, base_line) = font_metrics(f64::from(base_size) / size, size, line);
        let base_width = measure_width(base_size, base_line);
        let scaled_axis = |base, target| {
            let scale = (f64::from(target) / f64::from(base)).round() as u16;
            base * scale.clamp(1, u16::MAX / base)
        };
        pane_cell = (
            scaled_axis(base_width, pane_cell.0),
            scaled_axis(base_line, pane_cell.1),
        );
        native = Some(NativeMetrics {
            font_size: base_size,
            cell: (base_width, base_line),
        });
    }
    FrameMetrics {
        window_font_size,
        window_cell: (window_width, window_line),
        pane_cell,
        native,
    }
}

pub(crate) fn cell_at(x: f64, y: f64, grid: GridSize, clamp: bool) -> Option<Position> {
    let column = (x / f64::from(grid.cell_width)).floor();
    let row = (y / f64::from(grid.cell_height)).floor();
    let max_column = f64::from(grid.columns.checked_sub(1)?);
    let max_row = f64::from(grid.rows.checked_sub(1)?);
    if !clamp && !(0.0..=max_column).contains(&column) {
        return None;
    }
    if !clamp && !(0.0..=max_row).contains(&row) {
        return None;
    }
    Some(Position {
        column: column.clamp(0.0, max_column) as u16,
        row: row.clamp(0.0, max_row) as u16,
    })
}

pub(crate) fn pointer_cell(
    point: [f64; 2],
    viewport: [u32; 2],
    mode: retro_renderer::RenderMode,
    [left, top]: [u32; 2],
    grid: GridSize,
    clamp: bool,
) -> Option<Position> {
    let [x, y] = mode.source_point(point, viewport);
    cell_at(x - f64::from(left), y - f64::from(top), grid, clamp)
}

fn bounds(position: Position, grid: GridSize, [left, top]: [u32; 2]) -> Rect {
    let width = u32::from(grid.cell_width);
    let height = u32::from(grid.cell_height);
    Rect {
        x: left + u32::from(position.column) * width,
        y: top + u32::from(position.row) * height,
        width,
        height,
    }
}

/// Widens the last fill after `first` when `area` continues it in the same row and color.
fn fill_run(scene: &mut Scene, first: usize, area: Rect, color: Rgb) {
    if let Some(last) = scene.fills.get_mut(first..).and_then(<[_]>::last_mut)
        && last.color == color
        && last.bounds.y == area.y
        && last.bounds.height == area.height
        && last.bounds.x + last.bounds.width == area.x
    {
        last.bounds.width += area.width;
    } else {
        scene.fill(area, color);
    }
}

/// Draws one cell row of an image. The image keeps its size in cells when the cell size changes.
fn image_strip(scene: &mut Scene, strip: &ImageStrip, grid: GridSize, origin: [u32; 2]) {
    let ImageStrip {
        position,
        row,
        image,
    } = strip;
    let columns = image.width as f32 / f32::from(image.cell_width);
    let rows = image.height as f32 / f32::from(image.cell_height);
    let visible_columns = columns.min(f32::from(grid.columns.saturating_sub(position.column)));
    let visible_rows = (rows - f32::from(*row)).clamp(0.0, 1.0);
    let cell = bounds(*position, grid, origin);
    let area = Rect {
        width: (visible_columns * cell.width as f32).round() as u32,
        height: (visible_rows * cell.height as f32).round() as u32,
        ..cell
    };
    let uv = [
        0.0,
        f32::from(*row) / rows,
        visible_columns / columns,
        visible_rows / rows,
    ];
    let image = Image {
        id: image.id,
        size: [image.width, image.height],
        pixels: image.pixels.clone(),
    };
    scene.image(area, uv, image);
}

fn rgb(retro_terminal::Rgb(r, g, b): retro_terminal::Rgb) -> Rgb {
    Rgb(r, g, b)
}

fn snapped_cursor(snapshot: &Snapshot, visible: bool) -> Option<(Position, CursorShape)> {
    let mut position = snapshot.cursor.position.filter(|_| visible)?;
    // A live snapshot holds the full grid in row order; test snapshots can be sparse.
    let index = usize::from(position.row) * usize::from(snapshot.size.columns)
        + usize::from(position.column);
    let cell = snapshot
        .cells
        .get(index)
        .filter(|cell| cell.position == position)
        .or_else(|| snapshot.cells.iter().find(|cell| cell.position == position));
    if position.column > 0 && cell.is_some_and(|cell| cell.width == CellWidth::WideSpacer) {
        position.column -= 1;
    }
    Some((position, snapshot.cursor.shape))
}

fn empty(snapshot: &Snapshot, font_size: u16, line_height: u16) -> Scene {
    Scene::new(rgb(snapshot.background), font_size, line_height)
}

fn native_pane(
    snapshot: &Snapshot,
    origin: [u32; 2],
    metrics: NativeMetrics,
    cursor_visible: bool,
    overlays: Option<Overlays<'_>>,
) -> Option<NativePane> {
    let physical = snapshot.size;
    if !physical.is_valid() {
        return None;
    }
    let (cell_width, cell_height) = metrics.cell;
    let local = GridSize {
        cell_width,
        cell_height,
        ..physical
    };
    let grid_extent = |grid: GridSize| {
        [
            u32::from(grid.columns) * u32::from(grid.cell_width),
            u32::from(grid.rows) * u32::from(grid.cell_height),
        ]
    };
    let [width, height] = grid_extent(physical);
    let mut scene = empty(snapshot, metrics.font_size, cell_height);
    draw_pane(
        &mut scene,
        snapshot,
        local,
        [0, 0],
        cursor_visible,
        overlays,
    );
    Some(NativePane {
        scene,
        extent: grid_extent(local),
        destination: Rect {
            x: origin[0],
            y: origin[1],
            width,
            height,
        },
    })
}

#[cfg(test)]
pub(crate) fn convert(
    snapshot: &Snapshot,
    font_size: u16,
    cursor_visible: bool,
    preedit: &str,
    banner: &str,
) -> Scene {
    let mut scene = empty(snapshot, font_size, snapshot.size.cell_height);
    pane(
        &mut scene,
        snapshot,
        [0, 0],
        cursor_visible,
        Some(Overlays {
            preedit,
            banner,
            normal_cell_width: snapshot.size.cell_width,
        }),
    );
    scene
}

pub(crate) struct Overlays<'a> {
    pub preedit: &'a str,
    pub banner: &'a str,
    pub normal_cell_width: u16,
}

/// Appends one pane at `origin`. An unfocused pane draws a steady hollow cursor and no preedit.
fn pane(
    scene: &mut Scene,
    snapshot: &Snapshot,
    origin: [u32; 2],
    cursor_visible: bool,
    overlays: Option<Overlays<'_>>,
) {
    draw_pane(
        scene,
        snapshot,
        snapshot.size,
        origin,
        cursor_visible,
        overlays,
    );
}

fn draw_pane(
    scene: &mut Scene,
    snapshot: &Snapshot,
    grid: GridSize,
    origin: [u32; 2],
    cursor_visible: bool,
    overlays: Option<Overlays<'_>>,
) {
    let cursor = if overlays.is_some() {
        snapped_cursor(snapshot, cursor_visible)
    } else {
        snapped_cursor(snapshot, true).map(|(position, shape)| {
            let shape = if shape == CursorShape::Hidden {
                shape
            } else {
                CursorShape::HollowBlock
            };
            (position, shape)
        })
    };
    let pane_background = rgb(snapshot.background);
    if pane_background != scene.clear {
        let mut area = bounds(Position { column: 0, row: 0 }, grid, origin);
        area.width *= u32::from(grid.columns);
        area.height *= u32::from(grid.rows);
        scene.fill(area, pane_background);
    }

    let first_background = scene.fills.len();
    for cell in &snapshot.cells {
        let area = bounds(cell.position, grid, origin);
        let background = if cell.selected {
            SELECTION
        } else if cell.attributes.inverse {
            rgb(cell.foreground)
        } else {
            rgb(cell.background)
        };
        if background != pane_background {
            fill_run(scene, first_background, area, background);
        }
    }
    for strip in &snapshot.images {
        image_strip(scene, strip, grid, origin);
    }

    for cell in &snapshot.cells {
        if matches!(
            cell.width,
            CellWidth::WideSpacer | CellWidth::LeadingWideSpacer
        ) {
            continue;
        }
        let mut area = bounds(cell.position, grid, origin);
        if cell.width == CellWidth::Wide && cell.position.column + 1 < grid.columns {
            area.width *= 2;
        }
        let mut foreground = if cell.attributes.inverse {
            rgb(cell.background)
        } else {
            rgb(cell.foreground)
        };
        if cell.attributes.dim {
            foreground = Rgb(foreground.0 / 2, foreground.1 / 2, foreground.2 / 2);
        }
        if let Some((position, shape)) = cursor
            && position == cell.position
        {
            cursor_fill(scene, area, rgb(snapshot.cursor.color), shape);
            if shape == CursorShape::Block {
                foreground = if cell.attributes.inverse {
                    rgb(cell.foreground)
                } else {
                    rgb(cell.background)
                };
                if foreground == rgb(snapshot.cursor.color) {
                    foreground = pane_background;
                }
            }
        }
        if cell.attributes.hidden {
            continue;
        }
        if let Some(underline) = cell.attributes.underline {
            decoration(
                scene,
                area,
                cell.underline_color.map_or(foreground, rgb),
                underline,
            );
        }
        if cell.attributes.strikeout {
            scene.fill(
                Rect {
                    y: area.y + area.height / 2,
                    height: 1,
                    ..area
                },
                foreground,
            );
        }
        if cell.combining.is_empty()
            && (cell.character == ' ' || scene.box_drawing(cell.character, area, foreground))
        {
            continue;
        }
        let text = std::iter::once(cell.character)
            .chain(cell.combining.iter().copied())
            .collect();
        scene.glyphs.push(Glyph {
            bounds: area,
            color: foreground,
            cluster: Cluster {
                text,
                bold: cell.attributes.bold,
                italic: cell.attributes.italic,
            },
        });
    }

    let Some(Overlays {
        preedit,
        banner,
        normal_cell_width,
    }) = overlays
    else {
        return;
    };
    if let Some(position) = snapshot.cursor.position
        && !preedit.is_empty()
        && position.column < grid.columns
    {
        let mut area = bounds(position, grid, origin);
        let remaining = grid.columns - position.column;
        let available = area.width * u32::from(remaining);
        area.width = preedit
            .width()
            .max(1)
            .saturating_mul(usize::from(normal_cell_width))
            .min(available as usize) as u32;
        overlay(scene, area, SELECTION, preedit);
    }
    if !banner.is_empty() && grid.rows > 0 {
        let mut area = bounds(
            Position {
                column: 0,
                row: grid.rows - 1,
            },
            grid,
            origin,
        );
        area.width *= u32::from(grid.columns);
        overlay(scene, area, BANNER, banner);
    }
}

/// Covers `area` with one fill and one glyph cluster that replaces the glyphs below it.
fn overlay(scene: &mut Scene, area: Rect, background: Rgb, text: &str) {
    scene.glyphs.retain(|glyph| {
        glyph.bounds.y != area.y
            || glyph.bounds.x + glyph.bounds.width <= area.x
            || glyph.bounds.x >= area.x + area.width
    });
    scene.fill(area, background);
    scene.glyphs.push(Glyph {
        bounds: area,
        color: Rgb(255, 255, 255),
        cluster: Cluster {
            text: text.into(),
            bold: false,
            italic: false,
        },
    });
}

fn cursor_fill(scene: &mut Scene, area: Rect, color: Rgb, shape: CursorShape) {
    let bottom = area.y + area.height - 1;
    let right = area.x + area.width - 1;
    match shape {
        CursorShape::Block => scene.fill(area, color),
        CursorShape::Beam => scene.fill(Rect { width: 1, ..area }, color),
        CursorShape::Underline => scene.fill(
            Rect {
                y: bottom,
                height: 1,
                ..area
            },
            color,
        ),
        CursorShape::HollowBlock => {
            scene.fill(Rect { height: 1, ..area }, color);
            scene.fill(
                Rect {
                    y: bottom,
                    height: 1,
                    ..area
                },
                color,
            );
            scene.fill(Rect { width: 1, ..area }, color);
            scene.fill(
                Rect {
                    x: right,
                    width: 1,
                    ..area
                },
                color,
            );
        }
        CursorShape::Hidden => {}
    }
}

fn decoration(scene: &mut Scene, area: Rect, color: Rgb, underline: Underline) {
    let y = area.y + area.height - 1;
    match underline {
        Underline::Single | Underline::Double => {
            scene.fill(
                Rect {
                    y,
                    height: 1,
                    ..area
                },
                color,
            );
            if underline == Underline::Double && area.height >= 3 {
                scene.fill(
                    Rect {
                        y: y - 2,
                        height: 1,
                        ..area
                    },
                    color,
                );
            }
        }
        Underline::Dotted | Underline::Dashed | Underline::Curly => {
            let mark = if underline == Underline::Dashed { 3 } else { 1 };
            for x in area.x..area.x + area.width {
                let phase = x % (mark + 1);
                if underline == Underline::Curly || phase < mark {
                    let rise =
                        u32::from(underline == Underline::Curly && x % 4 < 2 && area.height > 1);
                    scene.fill(
                        Rect {
                            x,
                            y: y - rise,
                            width: 1,
                            height: 1,
                        },
                        color,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use retro_terminal::{Cell, CellAttributes, Cursor};

    use super::*;

    #[test]
    fn native_metrics_round_each_axis_and_keep_window_metrics() {
        let mut font = crate::config::Config::default().font;
        let measure = |size: u16, _| size.div_ceil(2);
        let smooth = frame_metrics(1.25, &font, Some(8), measure);
        assert_eq!(smooth.window_font_size, 18);
        assert_eq!(smooth.window_cell, (9, 24));
        assert_eq!(smooth.pane_cell, smooth.window_cell);
        assert!(smooth.native.is_none());

        font.rasterization = Rasterization::Native;
        let native = frame_metrics(1.25, &font, Some(8), measure);
        let base = native.native.unwrap();
        assert_eq!((base.font_size, base.cell), (8, (4, 11)));
        assert_eq!(native.window_cell, smooth.window_cell);
        assert_eq!(native.pane_cell, (8, 22));

        font.width = 1.1;
        let wide = frame_metrics(1.25, &font, Some(8), measure);
        assert_eq!(wide.pane_cell, (12, 22));
        assert_eq!(wide.window_cell, smooth.window_cell);
        assert_eq!(
            frame_metrics(0.25, &font, Some(8), measure).pane_cell,
            base.cell
        );
        let fallback = frame_metrics(1.25, &font, None, measure);
        assert_eq!(fallback.pane_cell, (10, 24));
        assert!(fallback.native.is_none());
    }

    #[test]
    fn terminal_cell_width_rounds_to_at_least_one_pixel() {
        assert_eq!(scaled_cell_width(9, 1.0), 9);
        assert_eq!(scaled_cell_width(10, 1.25), 13);
        assert_eq!(scaled_cell_width(9, 0.5), 5);
        assert_eq!(scaled_cell_width(0, 0.5), 1);
    }

    #[test]
    fn physical_grid_and_selection_use_the_same_cells() {
        assert_eq!(font_metrics(1.5, 14.0, 19.0), (21, 29));
        assert_eq!(font_metrics(2.0, 20.0, 24.0), (40, 48));
        assert!(grid_size([11, 20], 8, 20).is_none());
        assert!(grid_size([80_000, 20], 8, 20).is_none());
        let grid = grid_size([85, 61], 8, 20).unwrap();
        assert_eq!((grid.columns, grid.rows), (10, 3));
        assert_eq!(
            cell_at(17.0, 40.0, grid, false),
            Some(Position { column: 2, row: 2 })
        );
        assert_eq!(cell_at(81.0, -1.0, grid, false), None);
        assert_eq!(
            cell_at(81.0, -1.0, grid, true),
            Some(Position { column: 9, row: 0 })
        );
    }

    #[test]
    fn distorted_selection_maps_edges_and_preserves_padding() {
        use retro_renderer::RenderMode;

        let size = [85, 61];
        let grid = grid_size(size, 8, 20).unwrap();
        let crt = RenderMode::StaticCrt;
        let last_cell = Some(Position { column: 9, row: 2 });
        let last_cell_pixel = crt.display_point([79.0, 59.0], size);
        assert_eq!(
            pointer_cell(last_cell_pixel, size, crt, [0, 0], grid, false),
            last_cell
        );
        let padding = crt.display_point([82.0, 60.5], size);
        assert_eq!(pointer_cell(padding, size, crt, [0, 0], grid, false), None);
        assert_eq!(
            pointer_cell(padding, size, crt, [0, 0], grid, true),
            last_cell
        );
        assert_eq!(
            pointer_cell([0.0, 0.0], size, crt, [0, 0], grid, false),
            None
        );
        assert_eq!(
            pointer_cell([0.0, 0.0], size, RenderMode::Plain, [0, 0], grid, false),
            Some(Position { column: 0, row: 0 })
        );
    }

    #[test]
    fn wide_wrap_spacer_and_combining_mark_keep_fixed_positions() {
        let grid = grid_size([32, 40], 8, 20).unwrap();
        let cell = |row, column, width, character, combining: &[char]| Cell {
            position: Position { row, column },
            character,
            combining: combining.into(),
            foreground: retro_terminal::Rgb(220, 220, 220),
            background: retro_terminal::Rgb(8, 8, 8),
            underline_color: None,
            width,
            attributes: CellAttributes {
                bold: false,
                dim: false,
                italic: false,
                inverse: false,
                hidden: false,
                strikeout: false,
                wrapped: false,
                underline: None,
            },
            selected: false,
        };
        let snapshot = Snapshot {
            size: grid,
            background: retro_terminal::Rgb(8, 8, 8),
            cells: vec![
                cell(0, 3, CellWidth::LeadingWideSpacer, ' ', &[]),
                cell(1, 0, CellWidth::Wide, '界', &[]),
                cell(1, 1, CellWidth::WideSpacer, ' ', &[]),
                cell(1, 2, CellWidth::Single, 'a', &['\u{301}']),
            ],
            cursor: Cursor {
                position: None,
                shape: CursorShape::Hidden,
                blinking: false,
                color: retro_terminal::Rgb(255, 255, 255),
            },
            images: Vec::new(),
            display_offset: 0,
            alternate_screen: false,
            bracketed_paste: false,
        };
        let scene = convert(&snapshot, 14, true, "", "");
        assert_eq!(scene.glyphs.len(), 2);
        assert_eq!(
            scene.glyphs[0].bounds,
            Rect {
                x: 0,
                y: 20,
                width: 16,
                height: 20
            }
        );
        assert_eq!(scene.glyphs[1].bounds.x, 16);
        assert_eq!(scene.glyphs[1].cluster.text, "a\u{301}");

        let native = native_pane(
            &snapshot,
            [13, 21],
            NativeMetrics {
                font_size: 8,
                cell: (4, 10),
            },
            true,
            None,
        )
        .unwrap();
        assert_eq!(
            native.scene.glyphs[0].bounds,
            Rect {
                x: 0,
                y: 10,
                width: 8,
                height: 10
            }
        );
        assert_eq!(native.scene.glyphs[1].bounds.x, 8);
        assert_eq!(native.scene.glyphs[1].cluster.text, "a\u{301}");
    }

    #[test]
    fn long_combining_sequence_keeps_all_scalars() {
        let mut snapshot = sample(retro_terminal::Rgb(8, 8, 8), CursorShape::Hidden);
        snapshot.cells[0].character = '界';
        snapshot.cells[0].combining = Box::new(['\u{301}'; 12]);

        let scene = convert(&snapshot, 14, true, "", "");

        assert_eq!(
            scene.glyphs[0].cluster.text,
            format!("界{}", "\u{301}".repeat(12))
        );
    }

    #[test]
    fn banner_covers_the_last_row_within_the_grid() {
        for columns in [1, 10] {
            let grid = GridSize {
                columns,
                rows: 3,
                cell_width: 8,
                cell_height: 20,
            };
            let snapshot = Snapshot {
                size: grid,
                background: retro_terminal::Rgb(8, 8, 8),
                cells: Vec::new(),
                cursor: Cursor {
                    position: None,
                    shape: CursorShape::Hidden,
                    blinking: false,
                    color: retro_terminal::Rgb(255, 255, 255),
                },
                images: Vec::new(),
                display_offset: 0,
                alternate_screen: false,
                bracketed_paste: false,
            };
            let scene = convert(&snapshot, 14, true, "", "config error: a long message");
            let expected = Rect {
                x: 0,
                y: 40,
                width: 8 * u32::from(columns),
                height: 20,
            };
            assert_eq!(scene.glyphs.len(), 1);
            assert_eq!(scene.glyphs[0].bounds, expected);
            assert_eq!(scene.fills.last().map(|fill| fill.bounds), Some(expected));
        }
    }

    fn sample(background: retro_terminal::Rgb, shape: CursorShape) -> Snapshot {
        let grid = GridSize {
            columns: 4,
            rows: 2,
            cell_width: 8,
            cell_height: 20,
        };
        let cell = |column, character, selected| Cell {
            position: Position { row: 0, column },
            character,
            combining: Box::default(),
            foreground: retro_terminal::Rgb(220, 220, 220),
            background,
            underline_color: None,
            width: CellWidth::Single,
            attributes: CellAttributes {
                bold: false,
                dim: false,
                italic: false,
                inverse: false,
                hidden: false,
                strikeout: false,
                wrapped: false,
                underline: None,
            },
            selected,
        };
        Snapshot {
            size: grid,
            background,
            cells: vec![cell(0, 'a', false), cell(1, 'b', true), cell(2, ' ', false)],
            cursor: Cursor {
                position: Some(Position { row: 0, column: 2 }),
                shape,
                blinking: true,
                color: retro_terminal::Rgb(255, 255, 255),
            },
            images: Vec::new(),
            display_offset: 0,
            alternate_screen: false,
            bracketed_paste: false,
        }
    }

    #[test]
    fn native_split_panes_use_local_content_and_window_chrome() {
        let metrics = FrameMetrics {
            window_font_size: 14,
            window_cell: (7, 19),
            pane_cell: (8, 20),
            native: Some(NativeMetrics {
                font_size: 8,
                cell: (4, 10),
            }),
        };
        let left = sample(retro_terminal::Rgb(8, 8, 8), CursorShape::Block);
        let right = sample(retro_terminal::Rgb(18, 18, 18), CursorShape::Block);
        let mut frame = metrics.frame(&left);
        metrics.add_pane(
            &mut frame,
            &left,
            [0, 19],
            true,
            Some(Overlays {
                preedit: "に",
                banner: "error",
                normal_cell_width: 4,
            }),
        );
        metrics.add_pane(&mut frame, &right, [35, 19], true, None);
        assert_eq!((frame.chrome.font_size, frame.chrome.line_height), (14, 19));
        assert!(frame.chrome.glyphs.is_empty() && frame.chrome.fills.is_empty());
        let [left, right] = frame.panes.as_slice() else {
            panic!("expected two panes")
        };
        assert_eq!(left.extent, [16, 20]);
        assert_eq!(
            left.destination,
            Rect {
                x: 0,
                y: 19,
                width: 32,
                height: 40
            }
        );
        assert_eq!(
            right.destination,
            Rect {
                x: 35,
                ..left.destination
            }
        );
        assert_eq!(left.scene.clear, Rgb(8, 8, 8));
        assert_eq!(right.scene.clear, Rgb(18, 18, 18));
        assert!(
            left.scene
                .fills
                .iter()
                .any(|fill| fill.color == Rgb(255, 255, 255)
                    && fill.bounds
                        == Rect {
                            x: 8,
                            y: 0,
                            width: 4,
                            height: 10
                        })
        );
        let preedit = left
            .scene
            .glyphs
            .iter()
            .find(|glyph| glyph.cluster.text == "に")
            .unwrap();
        assert_eq!(
            preedit.bounds,
            Rect {
                x: 8,
                y: 0,
                width: 8,
                height: 10
            }
        );
        assert_eq!(left.scene.glyphs.last().unwrap().bounds.y, 10);
    }

    #[test]
    fn single_pane_scene_equals_convert() {
        let snapshot = sample(retro_terminal::Rgb(8, 8, 8), CursorShape::Block);
        let base = convert(&snapshot, 14, true, "に", "config error");
        let mut window = empty(&snapshot, 14, snapshot.size.cell_height);
        pane(
            &mut window,
            &snapshot,
            [0, 0],
            true,
            Some(Overlays {
                preedit: "に",
                banner: "config error",
                normal_cell_width: snapshot.size.cell_width,
            }),
        );
        assert_eq!(window.clear, base.clear);
        assert_eq!(
            (window.font_size, window.line_height),
            (base.font_size, base.line_height)
        );
        assert_eq!(format!("{:?}", window.fills), format!("{:?}", base.fills));
        assert_eq!(format!("{:?}", window.glyphs), format!("{:?}", base.glyphs));
        let whole_grid = Rect {
            x: 0,
            y: 0,
            width: 32,
            height: 40,
        };
        assert!(window.fills.iter().all(|fill| fill.bounds != whole_grid));
    }

    #[test]
    fn pane_origin_offsets_fills_and_glyphs() {
        let snapshot = sample(retro_terminal::Rgb(8, 8, 8), CursorShape::Block);
        let base = convert(&snapshot, 14, true, "", "");
        let mut moved = empty(&snapshot, 14, snapshot.size.cell_height);
        pane(
            &mut moved,
            &snapshot,
            [100, 40],
            true,
            Some(Overlays {
                preedit: "",
                banner: "",
                normal_cell_width: snapshot.size.cell_width,
            }),
        );
        let shift = |rect: Rect| Rect {
            x: rect.x + 100,
            y: rect.y + 40,
            ..rect
        };
        let fills: Vec<_> = base.fills.iter().map(|fill| shift(fill.bounds)).collect();
        let moved_fills: Vec<_> = moved.fills.iter().map(|fill| fill.bounds).collect();
        assert_eq!(moved_fills, fills);
        let glyphs: Vec<_> = base
            .glyphs
            .iter()
            .map(|glyph| shift(glyph.bounds))
            .collect();
        let moved_glyphs: Vec<_> = moved.glyphs.iter().map(|glyph| glyph.bounds).collect();
        assert_eq!(moved_glyphs, glyphs);

        let mut other = Scene::new(Rgb(0, 0, 0), 14, 20);
        pane(
            &mut other,
            &snapshot,
            [100, 40],
            true,
            Some(Overlays {
                preedit: "",
                banner: "",
                normal_cell_width: snapshot.size.cell_width,
            }),
        );
        assert_eq!(
            other.fills[0].bounds,
            Rect {
                x: 100,
                y: 40,
                width: 32,
                height: 40
            }
        );
        assert_eq!(other.fills[0].color, Rgb(8, 8, 8));
    }

    #[test]
    fn cursor_on_a_wide_spacer_snaps_to_the_wide_cell() {
        let mut snapshot = sample(retro_terminal::Rgb(8, 8, 8), CursorShape::Block);
        snapshot.cells[1].width = CellWidth::WideSpacer;
        let at = |column| Some(Position { row: 0, column });
        snapshot.cursor.position = at(1);
        let snapped = |snapshot: &Snapshot| snapped_cursor(snapshot, true).map(|(at, _)| at);
        assert_eq!(snapped(&snapshot), at(0));
        snapshot.cells.remove(0);
        assert_eq!(snapped(&snapshot), at(0), "sparse snapshot");
        snapshot.cursor.position = at(2);
        assert_eq!(snapped(&snapshot), at(2));
    }

    #[test]
    fn adjacent_backgrounds_in_a_row_share_one_fill() {
        let mut snapshot = sample(retro_terminal::Rgb(8, 8, 8), CursorShape::Hidden);
        snapshot.cells[0].selected = true;
        snapshot.cells[2].background = retro_terminal::Rgb(200, 0, 0);
        let mut next_row = snapshot.cells[1].clone();
        next_row.position = Position { row: 1, column: 0 };
        snapshot.cells.push(next_row);
        let mut scene = empty(&snapshot, 14, snapshot.size.cell_height);
        pane(&mut scene, &snapshot, [0, 0], true, None);
        let fills: Vec<_> = scene
            .fills
            .iter()
            .map(|fill| (fill.bounds, fill.color))
            .collect();
        let rect = |x, y, width| Rect {
            x,
            y,
            width,
            height: 20,
        };
        assert_eq!(
            fills,
            [
                (rect(0, 0, 16), SELECTION),
                (rect(16, 0, 8), Rgb(200, 0, 0)),
                (rect(0, 20, 8), SELECTION),
            ]
        );
    }

    #[test]
    fn image_strips_follow_the_grid_and_clip_at_the_pane() {
        let mut snapshot = sample(retro_terminal::Rgb(8, 8, 8), CursorShape::Block);
        // 2.5 by 1.25 cells.
        let image = std::sync::Arc::new(retro_terminal::Image {
            id: 7,
            width: 20,
            height: 25,
            cell_width: 8,
            cell_height: 20,
            pixels: vec![0; 20 * 25 * 4].into(),
        });
        let strip = |column, row| ImageStrip {
            position: Position { row, column },
            row,
            image: image.clone(),
        };
        snapshot.images = vec![strip(0, 0), strip(0, 1), strip(2, 0)];
        let local = GridSize {
            cell_width: 4,
            cell_height: 10,
            ..snapshot.size
        };
        let quads = |grid, origin| {
            let mut scene = empty(&snapshot, 14, 20);
            draw_pane(&mut scene, &snapshot, grid, origin, true, None);
            let quads = scene.images.iter().map(|quad| (quad.bounds, quad.uv));
            quads.collect::<Vec<_>>()
        };
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        assert_eq!(
            quads(snapshot.size, [100, 40]),
            [
                (rect(100, 40, 20, 20), [0.0, 0.0, 1.0, 0.8]),
                (rect(100, 60, 20, 5), [0.0, 0.8, 1.0, 0.2]),
                (rect(116, 40, 16, 20), [0.0, 0.0, 0.8, 0.8]),
            ]
        );
        let native: Vec<_> = quads(local, [0, 0])
            .into_iter()
            .map(|quad| quad.0)
            .collect();
        assert_eq!(
            native,
            [rect(0, 0, 10, 10), rect(0, 10, 10, 3), rect(8, 0, 8, 10)]
        );
    }

    #[test]
    fn unfocused_pane_draws_a_hollow_cursor_and_no_preedit() {
        let snapshot = sample(retro_terminal::Rgb(8, 8, 8), CursorShape::Block);
        let mut scene = empty(&snapshot, 14, snapshot.size.cell_height);
        pane(&mut scene, &snapshot, [0, 0], false, None);
        let cursor = Rect {
            x: 16,
            y: 0,
            width: 8,
            height: 20,
        };
        let edges = scene
            .fills
            .iter()
            .filter(|fill| fill.color == Rgb(255, 255, 255))
            .count();
        assert_eq!(edges, 4, "hollow block draws four edges, ignoring blink");
        assert!(scene.fills.iter().all(|fill| fill.bounds != cursor));
        assert!(scene.glyphs.iter().all(|glyph| glyph.cluster.text != "に"));

        let hidden = sample(retro_terminal::Rgb(8, 8, 8), CursorShape::Hidden);
        let mut scene = empty(&hidden, 14, hidden.size.cell_height);
        pane(&mut scene, &hidden, [0, 0], true, None);
        assert!(
            scene
                .fills
                .iter()
                .all(|fill| fill.color != Rgb(255, 255, 255))
        );
    }
}
