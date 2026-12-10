---
status: active
canonical: blue-factory:docs/plans/2026-12-10-beacon-sender-binary.md
phases: [1]
branch: feat/sender-v010
ticket: blue-factory:blue-factory/t74-beacon-sender-binary
canonical-plan-id: p-01M9GRHXSS4R8T5NA6FNZZRB7S
---
# Build the beacon-sender binary, ship it in grh (t74), Phase 1

This repository carries Phase 1 of the canonical plan in blue-factory: the
crate, its CI and its release workflow.

## Code review

- beacon-sender: backend, lang:rust, unix (chosen by hand: Phase 1 creates the repository, so the tool cannot propose it; tui left out: no interactive output)
