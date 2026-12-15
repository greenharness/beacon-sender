//! beacon-sender: send greenbelay's beacon spool to an OTLP endpoint, as the
//! opt-in route of ADR-0101 (`beacon.consent`). `install` refuses where
//! managed settings set or forbid an endpoint.

pub mod agent;
pub mod collector;
pub mod fetch;
pub mod managed;
pub mod paths;
pub mod settings;
pub mod util;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

use paths::Paths;
use settings::{BEACONS, ENDPOINT};

/// How a command ends: its exit code and the message for stderr.
#[derive(Debug)]
pub struct Failure {
    pub code: u8,
    pub message: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

/// A line on stderr; a closed stderr is not an error worth a panic.
pub fn say(line: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{line}"); // nowhere left to report it
}

fn fail(code: u8, message: impl Into<String>) -> Failure {
    Failure {
        code,
        message: message.into(),
    }
}

/// What `install` was given.
#[derive(Debug, Default, Clone)]
pub struct InstallArgs {
    pub endpoint: Option<String>,
    pub client_cert: Option<String>,
    pub client_key: Option<String>,
    pub otelcol: Option<PathBuf>,
}

impl InstallArgs {
    /// Fill what no flag gave from the environment.
    pub fn with_env(mut self) -> InstallArgs {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        self.endpoint = self.endpoint.or_else(|| env("BEACON_SENDER_ENDPOINT"));
        self.client_cert = self
            .client_cert
            .or_else(|| env("BEACON_SENDER_CLIENT_CERT"));
        self.client_key = self.client_key.or_else(|| env("BEACON_SENDER_CLIENT_KEY"));
        self
    }
}

/// The endpoint, checked and without a trailing slash: `https://` with no
/// userinfo, query or fragment, or `http://` to a loopback host.
pub fn check_endpoint(raw: &str) -> Result<String, String> {
    let e = raw.trim().trim_end_matches('/');
    let (scheme, rest) = e
        .split_once("://")
        .ok_or_else(|| format!("endpoint {e:?} is not a URL (https://host[:port])"))?;
    if e.contains('?') || e.contains('#') {
        return Err("the endpoint must not carry a query or fragment".into());
    }
    let authority = rest.split('/').next().unwrap_or("");
    if authority.contains('@') {
        return Err("the endpoint must not carry a user or password (user:pass@)".into());
    }
    if authority.is_empty() {
        return Err(format!("endpoint {e:?} has no host"));
    }
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    match scheme {
        "https" => Ok(e.to_string()),
        "http" if ["127.0.0.1", "localhost", "::1"].contains(&host) => Ok(e.to_string()),
        "http" => Err(
            "plain http is allowed only to a loopback host (127.0.0.1, ::1, localhost); use https"
                .into(),
        ),
        other => Err(format!("unsupported scheme {other:?}; use https")),
    }
}

/// The host and port of a checked endpoint (https default port 443).
fn host_port(endpoint: &str) -> Option<(String, u16)> {
    let (scheme, rest) = endpoint.split_once("://")?;
    let authority = rest.split('/').next()?;
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (h, after) = v6.split_once(']')?;
        (h.to_string(), after.strip_prefix(':'))
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (authority.to_string(), None),
        }
    };
    // The host reaches nc's argv: hostname or IP characters only, never a flag.
    if host.is_empty()
        || host.starts_with('-')
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
    {
        return None;
    }
    let port = match port {
        Some(p) => p.parse().ok()?,
        None if scheme == "https" => 443,
        None => 80,
    };
    Some((host, port))
}

/// A private, link-local or unique-local address: a LAN host, where macOS
/// Local Network privacy applies. Loopback is not.
fn is_lan(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => v.is_private() || v.is_link_local(),
        std::net::IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return is_lan(std::net::IpAddr::V4(v4));
            }
            let first = v.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// What the install decides about the relay.
enum RelayPlan {
    Use(collector::Relay),
    /// The host is not a LAN host (or the person said off): remove any relay.
    Drop,
    /// The host did not resolve: leave a loaded relay alone and say so.
    Unknown,
}

/// Whether the collector must send through the relay: the endpoint's host
/// resolves to a LAN address. `BEACON_SENDER_RELAY=on|off` overrides.
fn needs_relay(endpoint: &str) -> Result<RelayPlan, String> {
    if cfg!(target_os = "linux") {
        // Local Network privacy is macOS's; nothing on Linux needs a relay.
        return match std::env::var("BEACON_SENDER_RELAY").ok().as_deref() {
            Some("on") => Err("BEACON_SENDER_RELAY=on: the relay is for macOS only".into()),
            Some("off" | "auto") | None => Ok(RelayPlan::Drop),
            Some(v) => Err(format!("BEACON_SENDER_RELAY={v:?}: use on, off or auto")),
        };
    }
    let forced = std::env::var("BEACON_SENDER_RELAY").ok();
    if let Some(v) = forced.as_deref() {
        if !["on", "off", "auto"].contains(&v) {
            return Err(format!("BEACON_SENDER_RELAY={v:?}: use on, off or auto"));
        }
    }
    if forced.as_deref() == Some("on") && !endpoint.starts_with("https://") {
        return Err("BEACON_SENDER_RELAY=on needs an https endpoint".into());
    }
    let Some((host, port)) = host_port(endpoint) else {
        if forced.as_deref() == Some("on") {
            return Err(format!(
                "BEACON_SENDER_RELAY=on: cannot relay to {endpoint} (the host must be a plain hostname or IP)"
            ));
        }
        return Ok(RelayPlan::Drop);
    };
    match forced.as_deref() {
        Some("off") => return Ok(RelayPlan::Drop),
        Some("on") => return Ok(RelayPlan::Use(collector::Relay { host, port })),
        _ => {} // auto (any other value was refused above)
    }
    use std::net::ToSocketAddrs;
    Ok(match (host.as_str(), port).to_socket_addrs() {
        Err(_) => RelayPlan::Unknown,
        Ok(mut addrs) => {
            if addrs.any(|a| is_lan(a.ip())) {
                RelayPlan::Use(collector::Relay { host, port })
            } else {
                RelayPlan::Drop
            }
        }
    })
}

/// The record `install` keeps of what it wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub endpoint: String,
    /// Per settings key: whether install created it (else it was already there).
    pub created_beacons: bool,
    pub created_endpoint: bool,
    pub complete: bool,
}

impl Record {
    fn to_json(&self, paths: &Paths, otelcol: Option<&Path>) -> Value {
        json!({
            "version": 1,
            "endpoint": self.endpoint,
            "settings": {
                "path": paths.settings().to_string_lossy(),
                "values": { BEACONS: "on", ENDPOINT: self.endpoint },
                "created": { BEACONS: self.created_beacons, ENDPOINT: self.created_endpoint },
            },
            "agent": paths.agent_file.to_string_lossy(),
            "config": paths.config().to_string_lossy(),
            "otelcol": {
                "version": fetch::OTELCOL_VERSION,
                "path": otelcol.map(|p| p.to_string_lossy().into_owned()),
            },
            "complete": self.complete,
        })
    }

    fn from_json(v: &Value) -> Option<Record> {
        let created = v.pointer("/settings/created")?;
        Some(Record {
            endpoint: v.get("endpoint")?.as_str()?.to_string(),
            created_beacons: created.get(BEACONS)?.as_bool()?,
            created_endpoint: created.get(ENDPOINT)?.as_bool()?,
            complete: v.get("complete").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

/// The record: `Ok(None)` when absent, `Err` when it exists but cannot be read.
pub fn read_record(paths: &Paths) -> Result<Option<Record>, String> {
    let path = paths.record();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| Record::from_json(&v))
        .map(Some)
        .ok_or_else(|| format!("{} is not a beacon-sender record", path.display()))
}

/// The record, with an unreadable one treated as absent.
pub fn load_record(paths: &Paths) -> Option<Record> {
    read_record(paths).ok().flatten()
}

fn write_record(paths: &Paths, r: &Record, otelcol: Option<&Path>) -> Result<(), String> {
    let mut text =
        serde_json::to_string_pretty(&r.to_json(paths, otelcol)).map_err(|e| e.to_string())?;
    text.push('\n');
    util::write_atomic(&paths.record(), text.as_bytes())
}

/// The settings values the person set themselves, which install must not
/// replace: a key that differs from what install would write and that the
/// record does not own.
fn foreign_value(
    current: &Map<String, Value>,
    endpoint: &str,
    record: Option<&Record>,
) -> Option<String> {
    if let Some(v) = settings::env_value(current, BEACONS) {
        let ours = record.is_some_and(|r| r.created_beacons);
        if v != "on" && !ours {
            return Some(format!("{BEACONS}={v}"));
        }
    }
    if let Some(v) = settings::env_value(current, ENDPOINT) {
        let ours = record.is_some_and(|r| r.created_endpoint && r.endpoint == v);
        if v != endpoint && !ours {
            return Some(format!("{ENDPOINT}={v}"));
        }
    }
    None
}

const PARTIAL: &str =
    "partial install; run: beacon-sender install again, or beacon-sender uninstall";

/// `beacon-sender install`. Progress goes to stderr.
pub fn install(
    paths: &Paths,
    args: InstallArgs,
    managed: Result<(), managed::Conflict>,
) -> Result<(), Failure> {
    managed.map_err(|c| fail(3, c.message()))?;
    let endpoint = args.endpoint.as_deref().ok_or_else(|| {
        fail(
            2,
            "no endpoint: set BEACON_SENDER_ENDPOINT=https://... and run again (grh install beacon-sender)",
        )
    })?;
    let endpoint = check_endpoint(endpoint).map_err(|e| fail(2, e))?;
    let tls = match (&args.client_cert, &args.client_key) {
        (None, None) => None,
        (Some(cert), Some(key)) => {
            for p in [cert, key] {
                if !Path::new(p).is_file() {
                    return Err(fail(2, format!("{p} does not exist")));
                }
            }
            Some(collector::Tls {
                cert: cert.clone(),
                key: key.clone(),
            })
        }
        _ => {
            return Err(fail(
                2,
                "a client certificate needs its key: give both BEACON_SENDER_CLIENT_CERT and BEACON_SENDER_CLIENT_KEY, or neither",
            ))
        }
    };
    agent::preflight().map_err(|e| fail(1, format!("{e}; nothing was written")))?;
    let settings_path = paths.settings();
    let current = settings::load(&settings_path)
        .map_err(|e| fail(1, e))?
        .unwrap_or_default();
    let previous = load_record(paths);
    if let Some(v) = foreign_value(&current, &endpoint, previous.as_ref()) {
        return Err(fail(
            3,
            format!(
                "refused: {} already sets {v}, which beacon-sender did not write; it was left as it is. Remove it to let beacon-sender manage beacons; nothing was written",
                settings_path.display()
            ),
        ));
    }
    let mut plan = needs_relay(&endpoint).map_err(|e| fail(2, e))?;
    if matches!(plan, RelayPlan::Unknown)
        && (paths.relay_file.exists() || agent::is_loaded(paths::RELAY_LABEL))
    {
        // A relay is already there and the name does not resolve now: keep using it.
        if let Some((host, port)) = host_port(&endpoint) {
            plan = RelayPlan::Use(collector::Relay { host, port });
        }
    }
    // The record goes first, so a failed run can be run again or uninstalled.
    let created = |key: &str, value: &str| {
        let was_ours = previous.as_ref().is_some_and(|r| match key {
            BEACONS => r.created_beacons,
            _ => r.created_endpoint,
        });
        was_ours || settings::env_value(&current, key).as_deref() != Some(value)
    };
    let mut record = Record {
        endpoint: endpoint.clone(),
        created_beacons: created(BEACONS, "on"),
        created_endpoint: created(ENDPOINT, &endpoint),
        complete: false,
    };
    let partial = |e: String| fail(1, format!("{e}\n{PARTIAL}"));
    write_record(paths, &record, None).map_err(partial)?;

    let otelcol = fetch::ensure(&paths.state_dir, args.otelcol.as_deref()).map_err(partial)?;
    say(&format!(
        "beacon-sender: otelcol-contrib {}: {}",
        fetch::OTELCOL_VERSION,
        otelcol.display()
    ));
    std::fs::create_dir_all(paths.storage())
        .map_err(|e| partial(format!("cannot create {}: {e}", paths.storage().display())))?;
    let relay = match &plan {
        RelayPlan::Use(r) => Some(r.clone()),
        RelayPlan::Drop | RelayPlan::Unknown => None,
    };
    // The collector names the real host and dials the relay's local port.
    let via = relay.as_ref().map(|r| collector::Relay {
        host: r.host.clone(),
        port: paths::RELAY_PORT,
    });
    let config = collector::render(paths, &endpoint, tls.as_ref(), via.as_ref());
    util::write_atomic(&paths.config(), config.as_bytes()).map_err(partial)?;
    let config_arg = format!("--config={}", paths.config().display());
    let ran = util::run(
        &otelcol,
        &[
            "validate",
            &config_arg,
            "--feature-gates=+stanza.synchronousLogEmitter",
        ],
        Duration::from_secs(60),
    )
    .map_err(partial)?;
    if !ran.ok() {
        return Err(partial(format!(
            "the collector config does not validate: {}",
            ran.stderr.trim()
        )));
    }
    say(&format!(
        "beacon-sender: collector config: {} (at most {} beacons a request)",
        paths.config().display(),
        collector::REQUEST_CAP
    ));
    // The relay first: the collector's first send needs it listening.
    match &relay {
        Some(r) => {
            let plist = agent::render_relay(&r.host, r.port, &paths.log());
            util::write_atomic(&paths.relay_file, plist.as_bytes()).map_err(partial)?;
            agent::load(&paths.relay_file, paths::RELAY_LABEL).map_err(|e| {
                partial(format!(
                    "{e}\n(the relay listens on 127.0.0.1:{}; lsof -iTCP:{} -sTCP:LISTEN shows who holds it)",
                    paths::RELAY_PORT,
                    paths::RELAY_PORT
                ))
            })?;
            say(&format!(
                "beacon-sender: launchd agent {} loaded: 127.0.0.1:{} -> {}:{} (macOS Local Network privacy blocks an unsigned binary from the LAN under launchd; Apple's nc is not)",
                paths::RELAY_LABEL,
                paths::RELAY_PORT,
                r.host,
                r.port
            ));
        }
        None => match plan {
            RelayPlan::Unknown => say(&format!(
                "beacon-sender: warning: cannot resolve {endpoint}; if it is on your LAN, run again with BEACON_SENDER_RELAY=on (launchd blocks an unsigned binary from the LAN)"
            )),
            RelayPlan::Drop | RelayPlan::Use(_) => {
                remove_relay(paths).map_err(partial)?;
            }
        },
    }
    let plist = if cfg!(target_os = "linux") {
        agent::render_unit(&otelcol, &paths.config(), &paths.log())
    } else {
        agent::render(&otelcol, &paths.config(), &paths.log())
    };
    util::write_atomic(&paths.agent_file, plist.as_bytes()).map_err(partial)?;
    agent::load(&paths.agent_file, paths::LABEL).map_err(partial)?;
    say(&format!(
        "beacon-sender: {} {} loaded: {}",
        agent::manager(),
        paths::LABEL,
        paths.agent_file.display()
    ));
    // Settings last: beacons turn on only once the sender runs.
    let wanted = [(BEACONS, "on"), (ENDPOINT, endpoint.as_str())];
    if let Some(next) = settings::with_values(&current, &wanted).map_err(partial)? {
        settings::write(&settings_path, &next).map_err(partial)?;
    }
    say(&format!(
        "beacon-sender: {} env: {BEACONS}=on, {ENDPOINT}={endpoint}",
        settings_path.display()
    ));
    record.complete = true;
    write_record(paths, &record, Some(&otelcol)).map_err(partial)?;
    say(&format!(
        "beacons on -> {endpoint}; undo: beacon-sender uninstall"
    ));
    say("server-managed settings (claude.ai console) are not checked by this install");
    Ok(())
}

/// Unload and delete the relay agent when there is one.
fn remove_relay(paths: &Paths) -> Result<bool, String> {
    if !paths.relay_file.exists() && !agent::is_loaded(paths::RELAY_LABEL) {
        return Ok(false);
    }
    agent::unload(paths::RELAY_LABEL)?;
    if agent::is_loaded(paths::RELAY_LABEL) {
        return Err(format!(
            "the {} {} is still loaded. Run: {}",
            agent::manager(),
            paths::RELAY_LABEL,
            agent::stop_hint(paths::RELAY_LABEL)
        ));
    }
    if paths.relay_file.exists() {
        std::fs::remove_file(&paths.relay_file)
            .map_err(|e| format!("cannot remove {}: {e}", paths.relay_file.display()))?;
    }
    util::remove_stale_temp(&paths.relay_file);
    agent::forget();
    say(&format!(
        "beacon-sender: {} {} unloaded and removed",
        agent::manager(),
        paths::RELAY_LABEL
    ));
    Ok(true)
}

/// `beacon-sender uninstall`: everything install wrote, settings included.
/// The agent must be gone before anything else is removed.
pub fn uninstall(paths: &Paths) -> Result<(), Failure> {
    let record = read_record(paths);
    let mut did = false;
    if paths.agent_file.exists() || agent::is_loaded(paths::LABEL) {
        agent::unload(paths::LABEL).map_err(|e| fail(1, e))?;
        if agent::is_loaded(paths::LABEL) {
            return Err(fail(
                1,
                format!(
                    "the {} {} is still loaded; nothing else was removed. Run: {}, then beacon-sender uninstall",
                    agent::manager(),
                    paths::LABEL,
                    agent::stop_hint(paths::LABEL)
                ),
            ));
        }
        if paths.agent_file.exists() {
            std::fs::remove_file(&paths.agent_file).map_err(|e| {
                fail(
                    1,
                    format!("cannot remove {}: {e}", paths.agent_file.display()),
                )
            })?;
        }
        agent::forget();
        say(&format!(
            "beacon-sender: {} {} unloaded and removed",
            agent::manager(),
            paths::LABEL
        ));
        did = true;
    }
    util::remove_stale_temp(&paths.agent_file);
    did |= remove_relay(paths).map_err(|e| fail(1, e))?;
    let settings_path = paths.settings();
    match &record {
        Ok(Some(r)) => {
            let mut ours: Vec<(&str, &str)> = Vec::new();
            if r.created_beacons {
                ours.push((BEACONS, "on"));
            }
            if r.created_endpoint {
                ours.push((ENDPOINT, r.endpoint.as_str()));
            }
            if let Some(current) = settings::load(&settings_path).map_err(|e| fail(1, e))? {
                if let Some(next) = settings::without_values(&current, &ours) {
                    settings::write(&settings_path, &next).map_err(|e| fail(1, e))?;
                    say(&format!(
                        "beacon-sender: {} env: beacon keys removed",
                        settings_path.display()
                    ));
                    did = true;
                }
            }
        }
        Ok(None) => {}
        Err(e) => say(&format!(
            "beacon-sender: {e}: {BEACONS} and {ENDPOINT} in {} were left as they are; remove them by hand if beacon-sender wrote them",
            settings_path.display()
        )),
    }
    util::remove_stale_temp(&settings_path);
    if paths.state_dir.exists() {
        if paths.storage().exists() {
            say(&format!(
                "beacon-sender: dropping any unsent queued beacons in {}",
                paths.storage().display()
            ));
        }
        std::fs::remove_dir_all(&paths.state_dir).map_err(|e| {
            fail(
                1,
                format!(
                    "cannot remove {}: {e}; run beacon-sender uninstall again",
                    paths.state_dir.display()
                ),
            )
        })?;
        say(&format!(
            "beacon-sender: removed {}",
            paths.state_dir.display()
        ));
        did = true;
    }
    if !did {
        say("beacon-sender: nothing installed");
    }
    Ok(())
}

/// `beacon-sender status`: the JSON grh reads (`state`).
pub fn status(paths: &Paths, managed: Result<(), managed::Conflict>) -> Result<Value, Failure> {
    let record = load_record(paths);
    let config = paths.config().is_file();
    let file = paths.agent_file.is_file();
    let loaded = agent::is_loaded(paths::LABEL);
    let relay_file = paths.relay_file.is_file();
    let relay_loaded = agent::is_loaded(paths::RELAY_LABEL);
    let endpoint = record.as_ref().map(|r| r.endpoint.clone());
    let current = settings::load(&paths.settings()).map_err(|e| fail(1, e))?;
    let settings_on = match (&endpoint, current) {
        (Some(e), Some(s)) => {
            settings::env_value(&s, BEACONS).as_deref() == Some("on")
                && settings::env_value(&s, ENDPOINT).as_deref() == Some(e.as_str())
        }
        _ => false,
    };
    let otelcol = paths
        .state_dir
        .join("otelcol")
        .join(fetch::OTELCOL_VERSION)
        .join("otelcol-contrib")
        .is_file();
    // A relay is optional: its file and its agent must agree, or it is partial.
    let parts = [config, file, loaded, settings_on];
    // A config that sends to the relay's port needs the relay present.
    let needs = std::fs::read_to_string(paths.config())
        .is_ok_and(|c| c.contains(&format!("127.0.0.1:{}/", paths::RELAY_PORT)));
    let relay_ok = relay_file == relay_loaded && (!needs || relay_file);
    let state =
        if parts.iter().all(|b| *b) && relay_ok && record.as_ref().is_some_and(|r| r.complete) {
            "present"
        } else if parts.iter().any(|b| *b) || relay_file || relay_loaded || record.is_some() {
            "partial"
        } else {
            "absent"
        };
    Ok(json!({
        "state": state,
        "config": config,
        "agent": {"file": file, "loaded": loaded},
        "relay": {"file": relay_file, "loaded": relay_loaded},
        "settings": settings_on,
        "otelcol": if otelcol { Value::from(fetch::OTELCOL_VERSION) } else { Value::Null },
        "endpoint": endpoint,
        "managed_conflict": managed.is_err(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints() {
        assert_eq!(
            check_endpoint("https://b.example/").unwrap(),
            "https://b.example"
        );
        assert!(check_endpoint("http://127.0.0.1:4318").is_ok());
        assert!(check_endpoint("http://[::1]:4318").is_ok());
        assert!(check_endpoint("http://b.example")
            .unwrap_err()
            .contains("loopback"));
        assert!(check_endpoint("https://u:p@b.example")
            .unwrap_err()
            .contains("user"));
        assert!(check_endpoint("https://b.example?k=v")
            .unwrap_err()
            .contains("query"));
        assert!(check_endpoint("b.example").is_err());
    }

    #[test]
    fn host_and_port_of_an_endpoint() {
        assert_eq!(
            host_port("https://b.example"),
            Some(("b.example".into(), 443))
        );
        assert_eq!(
            host_port("https://b.example:8443/x"),
            Some(("b.example".into(), 8443))
        );
        assert_eq!(host_port("http://[::1]:4318"), Some(("::1".into(), 4318)));
    }

    #[test]
    fn a_host_that_could_be_an_nc_option_is_refused() {
        assert_eq!(host_port("https://-evil.example"), None);
        assert_eq!(host_port("https://a b.example"), None);
    }

    #[test]
    fn a_mapped_v4_address_is_judged_as_v4() {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        assert!(is_lan(ip("::ffff:192.168.1.1")));
        assert!(!is_lan(ip("::ffff:8.8.8.8")));
    }

    #[test]
    fn only_lan_addresses_need_the_relay() {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        for lan in [
            "192.168.1.166",
            "10.0.0.1",
            "172.16.0.1",
            "169.254.1.1",
            "fd00::1",
            "fe80::1",
        ] {
            assert!(is_lan(ip(lan)), "{lan}");
        }
        for not in ["127.0.0.1", "8.8.8.8", "::1", "2001:db8::1"] {
            assert!(!is_lan(ip(not)), "{not}");
        }
    }

    #[test]
    fn status_reports_a_managed_conflict() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths {
            state_dir: d.path().join("state"),
            claude_dir: d.path().join(".claude"),
            agent_file: d.path().join("agent.plist"),
            relay_file: d.path().join("relay.plist"),
            managed_dir: d.path().join("managed"),
            managed_plists: vec![],
        };
        let conflict = managed::Conflict::Sets {
            source: d.path().join("managed/managed-settings.json"),
            key: "GREENBELAY_BEACONS_ENDPOINT".into(),
            what: "set the beacon endpoint".into(),
        };
        assert_eq!(
            status(&paths, Err(conflict)).unwrap()["managed_conflict"],
            true
        );
        assert_eq!(status(&paths, Ok(())).unwrap()["managed_conflict"], false);
    }

    #[test]
    fn a_foreign_value_is_named_and_our_own_is_not() {
        let s: Map<String, Value> =
            serde_json::from_str(r#"{"env":{"GREENBELAY_BEACONS_ENDPOINT":"https://mine"}}"#)
                .unwrap();
        assert!(foreign_value(&s, "https://new", None)
            .unwrap()
            .contains("https://mine"));
        assert!(foreign_value(&s, "https://mine", None).is_none());
        let ours = Record {
            endpoint: "https://mine".into(),
            created_beacons: true,
            created_endpoint: true,
            complete: true,
        };
        assert!(foreign_value(&s, "https://new", Some(&ours)).is_none());
        let off: Map<String, Value> =
            serde_json::from_str(r#"{"env":{"GREENBELAY_BEACONS":"off"}}"#).unwrap();
        assert!(foreign_value(&off, "https://e", None)
            .unwrap()
            .contains("off"));
    }
}
