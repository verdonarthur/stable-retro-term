//! Typed text configuration: built-in defaults, presets, the user file, and CLI overrides.

use std::path::PathBuf;
use std::{fmt, io};

use retro_renderer::{CRT_CONTROLS, CrtLevels, RenderMode};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

mod colors;
mod file;
mod font;
mod layer;
mod presets;
mod tabs;

pub use colors::{AnsiColors, Color, Colors, CursorColors, PrimaryColors};
pub(crate) use file::write_atomic;
pub use file::{SaveError, Source, load, save, user_config_path};
pub use font::{FONT_SIZE, Font, FontFace, FontOffset, Rasterization};
use font::{FONT_WIDTH, default_font_width};
pub use layer::{
    AnsiColorsLayer, ColorsLayer, CursorColorsLayer, EffectsLayer, FontFaceLayer, FontLayer,
    FontOffsetLayer, PrimaryColorsLayer, ShellLayer, TabColorsLayer, TabsLayer, TerminalLayer,
};
pub(crate) use presets::SELECTABLE_PRESETS;
use presets::preset;
pub use presets::{DEFAULT_PRESET, PRESETS};
pub use tabs::{
    TAB_HEIGHT, TAB_LABEL_PLACEHOLDERS, TAB_PADDING, TAB_WIDTH, TabColors, TabPosition, Tabs,
    format_tab_label,
};

pub const MAX_SCROLLBACK_LINES: usize = 100_000;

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
}
