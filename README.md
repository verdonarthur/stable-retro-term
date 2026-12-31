<div align="center">

<img src="assets/icon/retro-term.svg" alt="" width="112">

# Stable Retro Term

**The glow of an old CRT, in a modern GPU terminal for Linux.**

[![Release](https://img.shields.io/github/v/release/verdonarthur/stable-retro-term)](https://github.com/verdonarthur/stable-retro-term/releases/latest)
[![CI](https://github.com/verdonarthur/stable-retro-term/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/verdonarthur/stable-retro-term/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/github/license/verdonarthur/stable-retro-term)](LICENSE)

[Download](https://github.com/verdonarthur/stable-retro-term/releases/latest) ·
[Features](#features) ·
[Themes](#themes) ·
[Documentation](#documentation)

<img src="docs/images/demo.webp" alt="One terminal window that switches live between six CRT themes" width="800">

</div>

Stable Retro Term (SRT) is a terminal emulator written in Rust. It uses the terminal engine of
[Alacritty](https://github.com/alacritty/alacritty) and adds CRT effects, tabs, and splits.

## Features

- **23 built-in themes.** Amber and green phosphor, Commodore 64, Apple II, IBM 3278, and looks inspired by films and games.
- **20 CRT controls.** Bloom, burn-in, curvature, scanlines, flicker, tape noise, digital rain, and more. Set each one from 0 to 100.
- **Tabs and splits.** Put the tab bar on any side of the window. Split panes side by side or stacked.
- **Quick Settings.** Change the look in the window with a live preview, from the theme to each CRT effect.
- **Profiles.** Save your own looks and switch between them.
- **10 bundled fonts.** Terminus, VT323, Unscii, Departure Mono, JetBrains Mono, and others, with sharp native pixel scaling for the bitmap styles.
- **Inline images.** Programs can show images with a [subset of the kitty graphics protocol](docs/usage.md#images).
- **Familiar configuration.** One TOML file that uses the [Alacritty names](docs/configuration.md#alacritty-compatibility) for font and color keys.
- **Plain when you need it.** `--plain` turns all CRT effects off.

| Tabs and splits | Quick Settings |
| --- | --- |
| ![Three panes with Neovim, a Git log, and a file list on an amber screen](docs/images/splits.webp) | ![The Effects page of Quick Settings on a green screen](docs/images/quick-settings.webp) |

## Themes

| `default-amber` | `space-tug` | `commodore-64` |
| --- | --- | --- |
| ![Amber text on a dark screen](docs/images/themes/default-amber.webp) | ![Green phosphor text in a molded frame](docs/images/themes/space-tug.webp) | ![Light text on a blue-violet screen](docs/images/themes/commodore-64.webp) |
| **`night-city`** | **`digital-rain`** | **`light-grid`** |
| ![Neon colors with glitch blocks](docs/images/themes/night-city.webp) | ![Green characters that fall behind the text](docs/images/themes/digital-rain.webp) | ![A neon floor below the text](docs/images/themes/light-grid.webp) |

See [all themes and CRT controls](docs/configuration.md#themes). Some effects flash the screen.
Set `flicker`, `glitch` and `text_flash` to 0 if you are sensitive to flashing light.

## Platform

Linux on x86_64, in a native Wayland session. X11, macOS, and Windows are not supported.
See [usage](docs/usage.md) for the runtime requirements.

## Install

Download the x86_64 AppImage and its checksum from [GitHub Releases](https://github.com/verdonarthur/stable-retro-term/releases).
The AppImage targets Ubuntu 24.04 in a native Wayland session. See the
[launch commands and requirements](docs/usage.md#run-the-appimage).

## Build and run from source

```sh
cargo build --locked --release -p retro-app --bin retro-term
target/release/retro-term                  # static CRT preset
target/release/retro-term --plain          # no CRT effects
target/release/retro-term -- htop          # run a program in the first pane
```

Options: `retro-term [--plain] [--config PATH] [-- COMMAND [ARG...]]`.

## Using the terminal

Press Ctrl+Shift+P to open the action panel. Use it to open tabs, split panes,
or open Quick Settings. Press Ctrl+Shift+S for direct access to Quick Settings.
Right-click for clipboard and pane actions.

## Performance

The target is CPU, RAM, and GPU use within 1.20 times Alacritty. This development phase uses a limit of
1.40 times. The plain renderer has accepted evidence ([renderer baseline](docs/decisions/05-renderer-baseline.md)).
Static CRT, configuration, tabs and splits, and the settings panel are **unverified** against the limit.
See [performance](docs/performance.md).

## Contribute

See [contributing](CONTRIBUTING.md) for the rules and the task flow.

```sh
git clone https://github.com/verdonarthur/stable-retro-term.git && cd stable-retro-term
cargo xtask doctor                               # report missing tools
cargo xtask worktree create my-task --base main  # isolated task checkout
cd .worktrees/my-task && cargo xtask check       # the same checks as CI
```

## Documentation

- [Usage](docs/usage.md)
- [Architecture](docs/architecture.md)
- [Development](docs/development.md)
- [Configuration](docs/configuration.md)

## Thanks

Thanks to [cool-retro-term](https://github.com/Swordfish90/cool-retro-term) for the inspiration.

License: [MIT](LICENSE).
