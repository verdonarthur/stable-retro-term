# Usage

Stable Retro Term runs on Linux in a native Wayland session. It does not run under X11, macOS, or Windows.

## Requirements

- A Wayland compositor, the Wayland client library, and `libxkbcommon`.
- A Vulkan loader and driver.
- A system monospace font, plus fallback fonts for the scripts you use.
- For clipboard copy and paste: a compositor that exposes `ext-data-control` or `wlr-data-control`.

## Run the AppImage

On Ubuntu 24.04 x86_64 with a native Wayland session, download the AppImage
and its `.sha256` file from [GitHub Releases](https://github.com/verdonarthur/stable-retro-term/releases).
From the download directory, substitute the release version for `X.Y.Z`.

```sh
image=retro-term-vX.Y.Z-x86_64.AppImage
sha256sum -c "$image.sha256"
chmod +x "$image"
./"$image"
```

If FUSE is unavailable, run `APPIMAGE_EXTRACT_AND_RUN=1 ./"$image"`.

## Keyboard shortcuts

These shortcuts are not sent to the shell.

| Shortcut | Action |
| --- | --- |
| Ctrl+Shift+C | Copy the selection |
| Ctrl+Shift+V | Paste (up to 8 MiB of UTF-8 text) |
| Ctrl+Shift+R | Reload the [configuration file](configuration.md) |
| Ctrl+Shift+P | Open or close the action panel |
| Ctrl+Shift+S | Open or close [Quick Settings](#settings-panel) |
| Ctrl+Shift+T | Open a tab after the active tab |
| Ctrl+Shift+W | Close the focused pane (no confirmation) |
| Ctrl+Shift+E | Split the focused pane side by side |
| Ctrl+Shift+O | Split the focused pane stacked |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Ctrl+PageDown / Ctrl+PageUp | Next / previous tab |
| Alt+PageDown / Alt+PageUp | Next / previous pane |
| Alt+Arrow | Move the focus to the adjacent pane |
| Ctrl+Shift+Arrow | Move the nearest divider by one cell |

Every other key goes to the shell. For example, Ctrl+P sends the same byte as in other terminals.

Use Up and Down to move through the action panel or context menu. Press
Enter or click to run the action. The action panel shows shortcuts beside the
actions. Choose **Keyboard shortcuts** to see the full list. Use Up and Down
to scroll. Press Escape to close.

## Mouse

- Click a pane to focus it. Click a tab to select it.
- Drag to select text in a pane.
- Right-click a pane for Copy, Paste, tab and split actions, and Quick Settings.
- The wheel scrolls the history of the pane under the pointer.

## Tabs and splits

The tab bar shows when two or more tabs are open, or always with `tabs.always_show = true`.
Set `tabs.position` to put it at the top, bottom, left, or right of the window. At the left or
right, the tabs stack vertically. The [configuration](configuration.md#keys) has the size, border,
color, and [label](configuration.md#tab-labels) keys. Quick Settings sets every tab key except the colors and the label under Tabs.

A `●` marker shows on a tab while a command runs in one of its panes. When the focused pane has no
title, the tab shows the name of the command that runs in it. The marker updates about half a second
after the terminal output changes.

A shell exit closes its pane. When the last pane closes, the window closes.

## Settings panel

Open Quick Settings from a menu or press Ctrl+Shift+S. It groups settings
under General, Terminal, Effects, Advanced, and Tabs.

| Key | Action |
| --- | --- |
| Tab | Switch category |
| Space on Profile | List, create, choose, or delete profiles |
| Space on Theme | List the built-in themes |
| Up / Down | Select a row |
| Left / Right | Change the selected row |
| Enter | Confirm a choice, or save all changes into the current profile |
| Escape or Ctrl+Shift+S | Go back, or close and restore the last saved settings |

While the panel is open, no key, text input, or mouse click reaches the shell.
The rules for saving are in [configuration](configuration.md#settings-panel).

## Images

Programs can show images with a subset of the kitty graphics protocol: raw RGBA pixels (`f=32`)
sent inline with `a=T`, with optional zlib compression (`o=z`) and chunks (`m`). Other formats,
files, animation, and support queries are not available. Terminal output never opens a file.

An image can have up to 4096 pixels on each side and 16 MiB of decoded pixels. Each pane keeps
64 MiB of images and removes the oldest first.

Programs can identify the terminal by `TERM_PROGRAM=retro-term`. To show an image logo in fastfetch,
use the `kitty` logo type:

```sh
fastfetch --logo-type kitty --logo ~/logo.png --logo-width 28 --logo-height 14
```

On a Ryoku desktop, the `ryoku-fastfetch` greeting shows images only in the terminals that it knows.
Add a `// ryoku:renderer <product>/<program>` line to the fastfetch configuration to run your own
program, which can use the `kitty` logo type when `TERM_PROGRAM` is `retro-term`.

## Known limits

- Linux with native Wayland only. Only x86_64 is tested.
- Clipboard copy and paste need `ext-data-control` or `wlr-data-control`.
- Key bindings and the ANSI palette use built-in values.
- Stable Retro Term does not watch the configuration file. Press Ctrl+Shift+R or save in the settings panel.
- Scrollback and shell settings apply to new panes and tabs only.
- The running-command marker reads `/proc` and works on Linux only. The shell must give each command its
  own process group (interactive shells do this).
- Ctrl+Shift+W closes a pane without confirmation.
- Performance against the 1.40× Alacritty phase limit is unverified for static CRT, configuration,
  tabs and splits, and the settings panel. See [performance](performance.md).
- The interactive IME check and the live smoke checks of tabs, splits, and the settings panel are still pending.
