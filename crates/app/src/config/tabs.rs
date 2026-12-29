//! The `[tabs]` section and the label format.

use serde::{Deserialize, Serialize};

use super::Color;

pub const TAB_HEIGHT: std::ops::RangeInclusive<u16> = 1..=4;
pub const TAB_WIDTH: std::ops::RangeInclusive<u16> = 8..=80;
pub const TAB_PADDING: std::ops::RangeInclusive<u16> = 0..=4;
pub const TAB_LABEL_PLACEHOLDERS: [&str; 5] = ["index", "title", "command", "cwd", "cwd_name"];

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
