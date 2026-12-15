# Changelog

## v0.2.0

- `install`, `uninstall` and `status` work on Linux (blue-factory t92). The
  collector runs as the systemd user unit
  `com.greenharness.beacon-sender.service` (`Restart=always`), enabled with
  `systemctl --user enable --now`. otelcol-contrib 0.165.0 is pinned for
  `linux_amd64` and `linux_arm64`. Managed settings are read from
  `/etc/claude-code/`. There is no relay on Linux, and
  `BEACON_SENDER_RELAY=on` is refused there. `install` refuses, with nothing
  written, when the systemd user manager does not answer.

## v0.1.2

- A LAN beacon host is reached through a relay (blue-factory t81). Under
  launchd, macOS Local Network privacy refuses an unsigned binary: every send
  from otelcol-contrib failed with `dial tcp 192.168.x.x:443: no route to host`,
  while the same config run from a shell delivered. Apple's own binaries are
  exempt, so when the endpoint's host resolves to a private address, `install`
  also loads the agent `com.greenharness.beacon-relay`: launchd listens on
  127.0.0.1:47443 and runs `/usr/bin/nc host port` per connection. The
  collector sends to that port, with the real host as TLS server name and
  `Host` header, so TLS and mTLS stay end to end.
- `uninstall` removes the relay, a reinstall to a public endpoint removes a
  stale one, and `status` reports `relay`. `BEACON_SENDER_RELAY=on|off`
  overrides the detection.
- Beacons sent while the host was unreachable were dropped by the collector,
  not queued (otelcol treats the dial failure as permanent here); they are not
  re-sent.

## v0.1.1

- `uninstall` and `install` wait for launchd to tear the agent down after
  `launchctl bootout`, up to 10 s. Before this, `launchctl print` could
  still list the service right after bootout. `uninstall` then stopped with
  "still loaded" and exit 1, and a reinstall's `bootstrap` could fail. This
  was seen in the grh scratch-HOME proof (blue-factory t74).

## v0.1.0

First release (blue-factory t74). It is the opt-in route of ADR-0101
(`beacon.consent`).

- `beacon-sender install` does five things:
  - fetches otelcol-contrib 0.165.0, pinned by sha256;
  - writes a collector config that reads greenbelay's beacon spool and sends
    it over OTLP/HTTP. It caps a request at 2,000 beacons and bounds the
    persistent queue at 100,000;
  - loads a launchd agent;
  - writes `GREENBELAY_BEACONS=on` and `GREENBELAY_BEACONS_ENDPOINT` into the
    Claude Code user settings;
  - refuses where managed settings set or forbid an endpoint.
- `beacon-sender uninstall` removes all of it, settings included.
- `beacon-sender status` prints JSON (`state`: present, absent or partial).
- macOS only. On Linux, `install` exits 1 and writes nothing.
