# Changelog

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
