//! The service that keeps the collector running: a launchd agent on macOS, a
//! systemd user unit on Linux.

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

/// What the service manager is called in messages.
pub fn manager() -> &'static str {
    if cfg!(target_os = "linux") {
        "systemd user unit"
    } else {
        "launchd agent"
    }
}

/// One `ExecStart` word, quoted for systemd: `%` and `$` are expanded in unit
/// files, so they are doubled; the word is wrapped in double quotes.
fn unit_word(s: &str) -> String {
    let escaped = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{escaped}\"")
}

/// The systemd user unit: absolute paths, restarted whenever it stops, output
/// appended to the log, started at login (`default.target`).
pub fn render_unit(otelcol: &Path, config: &Path, log: &Path) -> String {
    let exec = [
        otelcol.to_string_lossy().into_owned(),
        format!("--config={}", config.to_string_lossy()),
        "--feature-gates=+stanza.synchronousLogEmitter".to_string(),
    ]
    .iter()
    .map(|a| unit_word(a))
    .collect::<Vec<_>>()
    .join(" ");
    let log = log.to_string_lossy().replace('%', "%%");
    format!(
        "[Unit]\nDescription=beacon-sender: sends greenbelay's beacons to an OTLP endpoint\n\n[Service]\nExecStart={exec}\nRestart=always\nRestartSec=5\nStandardOutput=append:{log}\nStandardError=append:{log}\n\n[Install]\nWantedBy=default.target\n"
    )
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
    let host = xml(host);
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

const SYSTEMCTL_LIMIT: Duration = Duration::from_secs(30);

/// `systemctl --user <args>`.
fn systemctl(args: &[&str]) -> Result<util::Ran, String> {
    let mut all = vec!["--user"];
    all.extend_from_slice(args);
    util::run_named("systemctl", &all, SYSTEMCTL_LIMIT)
}

fn unit(label: &str) -> String {
    format!("{label}.service")
}

/// Whether the service manager can be driven at all; checked before install
/// writes anything. launchd needs nothing; systemd needs a user session.
pub fn preflight() -> Result<(), String> {
    if !cfg!(target_os = "linux") {
        return Ok(());
    }
    match systemctl(&["show-environment"]) {
        Ok(r) if r.ok() => Ok(()),
        Ok(r) => Err(format!(
            "the systemd user manager does not answer (systemctl --user exited {}: {}); log in to a session with systemd --user, then run again",
            r.code,
            r.stderr.trim()
        )),
        Err(e) => Err(format!(
            "{e}; beacon-sender needs systemd (systemctl --user) on Linux"
        )),
    }
}

/// The command that stops a service by hand, for an error message.
pub fn stop_hint(label: &str) -> String {
    if cfg!(target_os = "linux") {
        format!("systemctl --user disable --now {}", unit(label))
    } else {
        format!("launchctl bootout gui/$(id -u)/{label}")
    }
}

/// After a unit file was removed, let systemd forget it. A no-op on macOS.
pub fn forget() {
    if cfg!(target_os = "linux") {
        let _ = systemctl(&["daemon-reload"]); // best effort: the file is gone either way
    }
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
    if cfg!(target_os = "linux") {
        let _ = systemctl(&["disable", "--now", &unit(label)]); // not loaded is fine
        return Ok(());
    }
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
    if cfg!(target_os = "linux") {
        let ran = systemctl(&["daemon-reload"])?;
        if !ran.ok() {
            return Err(format!(
                "systemctl --user daemon-reload exited {}: {}",
                ran.code,
                ran.stderr.trim()
            ));
        }
        // The absolute path, not the name: the user manager has its own idea of
        // HOME and XDG_CONFIG_HOME, and `enable <path>` links the file in.
        let ran = systemctl(&["enable", "--now", &plist.to_string_lossy()])?;
        return if ran.ok() {
            Ok(())
        } else {
            Err(format!(
                "systemctl --user enable --now {} exited {}: {}",
                plist.display(),
                ran.code,
                ran.stderr.trim()
            ))
        };
    }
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
    if cfg!(target_os = "linux") {
        // Loaded means started and not stopped: a unit between restarts
        // ("activating") still counts, `is-active` would say no.
        return systemctl(&["show", "--property=ActiveState", "--value", &unit(label)])
            .map(|r| r.ok() && matches!(r.stdout.trim(), "active" | "activating" | "reloading"))
            .unwrap_or(false);
    }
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
    fn the_relay_file_listens_on_loopback_and_runs_nc() {
        let p = render_relay("b.example", 443, Path::new("/s/collector.log"));
        assert!(p.contains("<string>com.greenharness.beacon-relay</string>"));
        assert!(p.contains("<string>/usr/bin/nc</string>\n    <string>--</string>\n    <string>b.example</string>\n    <string>443</string>"));
        assert!(p.contains("<string>127.0.0.1</string>"));
        assert!(p.contains("<string>47443</string>"));
        assert!(p.contains("<key>Wait</key>\n    <false/>"));
    }

    #[test]
    fn the_unit_names_the_argv_the_restart_and_the_log() {
        let u = render_unit(
            Path::new("/s/o tel/otelcol-contrib"),
            Path::new("/s/a%b$c.yaml"),
            Path::new("/s/collector.log"),
        );
        assert!(u.contains(
            "ExecStart=\"/s/o tel/otelcol-contrib\" \"--config=/s/a%%b$$c.yaml\" \"--feature-gates=+stanza.synchronousLogEmitter\"\n"
        ));
        assert!(u.contains("Restart=always\n"));
        assert!(u.contains("StandardOutput=append:/s/collector.log\n"));
        assert!(u.contains("StandardError=append:/s/collector.log\n"));
        assert!(u.contains("[Install]\nWantedBy=default.target\n"));
    }

    #[test]
    fn a_quote_or_backslash_in_a_path_is_escaped_in_the_unit() {
        assert_eq!(unit_word(r#"a"b\c"#), r#""a\"b\\c""#);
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
