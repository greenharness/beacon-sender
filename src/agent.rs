//! The launchd agent that keeps the collector running (macOS).

use std::path::Path;
use std::time::{Duration, Instant};

use crate::paths::LABEL;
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

fn uid() -> Result<String, String> {
    let ran = util::run(Path::new("/usr/bin/id"), &["-u"], LAUNCHCTL_LIMIT)?;
    let id = ran.stdout.trim().to_string();
    if ran.ok() && !id.is_empty() {
        Ok(id)
    } else {
        Err("cannot read the user id (id -u)".into())
    }
}

fn service() -> Result<String, String> {
    Ok(format!("gui/{}/{LABEL}", uid()?))
}

/// How long launchd may take to tear a service down after `bootout` returns:
/// `launchctl print` can still show it for a moment (seen 2026-12-10), and a
/// `bootstrap` in that window fails.
const SETTLE: Duration = Duration::from_secs(10);

/// Unload the agent if it is loaded, then wait until launchd no longer lists
/// it, at most `SETTLE` (plus one last `launchctl print`). A failed bootout
/// (not loaded) is ignored; the caller checks `is_loaded` when it must be
/// gone, and a stderr line says when the wait ran out.
pub fn unload() -> Result<(), String> {
    let _ = util::run_named("launchctl", &["bootout", &service()?], LAUNCHCTL_LIMIT); // not loaded is fine
    let deadline = Instant::now() + SETTLE;
    while is_loaded() {
        if Instant::now() >= deadline {
            crate::say(&format!(
                "beacon-sender: warning: launchd still lists {LABEL} {} s after bootout",
                SETTLE.as_secs()
            ));
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

/// Replace whatever is loaded under the label with `plist`.
pub fn load(plist: &Path) -> Result<(), String> {
    unload()?;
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
pub fn is_loaded() -> bool {
    let Ok(service) = service() else { return false };
    util::run_named("launchctl", &["print", &service], LAUNCHCTL_LIMIT)
        .map(|r| r.ok())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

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
