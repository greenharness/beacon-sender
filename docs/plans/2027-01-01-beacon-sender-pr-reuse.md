---
status: done
branch: prog/follow-ups/f543-beacon-sender-pr-reuse
repos: [beacon-sender]
adrs: [ADR-0110, ADR-0080]
ticket: decisions:follow-ups/f543-beacon-sender-pr-reuse
plan-id: p-01MB815CJY2YBS9WW9XQ3EDJ4N
---
# beacon-sender pull-request reuse

## Review panel

📍 beacon-sender · 495 words · next: Phase 1: land the workflow. Panel: backend, lang:rust, tui, unix (sonnet-5-6).
**Verdicts:** 4 approve-with-changes; 0 carried; words 254 → 495 (×1.95).
👉 **Decide:** none (ticket drive, ADR-0080): approve if porting vault's PR reuse, with macos never reused, is the bet.
**Changed by review:** key provisioning before merge; sign needs macos; gate line carries toolchain versions.
**Round 2:** backend approve-with-changes, 3 carried; codex: not installed.

## Picture

```
 PR head, tree T: test (ubuntu) records ci-main-rust;  macos runs always
      | merge, up to date
 main M, tree T: test reuses the PR run, skips fmt/clippy/test
      | sign job signs ci-main-rust (ci@main)
```

The picture shows a pull request recording its test run and main reusing it before signing.

## Goal

beacon-sender is `maintenance` (no `greengate.conf`). Its `ci` workflow adopts the
pull-request reuse as vault-transit-unseal-operator's `ci.yaml` has it
(f343, vault#20 and #21): main reuses the merged pull request's same-tree
`test` run and signs `ci-main-rust`.

## Non-goals

- No `release.yaml` change; no release.
- No change in greengate or greensummit.

## Code review
- beacon-sender: platform (only CI YAML and a signer line; no Rust code)

## Behaviour

`ci.yaml` splits the `rust` matrix. Its header comment gives the stop switch:
`gh variable set CI_PR_PROOF_REUSE --body off -R greenharness/beacon-sender`.

Job `test` (ubuntu, no `name:`, since reuse matches `github.job`; permissions
`contents`, `actions`, `checks`, `pull-requests`: read) has a `mode` step that
limits reuse and record to `maintenance`, and a `gate` step (`set -euo pipefail`)
that builds the one line both calls take:
`ci-main-rust=cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test # <rustc -V>, <cargo clippy -V>`
(a failed lookup writes `unread in run $GITHUB_RUN_ID`, so nothing matches it).
On a push to `refs/heads/main` only (never `workflow_dispatch`) it reuses the
merged PR's passing leg (`greensummit/reuse` v2.1.0, sha
`7e00ef11a4cbc01c9c45738d7da7ea7f94f99984`, guarded by
`vars.CI_PR_PROOF_REUSE != 'off'`, `timeout-minutes: 2`, `continue-on-error`),
skipping fmt, clippy and test. On a pull request, a last `record` step
(`continue-on-error`) records the gate. A `Summary` step (`!cancelled()`)
writes the reuse result, or why the checks ran (pull request, reuse off, reuse
step outcome), to `$GITHUB_STEP_SUMMARY`.

Job `macos` (`macos-15-intel`) runs the same three checks every time, never
reused. Job `sign` (main push only; `needs: [test, macos]`, since macOS-only
code never runs on ubuntu; `contents: write`) signs `ci-main-rust` with the
`ci@main` key, secret `ATTEST_SIGNING_KEY`, public line in
`.github/allowed_signers`. It goes red unless the note reached origin, with an
`::error::` naming the sign status and a `next:` line (check the secret and the
`ci@main` line, then re-run).

## Phases

### Phase 1: the workflow

Touches `.github/workflows/ci.yaml`, `.github/allowed_signers` and `AGENTS.md` (regenerated greengate block).

Before merge the agent generates one ed25519 key in a subshell (`umask 077`,
temp dir removed by `trap`), sets it with
`gh secret set ATTEST_SIGNING_KEY -R greenharness/beacon-sender < "$d/key"` and
commits the `ci@main namespaces="greensummit" <key.pub>` line. It also reads
main's branch protection and rulesets: a required `rust (ubuntu-latest)` or
`rust (macos-15-intel)` becomes `test` and `macos`.

## Verification

- `actionlint .github/workflows/ci.yaml`: no output, exit 0 (observed on the final tree).
- PR run: `test` runs the three checks and records the gate; `sign` is skipped.
- Main push after an up-to-date merge: the summary says `reused test from run <id>`;
  fmt, clippy and test are skipped in `test`; `macos` runs all three; `sign` is
  green and `refs/notes/greensummit` on origin holds `ci-main-rust` for the tree.
- `workflow_dispatch` on main: `test` runs all three checks.

- Observed before the push: `gh secret list -R greenharness/beacon-sender` shows `ATTEST_SIGNING_KEY`; main has no branch protection (API 404) and no ruleset, so no required check is renamed.
- The PR run, the main push and `greensummit explain` on the note are read in the PR and the ticket's Resolution.

## Implementation review

- implementation-review: approve-with-changes; plan verification and Phase 1's AGENTS.md line fixed here.
- platform: approve-with-changes; macos `timeout-minutes: 30` and a sha-pinned checkout in `sign` fixed; delta approve.

## Your steps

none.

## Full reviews (reference)

Round 1: backend, lang:rust, tui, unix: approve-with-changes (all 15 findings applied: key provisioning, job permissions, gate line and mode guard, sign needs macos, summary step, sign error text, stop switch, check names). Round 2 backend: approve-with-changes (3 carried into implementation: verify the note with `greensummit explain`, draw macos in the picture, rename of required checks moot since main has no protection).

<!-- panel: repos=beacon-sender adds= reviewers=backend,lang:rust,tui,unix body-sha=951be26c4fa8 -->
