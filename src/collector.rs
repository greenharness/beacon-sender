//! The collector config: greenbelay's spool, read by filelog, sent over
//! OTLP/HTTP with a persistent queue under the state dir.

use crate::paths::Paths;

/// The most beacons one request carries (blue-factory t69, t71): well below
/// the ~11,000 at which the bridge answers 413, and small enough that a
/// request survives one slow forward.
pub const REQUEST_CAP: u32 = 2000;
/// The persistent queue's bound, in beacons. When it is full the exporter
/// blocks (`block_on_overflow`) and the spool ring is the buffer.
pub const QUEUE_SIZE: u32 = 100_000;

/// filelog hands the exporter batches of up to 100 entries. With
/// `block_on_overflow` a batch larger than the whole queue never fits and the
/// pipeline stalls (seen with queue_size 10 on 0.165.0, 2026-12-10), so the
/// queue must hold more than one batch, and more than one request.
const FILELOG_MAX_BATCH: u32 = 100;
const _: () = assert!(QUEUE_SIZE > FILELOG_MAX_BATCH && QUEUE_SIZE > REQUEST_CAP);

/// The client certificate and key for mTLS.
#[derive(Debug, Clone)]
pub struct Tls {
    pub cert: String,
    pub key: String,
}

/// A YAML double-quoted scalar: JSON string syntax is valid YAML.
fn q(s: &str) -> String {
    serde_json::to_string(s).expect("a string serialises")
}

/// Send through the local relay: the collector dials `127.0.0.1:port`, and
/// names the real host in the TLS server name and the `Host` header.
#[derive(Debug, Clone)]
pub struct Relay {
    pub host: String,
    pub port: u16,
}

/// The authority and the path prefix of a checked endpoint
/// (`https://host:8443/otel` gives `host:8443` and `/otel`).
fn authority_and_path(endpoint: &str) -> (&str, &str) {
    let rest = endpoint.split_once("://").map_or(endpoint, |(_, r)| r);
    match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    }
}

pub fn render(paths: &Paths, endpoint: &str, tls: Option<&Tls>, relay: Option<&Relay>) -> String {
    let mut tls_lines = String::new();
    if let Some(t) = tls {
        tls_lines.push_str(&format!(
            "      cert_file: {}\n      key_file: {}\n",
            q(&t.cert),
            q(&t.key)
        ));
    }
    let (logs, headers_block) = match relay {
        Some(r) => {
            tls_lines.push_str(&format!("      server_name_override: {}\n", q(&r.host)));
            // What a direct send would carry: the endpoint's own authority
            // (with its port) as Host, and its path prefix.
            let (authority, path) = authority_and_path(endpoint);
            (
                format!("https://127.0.0.1:{}{path}/v1/logs", r.port),
                format!("    headers:\n      Host: {}\n", q(authority)),
            )
        }
        None => (format!("{endpoint}/v1/logs"), String::new()),
    };
    let tls_block = if tls_lines.is_empty() {
        String::new()
    } else {
        format!("    tls:\n{tls_lines}")
    };
    let tls_block = format!("{headers_block}{tls_block}");
    format!(
        "# Written by beacon-sender {version}; `beacon-sender install` rewrites it.\n\
extensions:\n\
\x20 file_storage:\n\
\x20   directory: {storage}\n\
\x20   fsync: true\n\
receivers:\n\
\x20 filelog:\n\
\x20   # greenbelay's spool and its rotations; never beacons.lock.\n\
\x20   include: [{spool}]\n\
\x20   start_at: beginning\n\
\x20   storage: file_storage\n\
\x20   # No operators: the record body is the raw spool line.\n\
exporters:\n\
\x20 otlphttp/beacons:\n\
\x20   logs_endpoint: {logs}\n\
{tls_block}\
\x20   timeout: 30s\n\
\x20   retry_on_failure:\n\
\x20     enabled: true\n\
\x20     max_elapsed_time: 0\n\
\x20   sending_queue:\n\
\x20     enabled: true\n\
\x20     storage: file_storage\n\
\x20     sizer: items\n\
\x20     # Bounded; when full the exporter blocks and filelog keeps its offset.\n\
\x20     queue_size: {queue}\n\
\x20     block_on_overflow: true\n\
\x20     batch:\n\
\x20       flush_timeout: 1s\n\
\x20       min_size: 1\n\
\x20       # The request cap: at most {cap} beacons a request (blue-factory t69, t71).\n\
\x20       max_size: {cap}\n\
service:\n\
\x20 extensions: [file_storage]\n\
\x20 telemetry:\n\
\x20   logs:\n\
\x20     level: warn\n\
\x20   metrics:\n\
\x20     level: none\n\
\x20 pipelines:\n\
\x20   logs:\n\
\x20     receivers: [filelog]\n\
\x20     exporters: [otlphttp/beacons]\n",
        version = env!("CARGO_PKG_VERSION"),
        storage = q(&paths.storage().to_string_lossy()),
        spool = q(&paths.spool_glob().to_string_lossy()),
        logs = q(&logs),
        queue = QUEUE_SIZE,
        cap = REQUEST_CAP,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn paths() -> Paths {
        Paths {
            state_dir: PathBuf::from("/s/beacon-sender"),
            claude_dir: PathBuf::from("/h/.claude"),
            agent_plist: PathBuf::from("/h/Library/LaunchAgents/x.plist"),
            relay_plist: PathBuf::from("/h/Library/LaunchAgents/r.plist"),
            managed_dir: PathBuf::from("/m"),
            managed_plists: vec![],
        }
    }

    #[test]
    fn a_relay_keeps_the_endpoints_port_and_path() {
        let r = Relay {
            host: "b.example".into(),
            port: 47443,
        };
        let c = render(&paths(), "https://b.example:8443/otel", None, Some(&r));
        assert!(c.contains(r#"logs_endpoint: "https://127.0.0.1:47443/otel/v1/logs""#));
        assert!(c.contains("      Host: \"b.example:8443\"\n"));
        assert!(c.contains("server_name_override: \"b.example\""));
    }

    #[test]
    fn a_relay_names_the_real_host_in_sni_and_host() {
        let r = Relay {
            host: "b.example".into(),
            port: 47443,
        };
        let c = render(&paths(), "https://b.example", None, Some(&r));
        assert!(c.contains(r#"logs_endpoint: "https://127.0.0.1:47443/v1/logs""#));
        assert!(c.contains("    headers:\n      Host: \"b.example\"\n"));
        assert!(c.contains("    tls:\n      server_name_override: \"b.example\"\n"));
        let t = Tls {
            cert: "/c".into(),
            key: "/k".into(),
        };
        let c = render(&paths(), "https://b.example", Some(&t), Some(&r));
        assert!(c.contains("      key_file: \"/k\"\n      server_name_override"));
    }

    #[test]
    fn the_config_carries_the_cap_the_bound_and_the_paths() {
        let c = render(&paths(), "https://e.example", None, None);
        assert!(c.contains("max_size: 2000"));
        assert!(c.contains("queue_size: 100000"));
        assert!(c.contains("block_on_overflow: true"));
        assert!(c.contains(r#"include: ["/h/.claude/greenbelay/beacons.jsonl*"]"#));
        assert!(c.contains(r#"directory: "/s/beacon-sender/storage""#));
        assert!(c.contains(r#"logs_endpoint: "https://e.example/v1/logs""#));
        assert!(!c.contains("tls:"));
    }

    #[test]
    fn tls_is_written_only_with_a_certificate() {
        let t = Tls {
            cert: "/c.crt".into(),
            key: "/c.key".into(),
        };
        let c = render(&paths(), "https://e", Some(&t), None);
        assert!(c.contains("    tls:\n      cert_file: \"/c.crt\"\n      key_file: \"/c.key\"\n"));
    }
}
