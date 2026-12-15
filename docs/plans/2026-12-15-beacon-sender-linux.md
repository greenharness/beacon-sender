---
status: active
canonical: blue-factory:docs/programmes/blue-factory/t92-beacon-sender-linux.md
branch: prog/blue-factory/t92-beacon-sender-linux
ticket: blue-factory:blue-factory/t92-beacon-sender-linux
---
# Give beacon-sender an install path on Linux (t92)

## Goal

G2: every Green Harness release declares its beacons and a central query
reports each as not installed, loaded never fired, fired or stale; the
Destination asks for beacons from every machine that sends events.

## Decision

Linux is in scope: a machine that runs Green Harness on Linux must send
beacons, or "every machine" is false.

## Change

- The service manager on Linux is a systemd user unit,
  `~/.config/systemd/user/com.greenharness.beacon-sender.service`
  (`$XDG_CONFIG_HOME`), enabled by its absolute path with `systemctl --user
  enable --now` (the user manager has its own HOME), and counted loaded while
  its ActiveState is active, activating or reloading. `ExecStart` is the pinned
  otelcol-contrib with the same config and feature gate; `Restart=always`;
  output appended to the collector log.
- No relay: macOS Local Network privacy has no Linux counterpart, so
  `BEACON_SENDER_RELAY=on` is refused there and `auto` never relays.
- otelcol-contrib 0.165.0 pins for `linux_amd64` and `linux_arm64` (sha256
  of the release's tarballs, checked 2026-12-15).
- Managed settings on Linux are read from `/etc/claude-code/`
  (`managed-settings.json`, `managed-settings.d/`); there is no MDM plist.
- `install` first checks the user manager answers (`systemctl --user
  show-environment`), so a host with no user session refuses with nothing
  written.
- The Linux refusal and its test go; `install`, `uninstall` and `status` share
  one code path with macOS, `agent.rs` dispatching on the OS.
- Tests: unit tests for the unit file's quoting and the pins; integration
  tests on Linux CI with a fake `systemctl` (install writes unit, config,
  settings; unit loaded; uninstall removes all three).

## Verification

`cargo test` on Linux and macOS CI; `cargo clippy`, `cargo fmt --check`.
