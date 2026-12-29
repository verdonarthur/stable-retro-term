# Configuration

Stable Retro Term reads a main TOML file and can load a saved profile.
[`assets/config.example.toml`](../assets/config.example.toml) shows a starting configuration.

## File location

1. `retro-term --config PATH` reads `PATH`. If the file cannot be read, the command exits with an error.
2. Otherwise `$XDG_CONFIG_HOME/stable-retro-term/config.toml`, when `XDG_CONFIG_HOME` is set to an absolute path.
3. Otherwise `$HOME/.config/stable-retro-term/config.toml`.

A missing default file gives the defaults.

## Precedence

For the default profile, the order is built-in defaults, the theme named by `preset` in the main file,
then the values in that file. A named profile provides its own font, colors and CRT effects.
All profiles use the shell, terminal, and tabs settings from the main file. The command line applies last.
`--plain` turns off the CRT effects, also with `effects.animation = true`. A program after `--` runs in the first pane only.
New panes and tabs start `shell.program` with `shell.args`, or your login shell.
Command-line values stay active after a reload.

## Profiles

A profile is a look that you save: font, colors and CRT effects. A [theme](#themes) is a built-in
look that you apply to a profile. Manage both in Quick Settings (Ctrl+Shift+S), under General.

| Task | Keys |
| --- | --- |
| Switch | Left/Right on Profile, then Enter to save |
| Create | Space on Profile, choose **New profile from this look**, type a name, Enter |
| Change | Edit any value or choose a theme, then Enter |
| Delete | Space on Profile, select the profile, press D, confirm |

The default profile is the main file itself. It always exists. When you save it, Retro Term changes
only the keys that differ and keeps your comments.

Every other profile is a TOML file in `config.toml.profiles/named/`, next to the main
`config.toml`. For example, `config.toml.profiles/named/amber-work.toml` stores one
profile. A custom main filename gets a directory with that filename and the `.profiles` suffix.
Use 1 to 64 lowercase ASCII letters, digits or hyphens for the profile name. Start and end
with a letter or digit. To rename a profile, create a new one from it and delete the old one.

`current.toml` in the same profile directory stores which profile is active. When this file is
absent, the default profile is active. Older versions could store an unnamed look in this file.
Quick Settings shows it as **Saved look** and keeps it as the profile `saved-look` when you save.

## Themes

The themes in Quick Settings are `plain`, `animated-crt`,
`default-amber`, `monochrome-green`, `deep-blue`, `commodore-64`,
`commodore-pet`, `apple-ii`, `atari-400`, `ibm-vga-8x16`,
`ibm-3278-reborn`, `neon-cyan`, `ghost-terminal`, `plasma`, `boring`, and `e-ink`.
The retro themes set phosphor colors and effect levels. In a TOML file, the theme is the `preset` key.
It also accepts `static-crt`, the default. See the [theme files](../assets/presets/).

## CRT controls

Adjust the levels in Quick Settings or under `[effects.levels]`. Each level
is an integer from 0 to 100. The effects include bloom, burn-in, static noise,
jitter, a glow line, screen curvature, ambient light, flicker, horizontal sync,
RGB shift, and frame shininess. The panel also sets scanlines, phosphor color,
screen brightness, contrast, margin, corner radius, and frame size.
Set an individual animation or glow effect to 0 to turn it off.

## Keys

| Key | Type | Default | Range |
| --- | --- | --- | --- |
| `preset` | string | `"static-crt"` | See [themes](#themes) |
| `effects.crt` | bool | `true` | `false` draws without CRT effects |
| `effects.animation` | bool | `false` | `true` adds CRT flicker; needs `effects.crt`. Experimental; performance unverified |
| `font.normal.family` | string | `""` | A bundled or installed family. `""` selects the system monospace font |
| `font.size` | number | `10.5` | 4.5 to 54 points. 1 point is 4/3 pixels at scale 1 |
| `font.width` | number | `1.0` | Terminal cell width multiplier from 0.5 to 2.0 |
| `font.rasterization` | string | `"smooth"` | `"smooth"` or `"native"` for terminal panes |
| `font.offset.y` | integer | `1` | Extra pixels between lines at scale 1. See [line height](#line-height) |
| `colors.primary.foreground` | color | `"#d8d8d8"` | Default text color |
| `colors.primary.background` | color | `"#181818"` | Default background color |
| `colors.cursor.cursor` | color | `"#d8d8d8"` | Cursor color |
| `colors.normal.<name>` | color | See the example file | ANSI colors 0 to 7 |
| `colors.bright.<name>` | color | See the example file | ANSI colors 8 to 15 |
| `terminal.scrollback_lines` | integer | `10000` | 0 to 100000 |
| `shell.program` | string | `""` | `""` selects your login shell |
| `shell.args` | array of strings | `[]` | Requires `shell.program` |
| `shell.working_directory` | string | `""` | `""` inherits the working directory of Stable Retro Term |
| `tabs.position` | string | `"top"` | `"top"`, `"bottom"`, `"left"`, or `"right"` |
| `tabs.height` | integer | `1` | 1 to 4 cells: the bar height at top or bottom, the height of each tab at left or right |
| `tabs.width` | integer | `20` | 8 to 80 columns: the bar width at left or right |
| `tabs.padding` | integer | `0` | 0 to 4 columns before each label |
| `tabs.border` | bool | `false` | `true` draws a line between tabs and between the bar and the terminal |
| `tabs.always_show` | bool | `false` | `true` shows the bar with one tab too |
| `tabs.label` | string | `"{index}: {title}"` | Tab text; see [tab labels](#tab-labels) |
| `tabs.colors.background` | string | `"#282828"` | A color; also `foreground` (`"#c8c8c8"`), `active_background` (`"#c8c8c8"`), `active_foreground` (`"#282828"`), `border` (`"#5a5a5a"`), and `running` (`"#d75f00"`) |


Unknown keys are errors.

A color is `"#rrggbb"` or `"0xrrggbb"`. The `<name>` values are `black`, `red`, `green`, `yellow`,
`blue`, `magenta`, `cyan`, and `white`. A program can still set its own colors. The CRT effects of
a preset can change how the colors look, for example in a monochrome preset.

### Line height

The line height in pixels is 1.25 times the font size in pixels (rounded), plus `font.offset.y`.
It must stay from the font size to twice the font size. The defaults give a 14 pixel font and a
19 pixel line.

### Cell width

`font.width` is a retro-term extension. It multiplies the measured terminal
cell width and rounds it to the nearest physical pixel, with a minimum of one
pixel in smooth mode. Smooth-mode error banners and IME composition text use
the normal cell spacing. Tabs and settings use the window font metrics.

`font.rasterization` is a retro-term extension. In `"native"` mode, each pane
uses the bundled font's native pixel size. The app scales the pane in whole
steps on each axis. Font size and display scale set the target dimensions, and
`font.width` also affects the horizontal step. Tab labels, dividers, menus,
and Quick Settings use window resolution. Families without native size
metadata, including system monospace, use smooth rendering.

Default Amber, Monochrome Green, Commodore 64, Commodore PET, Apple II and Atari 400
enable native mode. Set
`rasterization = "smooth"` under `[font]` to override the preset. Native mode
also works with `--plain`. The `effects.levels.scanlines` setting controls
CRT scanlines separately.

## Bundled fonts

Family names are case-insensitive. If you specify a bundled family, retro-term
uses the bundled copy even if that family is also installed. Presets use the
same rule. Bundled fonts have only a regular face, so bold text draws each
glyph twice, 1 pixel apart.

| Family | Version and source | Licence |
| --- | --- | --- |
| `Terminus (TTF)` | [4.49.3](https://files.ax86.net/terminus-ttf/files/4.49.3/) | SIL OFL 1.1 |
| `Departure Mono` | [1.500](https://github.com/rektdeckard/departure-mono/releases/tag/v1.500) | SIL OFL 1.1 |
| `Iosevka Term` | [34.9.2](https://github.com/be5invis/Iosevka/releases/tag/v34.9.2) | SIL OFL 1.1 |
| `JetBrains Mono` | [2.304](https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304) | SIL OFL 1.1 |
| `Fira Code` | [6.2](https://github.com/tonsky/FiraCode/releases/tag/6.2) | SIL OFL 1.1 |
| `Hack` | [3.003](https://github.com/source-foundry/Hack/releases/tag/v3.003) | MIT and Bitstream Vera |
| `unscii-8` | [1.0, from Cool Retro Term](https://github.com/Swordfish90/cool-retro-term/tree/1394ce82fa53d2a87d5adc4d99f9eeba598ea53d/app/qml/fonts/unscii) | Public domain / CC0 |

Commodore 64, Commodore PET, Apple II and Atari 400 use Unscii 8 because their
original fonts have restrictive or unconfirmed redistribution terms. Deep Blue,
IBM VGA 8x16 and IBM 3278 Reborn use the system monospace font because their
original fonts carry share-alike or copyleft terms. The bundled notices are in
[`assets/fonts/`](../assets/fonts/).

## Alacritty compatibility

The `[font]` and `[colors]` sections use the [Alacritty](https://alacritty.org/config-alacritty.html)
key names and units. You can copy these keys from an Alacritty file:

| Alacritty key | Supported |
| --- | --- |
| `font.normal.family` | Yes, for bundled or installed families |
| `font.size` | Yes, in points |
| `font.offset.y` | Yes |
| `colors.primary.foreground`, `colors.primary.background` | Yes |
| `colors.cursor.cursor` | Yes, as a color only |
| `colors.normal.*`, `colors.bright.*` | Yes |
| `font.normal.style`, `font.bold`, `font.italic`, `font.bold_italic`, `font.offset.x`, `font.glyph_offset` | No |
| `colors.cursor.text`, `colors.dim`, `colors.selection`, `colors.search`, other `colors` keys | No |
| `CellForeground` and `CellBackground` color values | No |

retro-term does not read the Alacritty file. Unsupported keys are errors, so copy only the
supported keys.

## Tab labels

`tabs.label` sets the text of each tab. These placeholders are replaced:

| Placeholder | Value |
| --- | --- |
| `{index}` | The tab number, from 1 |
| `{title}` | The title that the shell or program sets; else the running command; else `Stable Retro Term` |
| `{command}` | The running command, for example `cargo`; empty while the shell waits |
| `{cwd}` | The shell's working directory, with `~` for your home directory |
| `{cwd_name}` | The last folder of the working directory |

Write `{{` and `}}` for literal braces. An unknown placeholder is an error.
The values come from the focused pane of the tab. `{command}` and `{cwd}` update about half a
second after the terminal output changes, and work on Linux only.
Example: `label = "{index} {cwd_name} {command}"`.

## Reload

Press Ctrl+Shift+R to read the main file and the active appearance again.
Press Ctrl+Shift+S to open the [settings panel](#settings-panel).

- Applies to the open window: `preset`, the `effects` keys, the `font` keys, the `colors` keys, and the `tabs` keys. A font change resizes the grid and the shell.
- The `terminal` and `shell` keys apply to new panes and tabs only. Stable Retro Term shows a message when they change.

## Errors

Stable Retro Term checks the whole file before it changes anything. If the file is invalid, it keeps the
last valid configuration. The error shows on the last row of the window and on stderr, with the file,
line, column, and key or allowed range. The next key press or a successful reload removes it.

If the configuration is invalid at startup, Stable Retro Term starts with the defaults and shows the error.
If the main file is valid but the active profile is invalid, open Quick Settings.
Choose the default profile or another profile and press Enter to save the selection.

## Settings panel

Ctrl+Shift+S opens Quick Settings. Use Tab to switch categories and the arrow
keys to select and change a value. Changes preview immediately. Enter saves everything:
the look goes into the current profile, and the tabs and scrollback values go into the main file.

- On the Profile row, Left/Right switches between your profiles and Space opens the profile list.
  `(edited)` marks a look with unsaved changes. `(not saved)` marks a profile that is not active yet.
  Quick Settings asks before a switch discards look edits. Tabs and scrollback edits stay.
- On the Theme row, Left/Right steps through the themes and Space lists them. A theme changes only the
  keys it defines, on top of the saved look of the profile. For example, `plain` turns CRT off and keeps
  the font, colors and effect levels. Values that you changed in the panel stay. Stepping back to
  the theme of the saved look restores that look. Choose the same theme in the list to reset to its values.
- A new profile copies the look that you see. The previous profile keeps its last saved look.
- When you delete the active profile, the default profile becomes active.
- A row stops before a value that the file cannot hold. For example, a smaller `font.size` can make
  `font.offset.y` too large; the panel tells you to change the other row first.
- The font size row changes by 0.5 points.
- With `--plain`, the CRT row can show `off (--plain; file: on)`. A saved change applies
  when you start without `--plain`.
- Compatible CRT changes preview on the next available redraw. Font changes,
  Plain/CRT switches, and turning burn-in on or off preview after a 150 ms pause.
  Saving keeps Quick Settings open. Escape leaves the current dialog or closes Quick Settings
  and restores the last saved settings.
- Themes map the supported settings from
  [Cool Retro Term](https://github.com/Swordfish90/cool-retro-term/blob/master/app/qml/ApplicationSettings.qml).
  They use this renderer's scanline model. The upstream scanline and pixel mask
  modes and native window opacity are outside this mapping.
- Saving checks first whether the files changed since they were opened or last saved. If a later write fails,
  the panel shows what was saved and keeps the other edits.

- If the main file is invalid or cannot be read, or there is no configuration path, the panel is read-only
  and shows the reason. If a file supplied with `--config` is removed, restore it to use Quick Settings again.
- `font.normal.family`, `font.width`, `font.rasterization`, the `colors` keys, and the `shell` keys are not
  in the panel. Edit the file for them.
- The panel does not open in a window that is too small for it. If the window becomes too small, the panel
  closes without saving.
