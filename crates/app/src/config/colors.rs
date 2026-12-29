//! The `[colors]` section and its conversion to a terminal palette.

use serde::{Deserialize, Serialize};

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
