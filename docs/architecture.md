# Architecture

Stable Retro Term is a terminal emulator with a retro CRT appearance.
It reuses an existing terminal engine and focuses its own work on rendering and user experience.

## Principles

- **Resource budget.** CPU, RAM, and GPU use each stay within 1.20 times Alacritty on the same machine and workload.
  This applies to every shipped preset, including animated ones. It is the release target.
  The current development phase uses a limit of 1.40 times ([renderer baseline](decisions/05-renderer-baseline.md)).
- **Static by default.** The default CRT look is static. Animation is opt-in and must fit the same budget.
- **Reuse before build.** Terminal emulation comes from `alacritty_terminal`, not a custom parser.
- **Linux first.** Keep a practical path to macOS and Windows.

## Components

```text
          keyboard, mouse, window events
                       │
                 ┌─────▼─────┐
                 │    app    │  windows, tabs, splits, configuration
                 └──┬─────┬──┘
     input, resize  │     │  screen snapshot
              ┌─────▼──┐ ┌▼─────────┐
              │terminal│ │ renderer │  GPU text and CRT effects
              └───┬────┘ └──────────┘
                  │
            shell process (PTY)
```

| Crate | Package | Responsibility |
| --- | --- | --- |
| `crates/terminal` | `retro-terminal` | Starts shells in a PTY and keeps terminal state. |
| `crates/renderer` | `retro-renderer` | Draws terminal content and CRT effects on the GPU. |
| `crates/app` | `retro-app` | The `retro-term` binary: window, input, tabs, splits, configuration. |
| `xtask` | `xtask` | Development commands only. Never shipped. |

The terminal and renderer crates do not know about each other. The app crate connects them.

## Module map

Start here to find the file for a concern. Paths are relative to the `src` directory of each crate.

### `crates/app`

| Concern | File |
| --- | --- |
| Entry points, `State`, the event loop | `app.rs` |
| Window, renderer, and first pane at startup | `app/startup.rs` |
| Window events and what each `Action` does | `app/events.rs` |
| Pointer, selection, wheel, mouse reports | `app/mouse.rs` |
| Resize, zoom, tab bar area, pane grids | `app/resize.rs` |
| Open, focus, poll, and close panes and tabs | `app/panes.rs` |
| Scene of the active view, presentation, GPU recovery | `app/draw.rs` |
| Apply a reloaded configuration | `app/reload.rs` |
| Running commands and tab labels | `app/process_check.rs`, `app/tab_label.rs` |
| Action panel, context menu, shortcut list | `app/menu.rs`; the rows come from `SHORTCUTS` in `input/shortcuts.rs` |
| Quick Settings in the window: preview and save | `app/quick_settings.rs` |
| Input method composition | `app/ime.rs` |
| Keys to actions or terminal bytes | `input.rs`, `input/shortcuts.rs` |
| Configuration: sections, resolve, validate, reload diff, `ConfigError` | `config.rs` |
| One configuration section | `config/font.rs`, `config/colors.rs`, `config/tabs.rs`; the others are in `config.rs` |
| Optional keys of a section in a file | `config/layer.rs` |
| Bundled presets; read and save the file, `SaveError` | `config/presets.rs`, `config/file.rs` |
| Configuration worker thread | `config_io.rs` |
| Saved profiles, and what a Quick Settings save writes | `profiles.rs` |
| Quick Settings rows, dialogs, and drafts | `settings.rs` |
| Panel text and mouse targets | `panel.rs` |
| Draw the tab bar, dividers, and panels | `ui.rs` |
| Draw a terminal snapshot, cell metrics | `scene.rs` |
| Split tree of a tab; the list of tabs | `layout.rs`, `tabs.rs` |
| When to draw | `scheduler.rs` |

### `crates/terminal`

| Concern | File |
| --- | --- |
| `Session`: spawn, poll, input, resize, select, close | `session.rs` |
| Foreground command and working directory | `session/process.rs` |
| Engine events between two polls | `session/listener.rs` |
| Key, paste, and mouse encoding | `input.rs` |
| Visible grid for the renderer | `snapshot.rs` |
| PTY reader that removes image commands; decoded images | `pty.rs`, `graphics.rs` |

### `crates/renderer`

| Concern | File |
| --- | --- |
| Input types: scenes, glyphs, rectangles | `scene.rs` |
| Draw scenes into a texture | `grid.rs` |
| GPU device, window surface, present | `surface.rs` |
| CRT controls and passes | `effects.rs`, `shaders/crt.wgsl` |
| Fonts and glyphs; images; native pixel scaling | `text.rs`, `image.rs`, `upscale.rs` |

## Patterns

Use these before you add a new one.

- **Command.** Keys and menu rows produce an `Action`. `State::action` in `app/events.rs` is the only place that runs it.
- **Tables.** Shortcuts, Quick Settings rows, presets, and CRT controls are data. A new entry needs no new control flow.
- **Workers with typed messages.** Slow work runs off the window thread and answers with a message, for example
  `config_io::Request` and `Completion`, or `Event` in `app.rs`.
- **State machines as enums.** Menus and Quick Settings dialogs are enums, so an invalid state cannot exist.
- **One state, one module per concern.** The modules in `app/` add methods to `State`. They share its private fields, so
  a method lives with its concern and not with the struct.

Do not add a trait that has only one implementation.

## Common changes

| To add | Edit |
| --- | --- |
| A shortcut for an existing action | `SHORTCUTS` in `input/shortcuts.rs`, `docs/usage.md` |
| A new action | `Action` in `input.rs`, `SHORTCUTS` in `input/shortcuts.rs`, `State::action` in `app/events.rs`, `docs/usage.md` |
| A configuration key | The section type and its default in `config.rs` or `config/`, its layer in `config/layer.rs`, `Config::validate`, `assets/config.example.toml`, `docs/configuration.md`. If it applies without a restart, also `Changes` in `config.rs` and `app/reload.rs`. If the user can edit it in the window, also a Quick Settings row |
| A configuration section | The steps for a key, and an entry in `config_fields!` in `config.rs`: `appearance` for the look that a profile saves, `shared` for settings of all profiles |
| A Quick Settings row | `ROWS` in `settings.rs`. No save code: `config_io.rs` runs the save and `Store::save` in `profiles.rs` writes it |
| A theme | A file in `assets/presets/`, an entry in `config/presets.rs`, `docs/configuration.md` |
| A CRT control | The end of `CRT_CONTROLS` in `effects.rs`, because other code uses the indexes. If it moves, also `ANIMATED` and the test `level_indexes_name_their_controls`. The `Crt` struct in `shaders/crt.wgsl` in the same order, `control_category` in `settings.rs`, `docs/configuration.md` |
| A development command | A module in `xtask/src`. In `xtask/src/main.rs`: its `mod` line, its `Command` variant, and its arm in `main`. Also `docs/development.md` |

## Data flow

1. The app sends keyboard input and window size to the terminal crate.
2. The terminal crate reads shell output and updates the terminal state.
3. The app takes a snapshot of the visible screen and gives it to the renderer.
4. The renderer redraws only when something changed, or when an enabled animation needs a frame.

## Images

The terminal crate wraps the PTY reader. It removes kitty graphics commands from the shell output,
stores the decoded pixels, and writes one marker cell for each image row into the terminal grid.
The grid then scrolls and erases images like text. A snapshot replaces the markers with empty cells
and lists the visible image rows.

The renderer draws an image over the cell backgrounds and below the text, menus, and cursor.
The CRT pass and native pixel scaling apply to images too. The GPU keeps only the textures of the
current frame.

## Window controls and effects

The app shows tabs, pane dividers, menus, and Quick Settings in the terminal
window. Menus share the same commands as keyboard shortcuts. Quick Settings
edits the TOML configuration and applies changes when saved.

The CRT pass processes the terminal image after text rendering. Animated
effects request timed frames. Custom effect levels use a blurred quarter-size copy
of the scene for bloom and frame reflections. It is updated only when the scene
changes. Burn-in uses prior frames to simulate phosphor
persistence. The plain theme sends the terminal image directly to the window.
