# Stage pane resizing after font changes

Font previews and applies used to synchronously walk every tab. Each changed pane
queues its PTY resize and resizes the terminal grid under the terminal lock.
With many hidden tabs, the entire walk could delay the visible frame.

- Lay out the active tab immediately with the current font metrics.
- Queue hidden tabs by stable ID. Start after 16 ms and process one tab per
  event-loop pass, at least 16 ms apart. Resolve each layout from the current
  geometry. Pause the queue during the existing settings preview debounce.
- On activation, lay out the tab before handling further input. On close,
  discard removed tabs. A window size or scale change uses the same path (changed
  later by `easy-arch-perf.md`, before: every tab at once). An invalid pane grid keeps the
  last valid PTY size.
- Verify timer pacing, replacement of pending work, and removal of queued tabs
  in the scheduler tests.

## Handoff

- Rebased onto `01ab489` on `origin/main`.
- Branch `perf/stage-pane-resize` in `.worktrees/stage-pane-resize`.
- Changed `app.rs`, `scheduler.rs`, and `tabs.rs` in `crates/app/src/`.
- Font previews and config reloads use the same staged resize path. The
  Quick Settings panel remains drawable when the window cannot fit a terminal
  cell.
- Layout keeps pane hit-testing and the IME cursor tied to a valid pane origin.
  `Session::resize` still owns the PTY and terminal grid update.
- `rtk proxy cargo xtask check` passed format, compilation, Clippy, tests,
  actionlint, and zizmor. The default dependency check could not lock the
  read-only advisory database.
  `cargo-deny --config <temporary deny.toml> --locked --offline check` passed
  with a writable copy of the existing advisory database.
- The live Wayland smoke check and ignored GPU readback test were left unrun.
- Check summary and logs are under `target/xtask/`.
