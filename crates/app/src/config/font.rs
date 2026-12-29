//! The `[font]` section: sizes, limits, and the temporary zoom.

use serde::{Deserialize, Serialize};

/// Points. 4.5 to 54 points are 6 to 72 pixels at scale 1.
pub const FONT_SIZE: std::ops::RangeInclusive<f32> = 4.5..=54.0;
pub(super) const FONT_WIDTH: std::ops::RangeInclusive<f32> = 0.5..=2.0;
/// Pixels per point at scale 1, as in Alacritty (96 DPI).
const PIXELS_PER_POINT: f64 = 96.0 / 72.0;

/// Font settings, including retro-term's terminal cell width multiplier.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Font {
    pub normal: FontFace,
    /// Points.
    pub size: f32,
    #[serde(default = "default_font_width")]
    pub width: f32,
    #[serde(default)]
    pub rasterization: Rasterization,
    pub offset: FontOffset,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rasterization {
    #[default]
    Smooth,
    Native,
}

pub(super) fn default_font_width() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontFace {
    /// Empty selects the system monospace family.
    pub family: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontOffset {
    /// Extra pixels between lines at scale 1. Can be negative.
    pub y: i16,
}

impl Font {
    /// Font size in pixels at scale 1.
    pub fn pixels(&self) -> f64 {
        f64::from(self.size) * PIXELS_PER_POINT
    }

    /// Line height in pixels at scale 1: 1.25 times the font size, plus `offset.y`.
    pub fn line_height(&self) -> f64 {
        self.natural_line_height() + f64::from(self.offset.y)
    }

    /// The `offset.y` values that keep the line height from the font size to twice it.
    /// The font after a temporary zoom, inside the limits of a configured font.
    pub(crate) fn zoomed(&self, points: f32) -> Self {
        let mut font = self.clone();
        font.size = (self.size + points).clamp(*FONT_SIZE.start(), *FONT_SIZE.end());
        let offsets = font.offset_range();
        font.offset.y = font.offset.y.clamp(*offsets.start(), *offsets.end());
        font
    }

    /// The next zoom after `zoom`. It does not go past the size limits.
    pub(crate) fn next_zoom(&self, zoom: f32, points: f32) -> f32 {
        let size = self.zoomed(zoom).size + points;
        size.clamp(*FONT_SIZE.start(), *FONT_SIZE.end()) - self.size
    }

    /// The zoom one step from `zoom`. A native font has a `scale` and grows in whole multiples,
    /// so the step goes on to the next scale. Without a larger or smaller size, `zoom` stays.
    pub(crate) fn zoom_target<S: PartialEq>(
        &self,
        zoom: f32,
        points: f32,
        mut scale: impl FnMut(f32) -> Option<S>,
    ) -> f32 {
        let current = scale(zoom);
        let mut target = zoom;
        loop {
            let next = self.next_zoom(target, points);
            if next == target {
                return zoom;
            }
            target = next;
            let reached = scale(target);
            if reached.is_none() || reached != current {
                return target;
            }
        }
    }

    pub fn offset_range(&self) -> std::ops::RangeInclusive<i16> {
        let (pixels, natural) = (self.pixels(), self.natural_line_height());
        let offset = |value: f64| value.clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16;
        offset((pixels - natural).ceil())..=offset((2.0 * pixels - natural).floor())
    }

    fn natural_line_height(&self) -> f64 {
        (self.pixels() * 1.25).round()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn zoom_stays_in_the_font_limits_and_steps_back_at_once() {
        let mut font = Config::default().font;
        font.size = 10.5;
        font.offset.y = -3;
        assert_eq!(font.zoomed(0.0), font);
        assert_eq!(font.next_zoom(0.0, 1.0), 1.0);
        for (points, limit) in [(1.0, *FONT_SIZE.end()), (-1.0, *FONT_SIZE.start())] {
            let mut zoom = 0.0;
            for _ in 0..100 {
                zoom = font.next_zoom(zoom, points);
                let zoomed = font.zoomed(zoom);
                assert!(zoomed.offset_range().contains(&zoomed.offset.y));
            }
            assert_eq!(font.zoomed(zoom).size, limit);
            assert_eq!(font.next_zoom(zoom, points), zoom);
            assert_eq!(
                font.zoomed(font.next_zoom(zoom, -points)).size,
                limit - points
            );
        }
        font.size = 10.0;
        assert_eq!(font.zoom_target(0.0, 1.0, |_| None::<u8>), 1.0);
        // Native scales: 1 below 20 points, 2 below 40 points, then 3.
        let scale = |zoom| Some(1 + ((10.0 + zoom) / 20.0) as u8);
        assert_eq!(font.zoom_target(0.0, 1.0, scale), 10.0);
        assert_eq!(font.zoom_target(10.0, -1.0, scale), 9.0);
        assert_eq!(font.zoom_target(0.0, -1.0, scale), 0.0);
        assert_eq!(font.zoom_target(30.0, 1.0, scale), 30.0);

        // A larger configured size leaves the old zoom past the limit.
        font.size = 54.0;
        assert_eq!(font.next_zoom(10.0, -1.0), -1.0);
    }
}
