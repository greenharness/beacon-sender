//! Managed settings win (ADR-0101): read every local managed source and say
//! whether it sets or forbids a beacon endpoint. A source that exists but
//! cannot be read fails closed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::util;

/// Why managed settings stop an install.
#[derive(Debug, PartialEq, Eq)]
pub enum Conflict {
    /// A source sets a key that forbids or fixes the endpoint.
    Sets {
        source: PathBuf,
        key: String,
        what: String,
    },
    /// A source exists but cannot be read or parsed.
    Unreadable { source: PathBuf, why: String },
}

impl Conflict {
    pub fn message(&self) -> String {
        match self {
            Conflict::Sets { source, key, what } => format!(
                "refused: managed settings ({}) {what} ({key}); beacons follow your organisation's policy; nothing was written",
                source.display()
            ),
            Conflict::Unreadable { source, why } => format!(
                "refused: managed settings ({}) cannot be read ({why}); a policy that cannot be read is not overridden; nothing was written",
                source.display()
            ),
        }
    }
}

/// The first key of a managed `env` that rules beacons out for a local install.
pub fn env_conflict(env: &Map<String, Value>) -> Option<(String, String)> {
    let text = |v: &Value| match v {
        Value::String(s) => s.trim().to_string(),
        other => other.to_string(),
    };
    if env.contains_key("GREENBELAY_BEACONS_ENDPOINT") {
        return Some((
            "GREENBELAY_BEACONS_ENDPOINT".into(),
            "set the beacon endpoint".into(),
        ));
    }
    if let Some(v) = env.get("GREENBELAY_BEACONS") {
        if !text(v).eq_ignore_ascii_case("on") {
            return Some((
                "GREENBELAY_BEACONS".into(),
                format!("turn beacons off (GREENBELAY_BEACONS={})", text(v)),
            ));
        }
    }
    if let Some(v) = env.get("OTEL_SDK_DISABLED") {
        if text(v).eq_ignore_ascii_case("true") {
            return Some((
                "OTEL_SDK_DISABLED".into(),
                "disable telemetry (OTEL_SDK_DISABLED=true)".into(),
            ));
        }
    }
    None
}

fn judge(source: &Path, text: &str) -> Option<Conflict> {
    let doc: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            return Some(Conflict::Unreadable {
                source: source.to_path_buf(),
                why: format!("not JSON: {e}"),
            })
        }
    };
    let Some(obj) = doc.as_object() else {
        return Some(Conflict::Unreadable {
            source: source.to_path_buf(),
            why: "not a JSON object".into(),
        });
    };
    let env = obj.get("env").and_then(Value::as_object)?;
    env_conflict(env).map(|(key, what)| Conflict::Sets {
        source: source.to_path_buf(),
        key,
        what,
    })
}

fn read_json_file(path: &Path) -> Option<Conflict> {
    match std::fs::read_to_string(path) {
        Ok(text) => judge(path, &text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(Conflict::Unreadable {
            source: path.to_path_buf(),
            why: e.to_string(),
        }),
    }
}

fn read_plist(path: &Path, plutil: &Path) -> Option<Conflict> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            return Some(Conflict::Unreadable {
                source: path.to_path_buf(),
                why: e.to_string(),
            })
        }
        Ok(_) => {}
    }
    let shown = path.to_string_lossy().into_owned();
    match util::run(
        plutil,
        &["-convert", "json", "-o", "-", &shown],
        Duration::from_secs(20),
    ) {
        Ok(ran) if ran.ok() => judge(path, &ran.stdout),
        Ok(ran) => Some(Conflict::Unreadable {
            source: path.to_path_buf(),
            why: format!("plutil exited {}: {}", ran.code, ran.stderr.trim()),
        }),
        Err(why) => Some(Conflict::Unreadable {
            source: path.to_path_buf(),
            why,
        }),
    }
}

/// Check `managed-settings.json`, the `managed-settings.d/*.json` drop-ins (a
/// non-`.json` entry is ignored) and each MDM plist, read through `plutil`.
pub fn check(managed_dir: &Path, plists: &[PathBuf], plutil: &Path) -> Result<(), Conflict> {
    if let Some(c) = read_json_file(&managed_dir.join("managed-settings.json")) {
        return Err(c);
    }
    let drop_ins = managed_dir.join("managed-settings.d");
    match std::fs::read_dir(&drop_ins) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(Conflict::Unreadable {
                source: drop_ins,
                why: e.to_string(),
            })
        }
        Ok(entries) => {
            let mut files: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "json"))
                .collect();
            files.sort();
            for f in files {
                if let Some(c) = read_json_file(&f) {
                    return Err(c);
                }
            }
        }
    }
    for p in plists {
        if let Some(c) = read_plist(p, plutil) {
            return Err(c);
        }
    }
    Ok(())
}

/// `check` against the system locations.
pub fn check_system(paths: &crate::paths::Paths) -> Result<(), Conflict> {
    check(
        &paths.managed_dir,
        &paths.managed_plists,
        Path::new("/usr/bin/plutil"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_with(file: &str, text: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(file);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        d
    }

    fn no_plutil() -> PathBuf {
        PathBuf::from("/nonexistent/plutil")
    }

    fn key_of(r: Result<(), Conflict>) -> String {
        match r {
            Err(Conflict::Sets { key, .. }) => key,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn nothing_managed_is_no_conflict() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            check(d.path(), &[d.path().join("x.plist")], &no_plutil()),
            Ok(())
        );
    }

    #[test]
    fn a_managed_endpoint_refuses() {
        let d = dir_with(
            "managed-settings.json",
            r#"{"env":{"GREENBELAY_BEACONS_ENDPOINT":"https://corp"}}"#,
        );
        assert_eq!(
            key_of(check(d.path(), &[], &no_plutil())),
            "GREENBELAY_BEACONS_ENDPOINT"
        );
    }

    #[test]
    fn managed_off_refuses_and_on_does_not() {
        let d = dir_with(
            "managed-settings.json",
            r#"{"env":{"GREENBELAY_BEACONS":"off"}}"#,
        );
        assert_eq!(
            key_of(check(d.path(), &[], &no_plutil())),
            "GREENBELAY_BEACONS"
        );
        let d = dir_with(
            "managed-settings.json",
            r#"{"env":{"GREENBELAY_BEACONS":" ON "}}"#,
        );
        assert_eq!(check(d.path(), &[], &no_plutil()), Ok(()));
    }

    #[test]
    fn otel_sdk_disabled_refuses() {
        let d = dir_with(
            "managed-settings.json",
            r#"{"env":{"OTEL_SDK_DISABLED":"true"}}"#,
        );
        assert_eq!(
            key_of(check(d.path(), &[], &no_plutil())),
            "OTEL_SDK_DISABLED"
        );
    }

    #[test]
    fn a_drop_in_refuses_and_a_non_json_one_is_ignored() {
        let d = dir_with(
            "managed-settings.d/10-beacons.json",
            r#"{"env":{"GREENBELAY_BEACONS":"no"}}"#,
        );
        assert_eq!(
            key_of(check(d.path(), &[], &no_plutil())),
            "GREENBELAY_BEACONS"
        );
        let d = dir_with("managed-settings.d/README", "not json at all");
        assert_eq!(check(d.path(), &[], &no_plutil()), Ok(()));
    }

    #[test]
    fn an_unparseable_source_fails_closed() {
        let d = dir_with("managed-settings.json", "{not json");
        assert!(matches!(
            check(d.path(), &[], &no_plutil()),
            Err(Conflict::Unreadable { .. })
        ));
    }

    #[test]
    fn an_unreadable_source_fails_closed() {
        // A directory where a file is expected cannot be read as one.
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("managed-settings.json")).unwrap();
        assert!(matches!(
            check(d.path(), &[], &no_plutil()),
            Err(Conflict::Unreadable { .. })
        ));
    }

    #[test]
    fn a_plist_that_plutil_cannot_run_fails_closed() {
        let d = dir_with("x.plist", "whatever");
        assert!(matches!(
            check(d.path(), &[d.path().join("x.plist")], &no_plutil()),
            Err(Conflict::Unreadable { .. })
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_plist_fixture_is_read_through_plutil() {
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>env</key><dict>
<key>GREENBELAY_BEACONS_ENDPOINT</key><string>https://corp.example</string>
</dict></dict></plist>"#;
        let d = dir_with("com.anthropic.claudecode.plist", plist);
        let p = d.path().join("com.anthropic.claudecode.plist");
        let r = check(d.path(), &[p], Path::new("/usr/bin/plutil"));
        assert_eq!(key_of(r), "GREENBELAY_BEACONS_ENDPOINT");
    }

    #[test]
    fn the_message_names_the_source_and_the_key() {
        let c = Conflict::Sets {
            source: PathBuf::from("/m/managed-settings.json"),
            key: "GREENBELAY_BEACONS_ENDPOINT".into(),
            what: "set the beacon endpoint".into(),
        };
        let m = c.message();
        assert!(
            m.contains("/m/managed-settings.json") && m.contains("GREENBELAY_BEACONS_ENDPOINT")
        );
        assert!(m.ends_with("nothing was written"));
    }
}
