---
status: active
canonical: blue-factory:docs/programmes/blue-factory/t81-sender-reaches-lan-under-launchd.md
branch: prog/blue-factory/t81-sender-reaches-lan-under-launchd
ticket: blue-factory:blue-factory/t81-sender-reaches-lan-under-launchd
---
# Let the launchd beacon-sender reach a LAN beacon host (t81)

## Evidence (macOS 26.5.2, 2026-12-11)

One unsigned C `connect()` to the LAN beacon host (192.168.1.166:443):

| run as | result |
|---|---|
| shell | connects |
| launchd job | errno 65 (no route to host) |
| launchd job, ad hoc signed `.app` with `NSLocalNetworkUsageDescription` | errno 65 |
| same, plus `AssociatedBundleIdentifiers` in the plist | errno 65 |
| same bundle through LaunchServices (`open`) | errno 65, no prompt |
| launchd job `/bin/sh -c 'conn; :'` (Apple-signed parent) | errno 65 |
| launchd job running Apple-signed `/usr/bin/nc` | connects |

Cause: macOS Local Network privacy refuses an unsigned process that launchd
runs, and nothing the agent can do grants it. Apple platform binaries are
exempt, a parent's exemption is not inherited.

## Change

When the endpoint host resolves to a private address, install also loads a
second agent, `com.greenharness.beacon-relay`: a launchd socket on
127.0.0.1:47443 that runs `/usr/bin/nc <host> <port>` per connection. The
collector sends to `https://127.0.0.1:47443` with `tls.server_name_override`
and a `Host` header set to the real host (the bridge routes on both; checked
with curl through the relay, and `otelcol validate` accepts the keys). TLS and
mTLS stay end to end between the collector and the bridge.

Uninstall removes the relay agent; status reports it; a reinstall to a public
endpoint removes a relay left by an earlier install.

`BEACON_SENDER_RELAY=on|off|auto` overrides the detection; a host that does
not resolve leaves a loaded relay alone and warns.

## Verification

Input: `beacon-sender install` of this build on the Mac, to
`https://beacon.daddyshome.fr` (192.168.1.166), launchd running both agents.
Expected: no `no route to host` in `collector.log`; the collector holds
established connections to 192.168.1.166:443 through 127.0.0.1:47443.
Actual (2026-12-11): both observed, 0 new errors after the restart.

## Code review

- beacon-sender: backend, lang:rust, unix
