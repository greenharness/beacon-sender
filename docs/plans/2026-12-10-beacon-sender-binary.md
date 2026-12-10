---
status: done
canonical: blue-factory:docs/plans/2026-12-10-beacon-sender-binary.md
phases: [1, 3]
branch: fix/bootout-settle
ticket: blue-factory:blue-factory/t74-beacon-sender-binary
canonical-plan-id: p-01M9GRHXSS4R8T5NA6FNZZRB7S
---
# Build the beacon-sender binary, ship it in grh (t74), Phase 1

This repository carries Phase 1 of the canonical plan in blue-factory: the
crate, its CI and its release workflow.

## Code review

- beacon-sender: backend, lang:rust, unix (chosen by hand: Phase 1 creates the repository, so the tool cannot propose it; tui left out: no interactive output)

## Implementation review

- implementation-review (opus): round 1 approve-with-changes, 6 findings. The high one was fixed (uninstall stops while the agent is loaded), and so were status exit 1 and the discard reasons. Plan deviations go to the canonical Decision log. Delta: approve-with-changes. Deliberate: the `e` in `check_endpoint` stays (low; a third round is not worth it).
- backend (sonnet): round 1 approve-with-changes (8 findings: bootout, corrupt record, symlink and mode, version check, limits, tests), all fixed or documented; Delta approve.
- lang:rust (sonnet): round 1 approve-with-changes, 7 findings: paths made lossy, u8 code, Display. Deliberate: String errors and the pub surface. Delta approve.
- unix (sonnet): round 1 approve-with-changes, 6 findings: bootout, `say()`, status exit 1, README rerun note. Delta approve. Carried: curl at 300 s (canonical Decision log).
- CI fix (Linux clippy: test helpers unused off macOS, now cfg-gated): implementation-review round 1 approve-with-changes, the one low (`e`) deliberate; the profiles carry their Delta approve.

## Phase 3 fix (v0.1.1)

The grh scratch-HOME proof showed that `launchctl print` can still list the
service right after `bootout` returns. `unload` now waits up to 10 s for
launchd to tear it down. A fake launchctl with a lag covers this; the test
failed on 0.1.0 and passes now.

### Implementation review (v0.1.1)

- implementation-review (opus): round 1 approve-with-changes. Fixed: the high (a Decision-log entry for the fix-forward), the medium (a reinstall test with a fake bootstrap that fails during the lag), and the stale doc line. Delta: approve. Deliberate: `o` names a command Output, as in the rest of the file.
- backend, lang:rust, unix (sonnet): round 1 approve-with-changes, all low: the doc line, the `Instant` import, a warning when the wait runs out, the reinstall test. Delta: approve.
