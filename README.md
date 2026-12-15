# beacon-sender

Sends greenbelay's beacons (`~/.claude/greenbelay/beacons.jsonl*`) to an
OTLP/HTTP endpoint. It is the opt-in route of ADR-0101 (`beacon.consent`):
installing it by name is the consent. It is an experimental grh part, so
`grh install --all` never installs it.

```sh
BEACON_SENDER_ENDPOINT=https://beacons.example.org \
BEACON_SENDER_CLIENT_CERT=~/.config/mtls/client.crt \
BEACON_SENDER_CLIENT_KEY=~/.config/mtls/client.key \
  grh install beacon-sender
```

You can also run it on its own:
`beacon-sender install --endpoint URL [--client-cert PATH --client-key PATH]`.
The certificate is optional, and a flag wins over its environment variable.
The first install downloads otelcol-contrib, about 100 MB. grh shows the
binary's output only once it exits, so the install is quiet for a while.

## What install does

`install` does these steps, in this order:

1. It refuses (exit 3, nothing written) where managed settings set or
   forbid an endpoint. It reads `managed-settings.json` and
   `managed-settings.d/*.json` in `/Library/Application Support/ClaudeCode/`,
   and the `com.anthropic.claudecode` managed-preferences plist. That means
   any managed `env` that sets `GREENBELAY_BEACONS_ENDPOINT`, sets
   `GREENBELAY_BEACONS` to anything but `on`, or sets
   `OTEL_SDK_DISABLED=true`. A managed source that cannot be read also
   refuses.
2. It also refuses (exit 3) where your user settings already hold a
   `GREENBELAY_BEACONS_ENDPOINT` or `GREENBELAY_BEACONS` that it did not
   write. That value is yours, and it is left as it is.
3. It writes `install.json`, its record, under
   `~/.local/state/beacon-sender/` (or `$XDG_STATE_HOME`).
4. It fetches otelcol-contrib 0.165.0 and checks its sha256 before
   unpacking.
5. It writes `collector.yaml`, with these settings:
   - filelog reads the spool;
   - file storage and the persistent queue live under `storage/`;
   - requests are capped at 2,000 beacons;
   - the queue is bounded at 100,000 beacons and blocks when full, so the
     spool ring is the buffer;
   - retries are unlimited.

   The config is checked with `otelcol-contrib validate`.
6. It loads the launchd agent `com.greenharness.beacon-sender`. On Linux it
   writes the systemd user unit `com.greenharness.beacon-sender.service`
   under `~/.config/systemd/user/` (`$XDG_CONFIG_HOME`) and runs
   `systemctl --user enable --now` on it; before step 3 it checks that
   `systemctl --user show-environment` answers, and refuses with nothing
   written when it does not. Linux reads managed settings from
   `/etc/claude-code/` and has no relay. On macOS, when the
   endpoint's host resolves to a private (LAN) address it first loads a
   second agent, `com.greenharness.beacon-relay`: macOS Local Network privacy
   refuses an unsigned binary run by launchd (errno 65, "no route to host"),
   and Apple's `/usr/bin/nc` is exempt. The relay listens on
   `127.0.0.1:47443` and runs `nc host port` for each connection; the
   collector sends there with the real host as TLS server name and `Host`
   header, so TLS stays end to end. `BEACON_SENDER_RELAY=on|off` overrides
   the detection.
7. Last, it writes `GREENBELAY_BEACONS=on` and
   `GREENBELAY_BEACONS_ENDPOINT` into `~/.claude/settings.json` (or
   `$CLAUDE_CONFIG_DIR`).

A failed install says `partial install`. Run `install` again, or
`uninstall`.

## Uninstall

`beacon-sender uninstall` unloads and removes the agent, and removes the two
settings keys it wrote. It also removes the state dir, which drops two
things:

- unsent queued beacons;
- the filelog offsets. A later install therefore sends again what is still
  in the spool.

The spool itself is never touched.

## Status

`beacon-sender status` prints JSON:

- `state`: `present`, `absent` or `partial`;
- `config`, `agent.file`, `agent.loaded`, `settings`, `otelcol`, `endpoint`;
- `managed_conflict`.

It exits 0 in every state.

## Limits in 0.1.0

- Linux (0.2.0) is tested against a fake `systemctl` on CI, not against a
  real systemd user session. The unit runs only while you are logged in,
  unless you run `loginctl enable-linger $USER`; `install` does not do that.
- Only the x86_64 macOS path has run end to end. The arm64 otelcol pin is
  checked, but it has not been run.
- Server-managed settings (claude.ai console) leave no local file, so they
  are not checked.
- A running collector is not stopped when managed policy changes later.
  `status` reports `managed_conflict` when that happens.
  - A managed "off" stops greenbelay writing new beacons.
  - A managed endpoint does not stop this collector, so run
    `beacon-sender uninstall` when `managed_conflict` is true.

- There is no lock, so do not run two installs, or an install and an
  uninstall, at the same time.
- An interrupted `uninstall` is safe to run again, and the second run
  finishes the job.

Exit codes: 0 done, 1 failed, 2 usage, 3 refused.
