//! The command line: `install`, `uninstall`, `status`. Nothing prompts and
//! stdin is never read; stdout carries only `status`'s JSON and `--help`.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use beacon_sender::{install, managed, paths::Paths, say, status, uninstall, InstallArgs};

const HELP: &str = "beacon-sender: send greenbelay's beacons to an OTLP endpoint (opt-in, ADR-0101)

usage:
  beacon-sender install [--endpoint URL] [--client-cert PATH --client-key PATH] [--otelcol PATH]
  beacon-sender uninstall
  beacon-sender status
  beacon-sender --version

install   fetches otelcol-contrib (pinned), writes the collector config, loads a
          launchd agent (macOS) or systemd user unit (Linux), and turns beacons on in your Claude Code user settings.
          Refused where managed settings set or forbid a beacon endpoint.
          The endpoint comes from --endpoint, else BEACON_SENDER_ENDPOINT; the
          client certificate from --client-cert/--client-key, else
          BEACON_SENDER_CLIENT_CERT/BEACON_SENDER_CLIENT_KEY.
uninstall removes the agent or unit, the config, the queue and the two settings keys.
status    prints JSON: state present, absent or partial.

exit: 0 done, 1 failed, 2 usage, 3 refused
";

fn out(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes()); // a closed pipe ends quietly
}

fn usage(msg: &str) -> ExitCode {
    say(&format!("beacon-sender: {msg}\nrun: beacon-sender --help"));
    ExitCode::from(2)
}

fn parse_install(args: &[String]) -> Result<InstallArgs, String> {
    let mut a = InstallArgs::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag {
            "--endpoint" => a.endpoint = Some(value()?),
            "--client-cert" => a.client_cert = Some(value()?),
            "--client-key" => a.client_key = Some(value()?),
            "--otelcol" => a.otelcol = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(a.with_env())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        return usage("no command");
    };
    let rest = &args[1..];
    if matches!(cmd.as_str(), "--help" | "-h" | "help")
        || rest.iter().any(|a| a == "--help" || a == "-h")
    {
        out(HELP);
        return ExitCode::SUCCESS;
    }
    if matches!(cmd.as_str(), "--version" | "-V") {
        out(&format!("beacon-sender {}\n", env!("CARGO_PKG_VERSION")));
        return ExitCode::SUCCESS;
    }
    let paths = match Paths::from_env() {
        Ok(p) => p,
        Err(e) => {
            say(&format!("beacon-sender: {e}"));
            return ExitCode::from(1);
        }
    };
    let result = match cmd.as_str() {
        "install" => match parse_install(rest) {
            Ok(a) => install(&paths, a, managed::check_system(&paths)),
            Err(e) => return usage(&e),
        },
        "uninstall" if rest.is_empty() => uninstall(&paths),
        "status" if rest.is_empty() => {
            status(&paths, managed::check_system(&paths)).map(|v| out(&format!("{v}\n")))
        }
        "uninstall" | "status" => return usage(&format!("unknown argument {}", rest[0])),
        other => return usage(&format!("unknown command {other}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => {
            say(&format!("beacon-sender: {}", f.message));
            ExitCode::from(f.code)
        }
    }
}
