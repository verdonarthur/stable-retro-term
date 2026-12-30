//! The optional keys of each section, as one file sets them, and how they replace resolved values.

use serde::Deserialize;
use serde::de::IgnoredAny;

use super::{
    AnsiColors, Color, Colors, Effects, Font, Rasterization, Shell, TabPosition, Tabs, Terminal,
};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectsLayer {
    pub crt: Option<bool>,
    #[serde(default)]
    pub levels: std::collections::BTreeMap<String, u8>,
    #[serde(default, rename = "animation")]
    _animation: IgnoredAny,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontLayer {
    #[serde(default)]
    pub normal: FontFaceLayer,
    pub size: Option<f32>,
    pub width: Option<f32>,
    pub rasterization: Option<Rasterization>,
    #[serde(default)]
    pub offset: FontOffsetLayer,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontFaceLayer {
    pub family: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontOffsetLayer {
    pub y: Option<i16>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorsLayer {
    #[serde(default)]
    pub primary: PrimaryColorsLayer,
    #[serde(default)]
    pub cursor: CursorColorsLayer,
    #[serde(default)]
    pub normal: AnsiColorsLayer,
    #[serde(default)]
    pub bright: AnsiColorsLayer,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrimaryColorsLayer {
    pub foreground: Option<Color>,
    pub background: Option<Color>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CursorColorsLayer {
    pub cursor: Option<Color>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnsiColorsLayer {
    pub black: Option<Color>,
    pub red: Option<Color>,
    pub green: Option<Color>,
    pub yellow: Option<Color>,
    pub blue: Option<Color>,
    pub magenta: Option<Color>,
    pub cyan: Option<Color>,
    pub white: Option<Color>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalLayer {
    pub scrollback_lines: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShellLayer {
    pub program: Option<String>,
    pub args: Option<Vec<String>>,
    pub working_directory: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabsLayer {
    pub position: Option<TabPosition>,
    pub height: Option<u16>,
    pub width: Option<u16>,
    pub padding: Option<u16>,
    pub border: Option<bool>,
    pub always_show: Option<bool>,
    pub label: Option<String>,
    #[serde(default)]
    pub colors: TabColorsLayer,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabColorsLayer {
    pub background: Option<Color>,
    pub foreground: Option<Color>,
    pub active_background: Option<Color>,
    pub active_foreground: Option<Color>,
    pub border: Option<Color>,
    pub running: Option<Color>,
}

fn set<T>(target: &mut T, value: Option<T>) {
    if let Some(value) = value {
        *target = value;
    }
}

impl AnsiColorsLayer {
    pub(super) fn apply(self, colors: &mut AnsiColors) {
        for (target, value) in [
            (&mut colors.black, self.black),
            (&mut colors.red, self.red),
            (&mut colors.green, self.green),
            (&mut colors.yellow, self.yellow),
            (&mut colors.blue, self.blue),
            (&mut colors.magenta, self.magenta),
            (&mut colors.cyan, self.cyan),
            (&mut colors.white, self.white),
        ] {
            if let Some(value) = value {
                *target = value;
            }
        }
    }
}

impl EffectsLayer {
    pub(super) fn apply(self, effects: &mut Effects) {
        set(&mut effects.crt, self.crt);
        effects.levels.extend(self.levels);
    }
}

impl FontLayer {
    pub(super) fn apply(self, font: &mut Font) {
        set(&mut font.normal.family, self.normal.family);
        set(&mut font.size, self.size);
        set(&mut font.width, self.width);
        set(&mut font.rasterization, self.rasterization);
        set(&mut font.offset.y, self.offset.y);
    }
}

impl ColorsLayer {
    pub(super) fn apply(self, colors: &mut Colors) {
        set(&mut colors.primary.foreground, self.primary.foreground);
        set(&mut colors.primary.background, self.primary.background);
        set(&mut colors.cursor.cursor, self.cursor.cursor);
        self.normal.apply(&mut colors.normal);
        self.bright.apply(&mut colors.bright);
    }
}

impl TerminalLayer {
    pub(super) fn apply(self, terminal: &mut Terminal) {
        set(&mut terminal.scrollback_lines, self.scrollback_lines);
    }
}

impl ShellLayer {
    pub(super) fn apply(self, shell: &mut Shell) {
        set(&mut shell.program, self.program);
        set(&mut shell.args, self.args);
        set(&mut shell.working_directory, self.working_directory);
    }
}

impl TabsLayer {
    pub(super) fn apply(self, tabs: &mut Tabs) {
        set(&mut tabs.position, self.position);
        set(&mut tabs.height, self.height);
        set(&mut tabs.width, self.width);
        set(&mut tabs.padding, self.padding);
        set(&mut tabs.border, self.border);
        set(&mut tabs.always_show, self.always_show);
        set(&mut tabs.label, self.label);
        let (colors, layer) = (&mut tabs.colors, self.colors);
        set(&mut colors.background, layer.background);
        set(&mut colors.foreground, layer.foreground);
        set(&mut colors.active_background, layer.active_background);
        set(&mut colors.active_foreground, layer.active_foreground);
        set(&mut colors.border, layer.border);
        set(&mut colors.running, layer.running);
    }
}
