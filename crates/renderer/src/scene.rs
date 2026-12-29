//! Physical-pixel scene data supplied by the app.

use std::sync::{Arc, LazyLock};

use smol_str::SmolStr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

static LINEAR: LazyLock<[f32; 256]> =
    LazyLock::new(|| std::array::from_fn(|channel| srgb_to_linear(channel as u8)));

fn srgb_to_linear(channel: u8) -> f32 {
    let value = f32::from(channel) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

impl Rgb {
    pub(crate) fn linear(self) -> [f32; 3] {
        [self.0, self.1, self.2].map(|channel| LINEAR[usize::from(channel)])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Cluster {
    pub text: SmolStr,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug)]
pub struct Glyph {
    pub bounds: Rect,
    pub cluster: Cluster,
    pub color: Rgb,
}

#[derive(Clone, Copy, Debug)]
pub struct Fill {
    pub bounds: Rect,
    pub color: Rgb,
}

/// Straight-alpha sRGB pixels, four bytes each. `id` must identify the pixels.
#[derive(Clone, Debug)]
pub struct Image {
    pub id: u64,
    pub size: [u32; 2],
    pub pixels: Arc<[u8]>,
}

/// A part of an image. It covers the fills that the scene had before it, and later fills cover it.
#[derive(Clone, Debug)]
pub struct ImageQuad {
    pub bounds: Rect,
    /// Left, top, width, and height as fractions of the image.
    pub uv: [f32; 4],
    pub image: Image,
    fills_below: usize,
}

pub struct Scene {
    pub clear: Rgb,
    pub font_size: u16,
    pub line_height: u16,
    pub fills: Vec<Fill>,
    pub images: Vec<ImageQuad>,
    pub glyphs: Vec<Glyph>,
}

pub struct NativePane {
    pub scene: Scene,
    pub extent: [u32; 2],
    pub destination: Rect,
}

pub struct FrameScene {
    pub chrome: Scene,
    pub panes: Vec<NativePane>,
}

impl FrameScene {
    pub fn new(chrome: Scene) -> Self {
        Self {
            chrome,
            panes: Vec::new(),
        }
    }
}

impl Scene {
    pub fn new(clear: Rgb, font_size: u16, line_height: u16) -> Self {
        Self {
            clear,
            font_size,
            line_height,
            fills: vec![],
            images: vec![],
            glyphs: vec![],
        }
    }

    pub fn fill(&mut self, bounds: Rect, color: Rgb) {
        if bounds.width > 0 && bounds.height > 0 {
            self.fills.push(Fill { bounds, color });
        }
    }

    pub fn image(&mut self, bounds: Rect, uv: [f32; 4], image: Image) {
        if bounds.width > 0 && bounds.height > 0 {
            self.images.push(ImageQuad {
                bounds,
                uv,
                image,
                fills_below: self.fills.len(),
            });
        }
    }

    /// Images from `first` on that show the same picture on the same fills, with the number of
    /// fills below them.
    pub(crate) fn image_run(&self, first: usize) -> Option<(&[ImageQuad], usize)> {
        let start = self.images.get(first)?;
        let same = |quad: &&ImageQuad| {
            quad.image.id == start.image.id && quad.fills_below == start.fills_below
        };
        let count = self.images[first..].iter().take_while(same).count();
        Some((&self.images[first..first + count], start.fills_below))
    }

    /// Draw the common light box junctions to the edges of the cell.
    pub fn box_drawing(&mut self, character: char, bounds: Rect, color: Rgb) -> bool {
        let (left, right, up, down) = match character {
            '─' => (true, true, false, false),
            '│' => (false, false, true, true),
            '┌' => (false, true, false, true),
            '┐' => (true, false, false, true),
            '└' => (false, true, true, false),
            '┘' => (true, false, true, false),
            '├' => (false, true, true, true),
            '┤' => (true, false, true, true),
            '┬' => (true, true, false, true),
            '┴' => (true, true, true, false),
            '┼' => (true, true, true, true),
            _ => return false,
        };
        let Rect {
            x,
            y,
            width,
            height,
        } = bounds;
        let middle_x = width / 2;
        let middle_y = height / 2;
        let stroke = (width / 10).max(1);
        if left || right {
            let start = if left { 0 } else { middle_x };
            let end = if right {
                width
            } else {
                (middle_x + stroke).min(width)
            };
            self.fill(
                Rect {
                    x: x + start,
                    y: y + middle_y,
                    width: end - start,
                    height: stroke.min(height - middle_y),
                },
                color,
            );
        }
        if up || down {
            let start = if up { 0 } else { middle_y };
            let end = if down {
                height
            } else {
                (middle_y + stroke).min(height)
            };
            self.fill(
                Rect {
                    x: x + middle_x,
                    y: y + start,
                    width: stroke.min(width - middle_x),
                    height: end - start,
                },
                color,
            );
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Rgb, srgb_to_linear};

    #[test]
    fn linear_table_matches_the_srgb_formula() {
        for channel in 0..=u8::MAX {
            let expected = srgb_to_linear(channel);
            assert_eq!(Rgb(channel, channel, channel).linear(), [expected; 3]);
        }
    }
}
