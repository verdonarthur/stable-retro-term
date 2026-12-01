# Quick Settings preview performance

## Scope

- Resolve file values and the preview from one validation pass per edit.
- Reconfigure only when the effective renderer mode or font family changes. Update pane grids and IME geometry when their inputs change.
- Coalesce cheap edits on redraw. Keep the 150 ms trailing delay for edits that can allocate resources or reflow panes.
- Keep the config worker, exact draft saves and Escape checkpoint. Leave cross-mode resource caching and staged hidden pane resizes to other stories.

## Progress

- [x] Fast-forward the clean worktree to the published stack base.
- [x] Validate the exact serialized draft once per edit. Reuse the resolved preset until it changes, including for the profile label. Derive the effective preview from the validated file values.
- [x] Compare effective modes before reconfiguring. Refresh pane layout on viewport or cell changes. Use the shader's warp parameters for CPU coordinates and include pane origin in the IME cache.
- [x] Apply the latest due draft once per drawable redraw. Cancel queued previews on Escape or save. Keep the 150 ms trailing delay for font changes and incompatible modes. Suppress timer wakes while the scheduler cannot request a redraw.
- [x] Run project checks and record the handoff.

## Handoff

- Rebased `perf/settings-low` onto `35cd433` on `origin/main` in the main checkout.
- Font changes queue hidden tabs when cell metrics change. Window size and
  scale changes still lay out every tab immediately. A queued preview pauses
  hidden resize work while the scheduler can request a frame.
- The app changes are in `app.rs`, `config.rs`, `scheduler.rs` and `settings.rs`. The renderer warp comparison is in `effects.rs`. Regression tests cover exact drafts under `--plain`, equivalent modes, warp changes and preview timing. User guidance is in `docs/configuration.md`.
- `rtk proxy cargo xtask check` passed formatting, compilation, Clippy, workspace tests, actionlint and zizmor. Cargo-deny could not lock the read-only advisory cache.
- `rtk proxy cargo-deny --locked --offline --config <temporary deny.toml> check` passed all four checks with a writable copy of the advisory cache. It warned about duplicate dependency versions.
- `rtk proxy env RETRO_TERM_TEST_SOFTWARE_GPU=1 cargo test --locked -p retro-renderer --test gpu_render -- --ignored --nocapture` passed on llvmpipe Vulkan.
- Reports are in `target/xtask/check.json` and `target/xtask/logs/`, including `deny-offline.log`.
- Hardware GPU testing was unavailable because this host had no `/dev/dri` device. The interactive Wayland smoke test and settings latency measurements were not run.
