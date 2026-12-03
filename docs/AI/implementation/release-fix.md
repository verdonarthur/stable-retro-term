# Release version recovery

The v0.2.0 draft was created for `e2981ba`, where the workspace, lockfile, and Release Please
manifest all specify 0.1.0. Release Please still had the first release's version override.
Merge commits and their branch commits also produced duplicate notes for the same PR.

## Progress

- Set the workspace, lockfile, and manifest to 0.2.0. Removed the bootstrap SHA and
  version override. Fixed the changelog links and restored the missing config change
  and breaking-change note.
- Added a release PR check for the title version, Cargo files, manifest, and latest
  changelog section. The check rejects repeated entries with distinct commit links.
- Set GitHub to squash-only merges with the PR title and an empty body. GitHub
  confirmed the new settings.
- The user deleted the old v0.2.0 tag. The unpublished draft still exists.

## Handoff

- Base is `e2981ba49aa0b5317e477ef93aaa321fa81cc2af` on `origin/main`. Worktree is
  `.worktrees/release-fix`.
- The original tagged verification reproduced the three version failures. The
  corrected files pass `cargo xtask release verify-pr --version 0.2.0` and fail
  with the stale PR's version, 0.1.0, as expected.
- `cargo xtask check` passed. The one ignored test, release packaging, GPU gate,
  and GitHub workflows did not run.
- Review and merge the correction. If PR #27 still proposes 0.1.0, close the stale
  PR. Once the new workflow is on main, require the `release-pr` check.
- Confirm v0.2.0 is still a draft with no assets. Recreate the tag at the
  corrected merge commit, set that commit as the draft target, and replace the
  draft notes with the 0.2.0 changelog section. Follow
  [release recovery](../../releasing.md#recovery) to run a rehearsal before publishing.
