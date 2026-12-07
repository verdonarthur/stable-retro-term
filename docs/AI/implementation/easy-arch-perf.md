# Easy architecture and performance fixes

## Context

A read-only scan found small architecture and performance improvements. This plan applies the
Easy items that hold up in the code. Budget: CPU, RSS and GPU stay within 1.20x Alacritty for
release (dev gate 1.40x); see [performance](../../performance.md) and
[renderer baseline](../../decisions/05-renderer-baseline.md).

Key files: `Cargo.toml`, `crates/app/src/{app,scene,settings,layout,tabs,config}.rs`,
`crates/renderer/src/{scene,lib,effects}.rs`, `crates/terminal/src/session.rs`,
`.github/workflows/ci.yml`, `assets/config.example.toml`.

## Decisions

- D1 (user): `[profile.release]` sets `lto = "thin"` only. Codegen units, `panic = "unwind"`,
  `strip` and `debug` keep the Cargo defaults. `panic = "unwind"` is required because
  `Session` turns a worker panic into `SessionError::WorkerPanicked`. The shipped binary changes,
  so the perf gate must run again on the GPU host.
- D2 (user): a window size or scale change lays out the active tab immediately and queues the
  hidden tabs with `HiddenResizes::replace`, as a tab bar change does. Activation already lays
  out a queued tab before its first frame. `stage-pane-resize.md` records the new rule.
- D3: the ignored GPU readback tests run with the command in `docs/development.md` when a display
  is available.
- D4: item 5 (skip resize work on focus events) is dropped. The gain is small, and the resize also
  clears the scheduler's occlusion state.
- D5 (user): no lock change for main-file saves (one config worker already serializes saves in
  one process). When `hard_link` fails with an error other than `AlreadyExists`, the new file is
  created with `create_new`, written, and synced; the temp file is removed. A non-atomic write is
  accepted for a new file. It never overwrites an existing file.
- D6: CI `package` installs the prebuilt cargo-dist archive of the pinned version and checks a
  pinned sha256 from the official release checksum file. The job gets `Swatinem/rust-cache` with
  the same pinned SHA as the `check` job. `release.yml` does not change.
- D7: `[profile.dev.package."*"] opt-level = 2`.
- Item 6: reply batching only. Alacritty's `Term` has no mode-change hook, so the keyboard modes
  are not mirrored in an atomic.
- Item 7: no key-encoding change. `snapped_cursor` indexes by `row * columns + column` and checks
  the position; it keeps the scan as a fallback because tests build sparse snapshots.
- Item 9: the example comment reads: `# Built-in preset, for example "static-crt" (default),
  "plain", "default-amber" or "animated-crt" (experimental). See docs/configuration.md for all
  presets. Keys below override the preset.`

## Steps (one commit each)

1. `build`: add `[profile.release] lto = "thin"` with a comment (`Cargo.toml`).
2. `perf(app)`: `State::resize` uses the staged hidden-tab path on geometry changes
   (`app.rs`); update `stage-pane-resize.md`.
3. `perf`: merge horizontal runs of same-color background fills in `pane_scene`
   (`app/src/scene.rs`); sRGB-to-linear lookup table in `Rgb::linear`
   (`renderer/src/scene.rs`). Tests: run merge, row break, color break; table equals formula.
4. `refactor`: named CRT level indexes in `effects.rs`; key-based `category` in `settings.rs`.
   Test: control categories stay the same.
5. `perf(terminal)`: `Session::poll` sends all replies in one `Msg::Input`.
6. `perf(app)`: `Layout::contains`; `Tabs::tab_of` uses it; `is_visible` checks the active tab;
   direct cursor-cell lookup. Tests for `contains`.
7. `fix(config)`: `write_atomic` falls back to `create_new` when hard links fail. Tests: the
   fallback creates a new file and refuses an existing one.
8. `test(app)`: `PRESETS` matches `assets/presets/`; fix the example comment.
9. `ci`/`build`: prebuilt dist + rust-cache in `package`; dev dependency `opt-level = 2`.

## Verify

```sh
cargo xtask check
cargo test --locked -p retro-renderer --test gpu_render -- --ignored --nocapture
```

The perf suite needs the dedicated GPU host and is not run here.

## Out of scope

Normal and High effort scan items; the Ctrl+key bug on non-Latin layouts; removing the `check`
step from `cargo xtask check`; item 5; the atomic keyboard modes; key-encoding allocations;
lock changes for main-file saves; `release.yml`.

## Handoff

- Base: 231f0b6 on main (origin/main did not move)
- Worktree: T3 worktree, branch `easy-arch-perf`
- Changed files:
  - Item 1: `Cargo.toml`
  - Item 2: `crates/app/src/app.rs`, `docs/AI/implementation/stage-pane-resize.md`
  - Item 3: `crates/app/src/scene.rs`, `crates/renderer/src/scene.rs`
  - Item 4: `crates/renderer/src/effects.rs`, `crates/app/src/settings.rs`
  - Item 6: `crates/terminal/src/session.rs`
  - Item 7: `crates/app/src/{layout,tabs,scene}.rs`, `crates/app/tests/layout.rs`
  - Item 8: `crates/app/src/config.rs`
  - Item 9: `crates/app/src/config.rs`, `assets/config.example.toml`
  - Item 10: `.github/workflows/ci.yml`, `Cargo.toml`
- Decisions and deviations: as listed above. `Node::contains` already existed; `Layout::contains`
  uses it, and `set_focus` now calls `Layout::contains`. `layout_all_tabs` and `resize` share the
  new `queue_hidden_tabs`. The dist sha256 is pinned in `ci.yml` and must change with `dist` in
  `tools.toml`.
- Commands run and results:
  - `cargo xtask check`: fmt, check, clippy, test, actionlint, zizmor passed. deny failed on
    RUSTSEC-2026-0649 and RUSTSEC-2026-0650 (serde_json 1.0.154). `Cargo.lock` is unchanged from
    main, so this failure exists on main too.
  - `cargo test --locked -p retro-renderer --test gpu_render -- --ignored --nocapture`: passed
    (Wayland display available).
- Not run, and why: perf suite (needs the dedicated GPU host). It must run again because the
  release binary changes (thin LTO) and the drawing path changes.
- Artifacts: target/xtask/
- Blockers and next step: update serde_json in a separate change to clear the deny step; run the
  perf gate on the GPU host.
