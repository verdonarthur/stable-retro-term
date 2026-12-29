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
persistence. The plain profile sends the terminal image directly to the window.
