use std::sync::Arc;

use crate::graphics::Image;

/// Grid dimensions in cells and cell dimensions in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub rows: u16,
    pub columns: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

/// Zero-based position in the visible viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub row: u16,
    pub column: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// The colors that a program gets when it does not set its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    /// The 8 normal colors, then the 8 bright colors.
    pub ansi: [Rgb; 16],
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            foreground: Rgb(0xd8, 0xd8, 0xd8),
            background: Rgb(0x18, 0x18, 0x18),
            cursor: Rgb(0xd8, 0xd8, 0xd8),
            ansi: [
                Rgb(0x18, 0x18, 0x18),
                Rgb(0xac, 0x42, 0x42),
                Rgb(0x90, 0xa9, 0x59),
                Rgb(0xf4, 0xbf, 0x75),
                Rgb(0x6a, 0x9f, 0xb5),
                Rgb(0xaa, 0x75, 0x9f),
                Rgb(0x75, 0xb5, 0xaa),
                Rgb(0xd8, 0xd8, 0xd8),
                Rgb(0x6b, 0x6b, 0x6b),
                Rgb(0xc5, 0x55, 0x55),
                Rgb(0xaa, 0xc4, 0x74),
                Rgb(0xfe, 0xca, 0x88),
                Rgb(0x82, 0xb8, 0xc8),
                Rgb(0xc2, 0x8c, 0xb8),
                Rgb(0x93, 0xd3, 0xc3),
                Rgb(0xf8, 0xf8, 0xf8),
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellWidth {
    Single,
    Wide,
    WideSpacer,
    LeadingWideSpacer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Underline {
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellAttributes {
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub inverse: bool,
    pub hidden: bool,
    pub strikeout: bool,
    pub wrapped: bool,
    pub underline: Option<Underline>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub position: Position,
    pub character: char,
    pub combining: Box<[char]>,
    pub foreground: Rgb,
    pub background: Rgb,
    pub underline_color: Option<Rgb>,
    pub width: CellWidth,
    pub attributes: CellAttributes,
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    HollowBlock,
    Underline,
    Beam,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// Absent when the viewport is scrolled past the cursor.
    pub position: Option<Position>,
    pub shape: CursorShape,
    pub blinking: bool,
    pub color: Rgb,
}

/// One cell row of an image. `position` is the first cell that the row covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageStrip {
    pub position: Position,
    pub row: u16,
    pub image: Arc<Image>,
}

/// A point-in-time copy of the visible cells in row order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub size: GridSize,
    pub background: Rgb,
    pub cells: Vec<Cell>,
    pub images: Vec<ImageStrip>,
    pub cursor: Cursor,
    /// Number of lines between the live screen and the current viewport.
    pub display_offset: usize,
    pub alternate_screen: bool,
    pub bracketed_paste: bool,
}
