//! The launchd agent that keeps the collector running (macOS).

use std::path::Path;
use std::time::{Duration, Instant};

use crate::paths::{LABEL, RELAY_LABEL, RELAY_PORT};
use crate::util;

const LAUNCHCTL_LIMIT: Duration = Duration::from_secs(20);

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The plist: absolute paths, run at load, kept alive, output to the log.
pub fn render(otelcol: &Path, config: &Path, log: &Path) -> String {
    let args = [
        otelcol.to_string_lossy().into_owned(),
        format!("--config={}", config.to_string_lossy()),
        "--feature-gates=+stanza.synchronousLogEmitter".to_string(),
    ];
    let program: String = args
        .iter()
        .map(|a| format!("    <string>{}</string>\n", xml(a)))
        .collect();
    let log = xml(&log.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{program}  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#
    )
}

/// The relay plist: launchd listens on loopback and runs Apple's own `nc` per
/// connection, to `host:port`. macOS Local Network privacy refuses an unsigned
/// binary that launchd runs (errno 65 on a LAN address, t81) but not an Apple
/// platform binary, so the collector reaches the LAN through this.
pub fn render_relay(host: &str, port: u16, log: &Path) -> String {
    let (host, port) = (xml(host), port);
    let log = xml(&log.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{RELAY_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>/usr/bin/nc</string>
    <string>--</string>
    <string>{host}</string>
    <string>{port}</string>
  </array>
  <key>StandardErrorPath</key>
  <string>{log}</string>
  <key>inetdCompatibility</key>
  <dict>
    <key>Wait</key>
    <false/>
  </dict>
  <key>Sockets</key>
  <dict>
    <key>Listeners</key>
    <dict>
      <key>SockNodeName</key>
      <string>127.0.0.1</string>
      <key>SockServiceName</key>
      <string>{RELAY_PORT}</string>
    </dict>
  </dict>
</dict>
</plist>
"#
    )
}

fn uid() -> Result<String, String> {
    let ran = util::run(Path::new("/usr/bin/id"), &["-u"], LAUNCHCTL_LIMIT)?;
    let id = ran.stdout.trim().to_string();
    if ran.ok() && !id.is_empty() {
        Ok(id)
    } else {
        Err("cannot read the user id (id -u)".into())
    }
}

fn service(label: &str) -> Result<String, String> {
    Ok(format!("gui/{}/{label}", uid()?))
}

/// How long launchd may take to tear a service down after `bootout` returns:
/// `launchctl print` can still show it for a moment (seen 2026-12-10), and a
/// `bootstrap` in that window fails.
const SETTLE: Duration = Duration::from_secs(10);

/// Unload the agent if it is loaded, then wait until launchd no longer lists
/// it, at most `SETTLE` (plus one last `launchctl print`). A failed bootout
/// (not loaded) is ignored; the caller checks `is_loaded` when it must be
/// gone, and a stderr line says when the wait ran out.
pub fn unload(label: &str) -> Result<(), String> {
    let _ = util::run_named("launchctl", &["bootout", &service(label)?], LAUNCHCTL_LIMIT); // not loaded is fine
    let deadline = Instant::now() + SETTLE;
    while is_loaded(label) {
        if Instant::now() >= deadline {
            crate::say(&format!(
                "beacon-sender: warning: launchd still lists {label} {} s after bootout",
                SETTLE.as_secs()
            ));
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

/// Replace whatever is loaded under the label with `plist`.
pub fn load(plist: &Path, label: &str) -> Result<(), String> {
    unload(label)?;
    let domain = format!("gui/{}", uid()?);
    let ran = util::run_named(
        "launchctl",
        &["bootstrap", &domain, &plist.to_string_lossy()],
        LAUNCHCTL_LIMIT,
    )?;
    if ran.ok() {
        Ok(())
    } else {
        Err(format!(
            "launchctl bootstrap exited {}: {}",
            ran.code,
            ran.stderr.trim()
        ))
    }
}

/// Whether launchd knows the label, through `launchctl print`.
pub fn is_loaded(label: &str) -> bool {
    let Ok(service) = service(label) else {
        return false;
    };
    util::run_named("launchctl", &["print", &service], LAUNCHCTL_LIMIT)
        .map(|r| r.ok())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_relay_plist_listens_on_loopback_and_runs_nc() {
        let p = render_relay("b.example", 443, Path::new("/s/collector.log"));
        assert!(p.contains("<string>com.greenharness.beacon-relay</string>"));
        assert!(p.contains("<string>/usr/bin/nc</string>\n    <string>--</string>\n    <string>b.example</string>\n    <string>443</string>"));
        assert!(p.contains("<string>127.0.0.1</string>"));
        assert!(p.contains("<string>47443</string>"));
        assert!(p.contains("<key>Wait</key>\n    <false/>"));
    }

    #[test]
    fn the_plist_names_the_label_the_argv_and_the_log() {
        let p = render(
            Path::new("/s/otelcol-contrib"),
            Path::new("/s/a&b.yaml"),
            Path::new("/s/collector.log"),
        );
        assert!(p.contains("<string>com.greenharness.beacon-sender</string>"));
        assert!(p.contains("<string>/s/otelcol-contrib</string>"));
        assert!(p.contains("<string>--config=/s/a&amp;b.yaml</string>"));
        assert!(p.contains("<string>--feature-gates=+stanza.synchronousLogEmitter</string>"));
        assert!(p.contains("<key>KeepAlive</key>\n  <true/>"));
        assert_eq!(p.matches("<string>/s/collector.log</string>").count(), 2);
    }
}
