# Cache CRT resources across mode switches

## Scope

- Apply effect-only changes to the existing grid. Keep font validation and the compatible CRT update predicate.
- Create CRT resources on the first CRT draw. Keep one scene target at the current size and release persistence textures on bypass, disable, or resize.
- Verify the existing project checks and extend GPU readback to cover mode switches and history resets.

## Implementation

- [x] Store the effective mode in the grid. The surface exposes that mode for pointer mapping, IME placement, and effect scheduling. An effect-only settings change reuses the fill pipeline, fill buffer, font state, and glyph atlas. A font family change still validates the family before replacing the grid.
- [x] Create the CRT pipeline, sampler, and uniform buffer on the first CRT draw. Create the persistence pipeline on the first draw with burn-in. Cache these for the life of the grid and reuse a single scene texture and its bind group across same-size switches. This retains one full-size color texture while CRT is bypassed, trading memory for faster re-enable.
- [x] Keep two full-size history textures only during active burn-in. Release them on bypass, burn-in disable, resize, or surface recreation. The next burn-in draw starts with fresh history. Resize also drops the old scene texture. A new device or surface format creates a fresh grid.
- [x] Keep the medium story's compatibility predicate. Compatible updates retain history and apply uniforms in place.
- [x] Extend GPU readback to compare Plain, Static CRT, and Animated CRT across switches and to verify burn-in reset on bypass, disable, and resize.

## Handoff

- Base `c51711561932178a0c1f637ab4615422d99cc769` on `perf/settings-medium` (PR #22). Branch `perf/cache-crt-mode`.
- Worktree `/home/arthur/.t3/worktrees/retro-term/t3-2370fb73-fb5cea1675d3e261`.
- Renderer changes are in `crates/renderer/src/lib.rs` and `crates/renderer/src/effects.rs`. Readback coverage is in `crates/renderer/tests/gpu_render.rs`.
- `rtk proxy cargo xtask check` passed formatting, compilation, Clippy, workspace tests, actionlint, and zizmor. Its deny step could not lock the read-only advisory cache.
- `rtk proxy cargo-deny --locked --offline --config <temporary deny.toml> check` passed advisories, bans, licenses, and sources with a writable copy of the cached database. It reported duplicate dependency versions as warnings.
- `rtk proxy env RETRO_TERM_TEST_SOFTWARE_GPU=1 cargo test --locked -p retro-renderer --test gpu_render -- --ignored --nocapture` passed on llvmpipe Vulkan. The hardware GPU run, interactive Wayland smoke test, device loss injection, and live performance measurement were not run. This environment had no `/dev/dri` device.
- Check reports are in `target/xtask/check.json` and `target/xtask/logs/`, including `deny-offline.log`.
