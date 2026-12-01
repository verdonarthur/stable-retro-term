# Settings performance

## Scope

- Update uniforms on a compatible active CRT path. Keep the 150 ms Quick Settings preview timer.
- Draw Quick Settings without taking terminal snapshots. Keep PTY polling, replies, title changes, and exit handling active.
- Read and parse settings on open or reload and save drafts on a config worker. Apply renderer and PTY changes on the window thread.

## Implementation and progress

- [x] Add `RenderMode::can_update_crt` and use it from `GridRenderer::update_crt`. `SurfaceRenderer::reconfigure` also checks that the font family is the same. Successful updates retain the text system, atlas, fill pipeline, CRT pipelines, and targets. The surface mode drives coordinate mapping and effect scheduling. Device recovery uses the applied config.
- [x] Use the current rebuild path for Plain ↔ CRT and zero ↔ nonzero burn-in. The mode predicate is available to the next story for changes that can share one redraw.
- [x] Draw a separate scene for settings loading, categories, profiles, and read-only errors. Use the same CRT draw path. Suspend cursor blink and skip terminal output redraws while covered. Closing settings refreshes the terminal and IME cursor from the current pane state.
- [x] Serialize config requests and deliver results through the winit event proxy. Retain one follow-up reload during repeated shortcuts. Ignore canceled opens and read again for a reopened panel. Enter validates and saves the exact draft. While saving, suspend editor input and defer Escape until the save finishes. On success, set the new Escape checkpoint. On failure, keep the draft and show the error, or restore the checkpoint and show the error if Escape was requested. Finish any accepted save after the window loop exits.
- [x] Add regression cases for CRT compatibility, GPU readback and burn-in history, tiny settings scenes, and ordered config I/O with a conflicting write.

## Handoff

- Base `32631300ace8426adf3bb692d03c6c959a4bfa4e` on `origin/main`. Branch `perf/settings-medium`.
- Worktree `/home/arthur/.t3/worktrees/retro-term/t3-17b61b6d-fae45b3ef39e7d42`.
- Changed files include `app.rs`, `config.rs`, `config_io.rs`, `lib.rs`, `settings.rs`, and `ui.rs` in the app. The renderer changes are in `effects.rs` and `lib.rs`. The config classification and GPU regressions extend the existing integration tests.
- `rtk proxy cargo xtask check` passed formatting, compilation, Clippy, workspace tests, actionlint, and zizmor. Its deny step could not lock the read-only advisory database. The summary and logs are in `target/xtask/check.json` and `target/xtask/logs/`.
- `rtk proxy cargo-deny --locked --offline --config <temporary deny.toml> check` passed advisories, bans, licenses, and sources with a writable copy of the cached database. It reported duplicate dependency versions as warnings.
- `rtk proxy env RETRO_TERM_TEST_SOFTWARE_GPU=1 cargo test --locked -p retro-renderer --test gpu_render -- --ignored --nocapture` passed on llvmpipe Vulkan. The native hardware GPU run and interactive Wayland smoke test were not run. The host had no `/dev/dri` device.
- Caching resources across incompatible mode transitions and coalescing compatible settings edits on redraw are follow-up stories.
