//! Typed text configuration: built-in defaults, presets, the user file, and CLI overrides.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use retro_renderer::{CRT_CONTROLS, CrtLevels, RenderMode};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

pub const DEFAULT_PRESET: &str = "static-crt";
pub const PRESETS: [(&str, &str); 23] = [
    (
        "static-crt",
        include_str!("../../../assets/presets/static-crt.toml"),
    ),
    ("plain", include_str!("../../../assets/presets/plain.toml")),
    (
        "animated-crt",
        include_str!("../../../assets/presets/animated-crt.toml"),
    ),
    (
        "default-amber",
        include_str!("../../../assets/presets/default-amber.toml"),
    ),
    (
        "monochrome-green",
        include_str!("../../../assets/presets/monochrome-green.toml"),
    ),
    (
        "deep-blue",
        include_str!("../../../assets/presets/deep-blue.toml"),
    ),
    (
        "commodore-64",
        include_str!("../../../assets/presets/commodore-64.toml"),
    ),
    (
        "commodore-pet",
        include_str!("../../../assets/presets/commodore-pet.toml"),
    ),
    (
        "apple-ii",
        include_str!("../../../assets/presets/apple-ii.toml"),
    ),
    (
        "atari-400",
        include_str!("../../../assets/presets/atari-400.toml"),
    ),
    (
        "ibm-vga-8x16",
        include_str!("../../../assets/presets/ibm-vga-8x16.toml"),
    ),
    (
        "ibm-3278-reborn",
        include_str!("../../../assets/presets/ibm-3278-reborn.toml"),
    ),
    (
        "neon-cyan",
        include_str!("../../../assets/presets/neon-cyan.toml"),
    ),
    (
        "ghost-terminal",
        include_str!("../../../assets/presets/ghost-terminal.toml"),
    ),
    (
        "plasma",
        include_str!("../../../assets/presets/plasma.toml"),
    ),
    (
        "boring",
        include_str!("../../../assets/presets/boring.toml"),
    ),
    (
        "space-tug",
        include_str!("../../../assets/presets/space-tug.toml"),
    ),
    (
        "digital-rain",
        include_str!("../../../assets/presets/digital-rain.toml"),
    ),
    (
        "light-grid",
        include_str!("../../../assets/presets/light-grid.toml"),
    ),
    (
        "war-room",
        include_str!("../../../assets/presets/war-room.toml"),
    ),
    (
        "night-city",
        include_str!("../../../assets/presets/night-city.toml"),
    ),
    (
        "cursed-tape",
        include_str!("../../../assets/presets/cursed-tape.toml"),
    ),
    ("e-ink", include_str!("../../../assets/presets/e-ink.toml")),
];
// The first entry is the legacy defaults name. Only presets with appearance values are selectable.
pub(crate) const SELECTABLE_PRESETS: &[(&str, &str)] = PRESETS.split_at(1).1;

/// Points. 4.5 to 54 points are 6 to 72 pixels at scale 1.
pub const FONT_SIZE: std::ops::RangeInclusive<f32> = 4.5..=54.0;
const FONT_WIDTH: std::ops::RangeInclusive<f32> = 0.5..=2.0;
/// Pixels per point at scale 1, as in Alacritty (96 DPI).
const PIXELS_PER_POINT: f64 = 96.0 / 72.0;
pub const MAX_SCROLLBACK_LINES: usize = 100_000;
pub const TAB_HEIGHT: std::ops::RangeInclusive<u16> = 1..=4;
pub const TAB_WIDTH: std::ops::RangeInclusive<u16> = 8..=80;
pub const TAB_PADDING: std::ops::RangeInclusive<u16> = 0..=4;
pub const TAB_LABEL_PLACEHOLDERS: [&str; 5] = ["index", "title", "command", "cwd", "cwd_name"];

// Keep both TOML schemas flat while defining field ownership in one place.
macro_rules! config_fields {
    (
        appearance { $preset:ident, $($appearance:ident: $appearance_type:ty => $appearance_layer:ty,)+ }
        shared { $($shared:ident: $shared_type:ty => $shared_layer:ty,)+ }
    ) => {
        /// The resolved and validated settings.
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct Config {
            pub $preset: String,
            $(pub $appearance: $appearance_type,)+
            $(pub $shared: $shared_type,)+
        }

        /// One partial configuration layer: a preset file or the user file.
        #[derive(Debug, Default, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct Layer {
            pub $preset: Option<String>,
            $(#[serde(default)] pub $appearance: $appearance_layer,)+
            $(#[serde(default)] pub $shared: $shared_layer,)+
        }

        #[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
        #[serde(deny_unknown_fields)]
        pub(crate) struct Appearance {
            $preset: Option<String>,
            $($appearance: $appearance_type,)+
        }

        impl From<&Config> for Appearance {
            fn from(config: &Config) -> Self {
                Self {
                    $preset: Some(config.$preset.clone()),
                    $($appearance: config.$appearance.clone(),)+
                }
            }
        }

        impl Appearance {
            pub(crate) fn apply(&self, config: &mut Config) {
                config.$preset = self.preset_name().into();
                $(config.$appearance.clone_from(&self.$appearance);)+
            }
        }

        pub(crate) struct Shared {
            $($shared: $shared_type,)+
        }

        impl From<&Config> for Shared {
            fn from(config: &Config) -> Self {
                Self { $($shared: config.$shared.clone(),)+ }
            }
        }

        impl Shared {
            pub(crate) fn matches(&self, config: &Config) -> bool {
                $(self.$shared == config.$shared)&&+
            }
        }

        impl Layer {
            pub(crate) fn is_shared_key(key: &str) -> bool {
                matches!(key.split('.').next(), $(Some(stringify!($shared)))|+)
            }

            fn apply_appearance(self, config: &mut Config) {
                $(self.$appearance.apply(&mut config.$appearance);)+
            }

            fn apply_shared(&mut self, config: &mut Config) {
                $(std::mem::take(&mut self.$shared).apply(&mut config.$shared);)+
            }
        }
    };
}

config_fields! {
    appearance {
        preset,
        effects: Effects => EffectsLayer,
        font: Font => FontLayer,
        colors: Colors => ColorsLayer,
    }
    shared {
        terminal: Terminal => TerminalLayer,
        shell: Shell => ShellLayer,
        tabs: Tabs => TabsLayer,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effects {
    pub crt: bool,
    pub levels: std::collections::BTreeMap<String, u8>,
    /// Older profiles contain this removed switch. The flicker level replaces it.
    #[serde(default, rename = "animation", skip_serializing)]
    _animation: IgnoredAny,
}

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

fn default_font_width() -> f32 {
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

/// The Alacritty `[colors]` keys that retro-term supports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colors {
    pub primary: PrimaryColors,
    pub cursor: CursorColors,
    pub normal: AnsiColors,
    pub bright: AnsiColors,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrimaryColors {
    pub foreground: Color,
    pub background: Color,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CursorColors {
    pub cursor: Color,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnsiColors {
    pub black: Color,
    pub red: Color,
    pub green: Color,
    pub yellow: Color,
    pub blue: Color,
    pub magenta: Color,
    pub cyan: Color,
    pub white: Color,
}

/// `"#rrggbb"` or `"0xrrggbb"`, as in Alacritty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Color(pub retro_terminal::Rgb);

impl TryFrom<String> for Color {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let hex = text
            .strip_prefix('#')
            .or_else(|| text.strip_prefix("0x"))
            .filter(|hex| hex.len() == 6 && hex.is_ascii())
            .ok_or_else(|| format!("expected \"#rrggbb\" or \"0xrrggbb\", got `{text}`"))?;
        let channel = |index: usize| {
            u8::from_str_radix(&hex[index..index + 2], 16)
                .map_err(|_| format!("`{text}` is not a hexadecimal color"))
        };
        Ok(Self(retro_terminal::Rgb(
            channel(0)?,
            channel(2)?,
            channel(4)?,
        )))
    }
}

impl From<Color> for String {
    fn from(Color(retro_terminal::Rgb(r, g, b)): Color) -> Self {
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

impl Colors {
    pub fn palette(&self) -> retro_terminal::Palette {
        let ansi = |colors: &AnsiColors| {
            [
                colors.black,
                colors.red,
                colors.green,
                colors.yellow,
                colors.blue,
                colors.magenta,
                colors.cyan,
                colors.white,
            ]
            .map(|Color(rgb)| rgb)
        };
        let (normal, bright) = (ansi(&self.normal), ansi(&self.bright));
        retro_terminal::Palette {
            foreground: self.primary.foreground.0,
            background: self.primary.background.0,
            cursor: self.cursor.cursor.0,
            ansi: std::array::from_fn(|index| {
                if index < 8 {
                    normal[index]
                } else {
                    bright[index - 8]
                }
            }),
        }
    }
}

impl From<retro_terminal::Palette> for Colors {
    fn from(palette: retro_terminal::Palette) -> Self {
        let ansi = |colors: &[retro_terminal::Rgb]| AnsiColors {
            black: Color(colors[0]),
            red: Color(colors[1]),
            green: Color(colors[2]),
            yellow: Color(colors[3]),
            blue: Color(colors[4]),
            magenta: Color(colors[5]),
            cyan: Color(colors[6]),
            white: Color(colors[7]),
        };
        Self {
            primary: PrimaryColors {
                foreground: Color(palette.foreground),
                background: Color(palette.background),
            },
            cursor: CursorColors {
                cursor: Color(palette.cursor),
            },
            normal: ansi(&palette.ansi[..8]),
            bright: ansi(&palette.ansi[8..]),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terminal {
    pub scrollback_lines: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shell {
    /// Empty selects the user's login shell.
    pub program: String,
    pub args: Vec<String>,
    /// Empty inherits the working directory.
    pub working_directory: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tabs {
    pub position: TabPosition,
    /// Cells: the bar height at the top or bottom, the height of one tab at the left or right.
    pub height: u16,
    /// Columns: the bar width at the left or right.
    pub width: u16,
    /// Columns before the label.
    pub padding: u16,
    pub border: bool,
    /// Show the bar with only one tab.
    pub always_show: bool,
    /// The tab text with `TAB_LABEL_PLACEHOLDERS` in braces.
    pub label: String,
    pub colors: TabColors,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabPosition {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl TabPosition {
    pub const ALL: [Self; 4] = [Self::Top, Self::Bottom, Self::Left, Self::Right];

    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabColors {
    pub background: Color,
    pub foreground: Color,
    pub active_background: Color,
    pub active_foreground: Color,
    pub border: Color,
    /// The marker of a tab that runs a command.
    pub running: Color,
}

/// Replaces each `{name}` with `value(name)`. `{{` and `}}` give literal braces.
pub fn format_tab_label(format: &str, value: impl Fn(&str) -> String) -> Result<String, String> {
    let mut text = String::new();
    let mut rest = format;
    while let Some(start) = rest.find(['{', '}']) {
        text.push_str(&rest[..start]);
        let tail = &rest[start..];
        if let Some(after) = tail.strip_prefix("{{") {
            text.push('{');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("}}") {
            text.push('}');
            rest = after;
        } else if tail.starts_with('}') {
            return Err("has a `}` without `{`; write `}}` for a brace".into());
        } else {
            let end = tail
                .find('}')
                .ok_or("has a `{` without `}`; write `{{` for a brace")?;
            let name = &tail[1..end];
            if !TAB_LABEL_PLACEHOLDERS.contains(&name) {
                return Err(format!(
                    "has unknown placeholder `{{{name}}}`; known: {}",
                    TAB_LABEL_PLACEHOLDERS.join(", ")
                ));
            }
            text.push_str(&value(name));
            rest = &tail[end + 1..];
        }
    }
    text.push_str(rest);
    Ok(text)
}

impl Default for Tabs {
    fn default() -> Self {
        Self {
            position: TabPosition::Top,
            height: 1,
            width: 20,
            padding: 0,
            border: false,
            always_show: false,
            label: "{index}: {title}".into(),
            colors: TabColors {
                background: Color(retro_terminal::Rgb(0x28, 0x28, 0x28)),
                foreground: Color(retro_terminal::Rgb(0xc8, 0xc8, 0xc8)),
                active_background: Color(retro_terminal::Rgb(0xc8, 0xc8, 0xc8)),
                active_foreground: Color(retro_terminal::Rgb(0x28, 0x28, 0x28)),
                border: Color(retro_terminal::Rgb(0x5a, 0x5a, 0x5a)),
                running: Color(retro_terminal::Rgb(0xd7, 0x5f, 0x00)),
            },
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            preset: DEFAULT_PRESET.into(),
            effects: Effects {
                crt: true,
                levels: Default::default(),
                _animation: IgnoredAny,
            },
            font: Font {
                normal: FontFace {
                    family: String::new(),
                },
                size: 10.5,
                width: default_font_width(),
                rasterization: Rasterization::default(),
                offset: FontOffset { y: 1 },
            },
            colors: retro_terminal::Palette::default().into(),
            terminal: Terminal {
                scrollback_lines: 10_000,
            },
            shell: Shell::default(),
            tabs: Tabs::default(),
        }
    }
}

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

impl AnsiColorsLayer {
    fn apply(self, colors: &mut AnsiColors) {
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

impl Layer {
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        toml::from_str(text).map_err(|error| ConfigError::parse(text, &error))
    }

    pub(crate) fn preset_name(&self) -> &str {
        self.preset.as_deref().unwrap_or(DEFAULT_PRESET)
    }

    /// The look of this file, without a range check.
    pub(crate) fn appearance(self) -> Result<Appearance, ConfigError> {
        let mut config = Config::preset_base(self.preset_name())?;
        self.apply_appearance(&mut config);
        Ok(Appearance::from(&config))
    }
}

impl Appearance {
    pub(crate) fn preset_name(&self) -> &str {
        self.preset.as_deref().unwrap_or(DEFAULT_PRESET)
    }

    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        let mut config = Config::default();
        self.apply(&mut config);
        config.validate()
    }
}

fn set<T>(target: &mut T, value: Option<T>) {
    if let Some(value) = value {
        *target = value;
    }
}

impl EffectsLayer {
    fn apply(self, effects: &mut Effects) {
        set(&mut effects.crt, self.crt);
        effects.levels.extend(self.levels);
    }
}

impl FontLayer {
    fn apply(self, font: &mut Font) {
        set(&mut font.normal.family, self.normal.family);
        set(&mut font.size, self.size);
        set(&mut font.width, self.width);
        set(&mut font.rasterization, self.rasterization);
        set(&mut font.offset.y, self.offset.y);
    }
}

impl ColorsLayer {
    fn apply(self, colors: &mut Colors) {
        set(&mut colors.primary.foreground, self.primary.foreground);
        set(&mut colors.primary.background, self.primary.background);
        set(&mut colors.cursor.cursor, self.cursor.cursor);
        self.normal.apply(&mut colors.normal);
        self.bright.apply(&mut colors.bright);
    }
}

impl TerminalLayer {
    fn apply(self, terminal: &mut Terminal) {
        set(&mut terminal.scrollback_lines, self.scrollback_lines);
    }
}

impl ShellLayer {
    fn apply(self, shell: &mut Shell) {
        set(&mut shell.program, self.program);
        set(&mut shell.args, self.args);
        set(&mut shell.working_directory, self.working_directory);
    }
}

impl TabsLayer {
    fn apply(self, tabs: &mut Tabs) {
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

/// The command-line layer. It is kept and applied again on every reload.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    pub plain: bool,
    pub program: Option<(String, Vec<String>)>,
}

impl Config {
    /// Defaults, then the selected preset, then the user layer, then the CLI overrides.
    pub fn resolve(user: Layer, overrides: &Overrides) -> Result<Self, ConfigError> {
        Ok(Self::resolve_file(user, None, overrides)?.with_display_override(overrides))
    }

    fn preset_base(name: &str) -> Result<Self, ConfigError> {
        let preset = preset(name)?;
        let mut config = Self {
            preset: name.into(),
            ..Self::default()
        };
        preset.apply_appearance(&mut config);
        Ok(config)
    }

    /// Resolve the values the editor uses to step rows, keeping the file's CRT setting.
    pub(crate) fn resolve_file(
        mut user: Layer,
        appearance: Option<&Appearance>,
        overrides: &Overrides,
    ) -> Result<Self, ConfigError> {
        let mut config = if let Some(appearance) = appearance {
            let mut config = Self::default();
            appearance.apply(&mut config);
            config
        } else {
            Self::preset_base(user.preset_name())?
        };
        user.apply_shared(&mut config);
        if let Some((program, args)) = &overrides.program {
            config.shell.program.clone_from(program);
            config.shell.args.clone_from(args);
        }
        if appearance.is_none() {
            user.apply_appearance(&mut config);
        }
        config.validate()?;
        Ok(config)
    }

    /// This look with `theme` applied to it, then `edits`.
    pub(crate) fn with_look(&self, theme: Option<&str>, edits: Layer) -> Result<Self, ConfigError> {
        let mut config = self.clone();
        if let Some(name) = theme {
            preset(name)?.apply_appearance(&mut config);
            config.preset = name.into();
        }
        edits.apply_appearance(&mut config);
        config.validate()?;
        Ok(config)
    }

    pub(crate) fn with_display_override(mut self, overrides: &Overrides) -> Self {
        if overrides.plain {
            self.effects.crt = false;
        }
        self
    }

    pub(crate) fn render_mode(&self) -> RenderMode {
        if self.effects.crt && !self.effects.levels.is_empty() {
            return RenderMode::CustomCrt(CrtLevels(CRT_CONTROLS.map(|(key, _, default)| {
                self.effects.levels.get(key).copied().unwrap_or(default)
            })));
        }
        if self.effects.crt {
            RenderMode::StaticCrt
        } else {
            RenderMode::Plain
        }
    }

    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        let range = |key, message: String| Err(ConfigError::Range { key, message });
        for (key, &value) in &self.effects.levels {
            if value > 100
                || !retro_renderer::CRT_CONTROLS
                    .iter()
                    .any(|&(name, _, _)| name == key)
            {
                return range(
                    "effects.levels",
                    format!("{key} must be a supported control in 0..=100"),
                );
            }
        }
        let font = &self.font;
        if !FONT_SIZE.contains(&font.size) {
            return range(
                "font.size",
                format!(
                    "must be in {}..={} points, got {}",
                    FONT_SIZE.start(),
                    FONT_SIZE.end(),
                    font.size
                ),
            );
        }
        if !FONT_WIDTH.contains(&font.width) {
            return range(
                "font.width",
                format!(
                    "must be in {}..={}, got {}",
                    FONT_WIDTH.start(),
                    FONT_WIDTH.end(),
                    font.width
                ),
            );
        }
        let offsets = font.offset_range();
        if !offsets.contains(&font.offset.y) {
            return range(
                "font.offset.y",
                format!(
                    "must be in {}..={} (line height from font.size to twice font.size), got {}",
                    offsets.start(),
                    offsets.end(),
                    font.offset.y
                ),
            );
        }
        if self.terminal.scrollback_lines > MAX_SCROLLBACK_LINES {
            return range(
                "terminal.scrollback_lines",
                format!(
                    "must be in 0..={MAX_SCROLLBACK_LINES}, got {}",
                    self.terminal.scrollback_lines
                ),
            );
        }
        if self.shell.program.is_empty() && !self.shell.args.is_empty() {
            return range("shell.args", "requires shell.program".into());
        }
        let tabs = &self.tabs;
        for (key, value, allowed) in [
            ("tabs.height", tabs.height, TAB_HEIGHT),
            ("tabs.width", tabs.width, TAB_WIDTH),
            ("tabs.padding", tabs.padding, TAB_PADDING),
        ] {
            if !allowed.contains(&value) {
                return range(
                    key,
                    format!(
                        "must be in {}..={}, got {value}",
                        allowed.start(),
                        allowed.end()
                    ),
                );
            }
        }
        if let Err(message) = format_tab_label(&tabs.label, |_| String::new()) {
            return range("tabs.label", message);
        }
        Ok(())
    }
}

fn preset(name: &str) -> Result<Layer, ConfigError> {
    let (_, text) = PRESETS
        .iter()
        .find(|(known, _)| *known == name)
        .ok_or_else(|| ConfigError::UnknownPreset {
            name: name.into(),
            known: PRESETS.iter().map(|(known, _)| *known).collect(),
        })?;
    Layer::parse(text)
}

/// What a reload from `old` to `new` must do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Reconfigure the renderer: effective mode or font family changed.
    pub renderer: bool,
    /// Check cell metrics for a font change.
    pub layout: bool,
    /// Applies only when a new session starts.
    pub new_sessions: bool,
    /// Give the open sessions the new palette.
    pub palette: bool,
}

impl Changes {
    pub fn between(old: &Config, new: &Config) -> Self {
        let family = old.font.normal != new.font.normal;
        Self {
            renderer: old.render_mode() != new.render_mode() || family,
            layout: family || old.font != new.font || old.tabs != new.tabs,
            new_sessions: old.terminal != new.terminal || old.shell != new.shell,
            palette: old.colors != new.colors,
        }
    }
}

/// Keeps the current configuration when the candidate is invalid.
pub fn reload(
    current: &Config,
    candidate: Result<Config, ConfigError>,
) -> (Config, Option<ConfigError>) {
    match candidate {
        Ok(config) => (config, None),
        Err(error) => (current.clone(), Some(error)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The user file. A missing file gives the defaults.
    Default(Option<PathBuf>),
    /// A file named with `--config`. A missing file is an error.
    Explicit(PathBuf),
}

impl Source {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Default(path) => path.as_deref(),
            Self::Explicit(path) => Some(path),
        }
    }
}

pub fn load(source: &Source, overrides: &Overrides) -> Result<Config, ConfigError> {
    let text = source.read().map_err(ConfigError::Io)?;
    let layer = Layer::parse(text.as_deref().unwrap_or_default())?;
    let appearance = source
        .path()
        .map(crate::profiles::Store::new)
        .map(|store| {
            let text = store.read_current()?;
            store.appearance(&store.selection(text.as_deref())?)
        })
        .transpose()?
        .flatten();
    Config::resolve_file(layer, appearance.as_ref(), overrides)
        .map(|config| config.with_display_override(overrides))
}

impl Source {
    pub(crate) fn read(&self) -> io::Result<Option<String>> {
        let Some(path) = self.path() else {
            return Ok(None);
        };
        match fs::read_to_string(path) {
            Err(error)
                if error.kind() == io::ErrorKind::NotFound && matches!(self, Self::Default(_)) =>
            {
                Ok(None)
            }
            result => result.map(Some),
        }
    }
}

/// `$XDG_CONFIG_HOME/stable-retro-term/config.toml` when that value is absolute,
/// else `$HOME/.config/stable-retro-term/config.toml`.
pub fn user_config_path(
    xdg_config_home: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    let absolute = |value: Option<OsString>| value.map(PathBuf::from).filter(|p| p.is_absolute());
    absolute(xdg_config_home)
        .or_else(|| absolute(home).map(|home| home.join(".config")))
        .map(|base| base.join("stable-retro-term").join("config.toml"))
}

#[derive(Debug)]
pub enum ConfigError {
    Io(io::Error),
    Profile {
        path: PathBuf,
        message: String,
    },
    Parse {
        line: usize,
        column: usize,
        source_line: String,
        message: String,
    },
    Range {
        key: &'static str,
        message: String,
    },
    UnknownPreset {
        name: String,
        known: Vec<&'static str>,
    },
    Font {
        family: String,
    },
}

impl ConfigError {
    pub(crate) fn parse(text: &str, error: &toml::de::Error) -> Self {
        let offset = error.span().map_or(0, |span| span.start).min(text.len());
        let before = &text[..offset];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |index| index + 1);
        let source_line = text[line_start..].lines().next().unwrap_or("").trim();
        Self::Parse {
            line,
            column: before[line_start..].chars().count() + 1,
            source_line: source_line.into(),
            message: error.message().trim().into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Profile { path, message } => write!(f, "{}: {message}", path.display()),
            Self::Parse {
                line,
                column,
                source_line,
                message,
            } => write!(f, "line {line}, column {column} `{source_line}`: {message}"),
            Self::Range { key, message } => write!(f, "{key} {message}"),
            Self::UnknownPreset { name, known } => {
                write!(f, "unknown preset `{name}`; known: {}", known.join(", "))
            }
            Self::Font { family } => write!(f, "font.normal.family `{family}` is not installed"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Replaces the file at `path` with `text` when it still holds `expected` (`None`: no file).
/// Follows a symlink to its target. On any error the old file stays unchanged.
pub fn save(path: &Path, expected: Option<&str>, text: &str) -> Result<(), SaveError> {
    let target = if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink()) {
        fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    let current = match fs::read_to_string(&target) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        result => Some(result?),
    };
    if current.as_deref() != expected {
        return Err(SaveError::Changed);
    }
    write_atomic(&target, current.is_some(), false, text)
}

pub(crate) fn write_atomic(
    target: &Path,
    preserve_permissions: bool,
    create: bool,
    text: &str,
) -> Result<(), SaveError> {
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file path").into());
    };
    fs::create_dir_all(parent)?;
    let mut temp_name = OsString::from(".");
    temp_name.push(name);
    temp_name.push(format!(".{}.tmp", std::process::id()));
    let temp = parent.join(temp_name);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = (|| {
        io::Write::write_all(&mut file, text.as_bytes())?;
        if preserve_permissions {
            file.set_permissions(fs::metadata(target)?.permissions())?;
        }
        file.sync_all()?;
        drop(file);
        if create {
            match fs::hard_link(&temp, target) {
                Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                    // FAT, exFAT and some FUSE or network mounts have no hard links.
                    write_new(target, text)?;
                }
                result => result?,
            }
            let _ = fs::remove_file(&temp);
            Ok(())
        } else {
            fs::rename(&temp, target)
        }
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    if let Ok(directory) = fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// Creates `target` with `text`. Not atomic, but it never replaces an existing file.
fn write_new(target: &Path, text: &str) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    file.sync_all()
}

#[derive(Debug)]
pub enum SaveError {
    /// The file on disk is not the text read when the panel opened.
    Changed,
    Io(io::Error),
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Changed => write!(
                f,
                "the file changed on disk; close the panel, press Ctrl+Shift+R, and open it again"
            ),
            Self::Io(error) => write!(f, "cannot save: {error}"),
        }
    }
}

impl std::error::Error for SaveError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_mode_follows_crt_and_levels() {
        let mut config = Config::default();
        assert_eq!(config.render_mode(), RenderMode::StaticCrt);
        config.effects.levels.insert("flicker".into(), 10);
        assert!(config.render_mode().needs_effect_frames());
        config.effects.crt = false;
        assert_eq!(config.render_mode(), RenderMode::Plain);
    }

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

    #[test]
    fn a_partial_appearance_must_fit_the_remaining_font_values() {
        let config = Config::resolve(
            Layer::parse("font.size = 15\nfont.offset.y = 15").unwrap(),
            &Overrides::default(),
        )
        .unwrap();
        let partial = Layer::parse("font.size = 10.5").unwrap();
        assert!(matches!(
            config.with_look(None, partial),
            Err(ConfigError::Range {
                key: "font.offset.y",
                ..
            })
        ));
        assert_eq!(config.font.size, 15.0);
        assert_eq!(config.font.offset.y, 15);
    }

    fn temp_file(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "retro-term-config-{}-{name}.toml",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        path
    }

    #[test]
    fn write_new_creates_a_file_and_refuses_an_existing_one() {
        let path = temp_file("write-new");
        write_new(&path, "first").unwrap();
        let error = write_new(&path, "second").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn creating_write_refuses_an_existing_file() {
        let path = temp_file("create");
        write_atomic(&path, false, true, "first").unwrap();
        assert!(write_atomic(&path, false, true, "second").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn presets_match_the_preset_files() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/presets");
        let mut files: Vec<(String, String)> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "toml")
            })
            .map(|path| {
                let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                (name, fs::read_to_string(path).unwrap())
            })
            .collect();
        files.sort();
        let mut presets: Vec<(String, String)> = PRESETS
            .iter()
            .map(|&(name, text)| (name.to_owned(), text.to_owned()))
            .collect();
        presets.sort();
        assert_eq!(presets, files);
        assert_eq!(
            PRESETS[0].0, DEFAULT_PRESET,
            "SELECTABLE_PRESETS skips the first entry"
        );
    }
}
