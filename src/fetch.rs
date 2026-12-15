//! otelcol-contrib, pinned by version and sha256, fetched with `curl` and
//! unpacked with `tar` only after the checksum matches.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::util;

pub const OTELCOL_VERSION: &str = "0.165.0";
const RELEASES: &str =
    "https://github.com/open-telemetry/opentelemetry-collector-releases/releases/download";

/// The release asset suffix and its sha256, from the release's `.sha256`
/// assets (the macOS ones checked on 2026-12-10, the Linux ones on 2026-12-15, each
/// by downloading the tarball and hashing it).
const PINS: &[(&str, &str, &str, &str)] = &[
    (
        "macos",
        "aarch64",
        "darwin_arm64",
        "f9a0ed310e9beeb0fabca9d9c24bd0d3467f6339e3207710dbd66a6adf1298f6",
    ),
    (
        "macos",
        "x86_64",
        "darwin_amd64",
        "7d14e5c14bcb930d55f2bd5d3fbb3734be5fd2889698488e65e488efda5473c9",
    ),
    (
        "linux",
        "aarch64",
        "linux_arm64",
        "376420729c862230807bc89811d07d10031eaeca3f6481fe371a2bdcefd2c8fa",
    ),
    (
        "linux",
        "x86_64",
        "linux_amd64",
        "bd6e73d94bf3359ad6fac25529a8ee308adb9b0b8a0e8af034ed3891fbe5aa33",
    ),
];

/// This machine's asset suffix and pin.
pub fn pin() -> Result<(&'static str, &'static str), String> {
    use std::env::consts::{ARCH, OS};
    PINS.iter()
        .find(|(os, arch, _, _)| *os == OS && *arch == ARCH)
        .map(|(_, _, asset, sha)| (*asset, *sha))
        .ok_or_else(|| format!("no otelcol-contrib pin for {OS} {ARCH}"))
}

pub fn sha256_of(path: &Path) -> Result<String, String> {
    let mut f =
        std::fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

/// The version a binary reports (`otelcol-contrib version 0.165.0`), checked.
pub fn check_version(bin: &Path) -> Result<(), String> {
    let ran = util::run(bin, &["--version"], Duration::from_secs(20))?;
    let reported = ran
        .stdout
        .split_whitespace()
        .last()
        .unwrap_or("")
        .to_string();
    if ran.ok() && reported == OTELCOL_VERSION {
        Ok(())
    } else {
        Err(format!(
            "{} reports version {:?}, not {OTELCOL_VERSION}",
            bin.display(),
            reported
        ))
    }
}

/// Verify `tarball` against `sha`, then unpack only `otelcol-contrib` into a
/// fresh directory and rename it to `dest`. A mismatch unpacks nothing.
pub fn install_tarball(tarball: &Path, sha: &str, dest: &Path) -> Result<(), String> {
    let got = sha256_of(tarball)?;
    if got != sha {
        return Err(format!(
            "otelcol-contrib checksum mismatch: expected {sha}, got {got}; nothing was unpacked"
        ));
    }
    let dir = dest
        .parent()
        .ok_or("no parent directory for otelcol-contrib")?;
    let unpack = dir.join(".unpack.beacon-sender.tmp");
    let _ = std::fs::remove_dir_all(&unpack); // a stale one from an interrupted run
    std::fs::create_dir_all(&unpack)
        .map_err(|e| format!("cannot create {}: {e}", unpack.display()))?;
    let ran = util::run_named(
        "tar",
        &[
            "-xzf",
            &tarball.to_string_lossy(),
            "-C",
            &unpack.to_string_lossy(),
            "--no-same-owner",
            "otelcol-contrib",
        ],
        Duration::from_secs(300),
    )?;
    let unpacked = unpack.join("otelcol-contrib");
    let is_file = std::fs::symlink_metadata(&unpacked)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false);
    if !ran.ok() || !is_file {
        let _ = std::fs::remove_dir_all(&unpack); // the unpack failed; its leftovers go too
        return Err(format!(
            "cannot unpack otelcol-contrib: {}",
            ran.stderr.trim()
        ));
    }
    std::fs::rename(&unpacked, dest)
        .map_err(|e| format!("cannot place {}: {e}", dest.display()))?;
    let _ = std::fs::remove_dir_all(&unpack); // only temp files are left; a failure here is harmless
    Ok(())
}

/// The otelcol-contrib to run: `given` (checked for its version), the one
/// already in the state dir, or a fresh download.
pub fn ensure(state_dir: &Path, given: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(g) = given {
        let abs = std::path::absolute(g).map_err(|e| format!("{}: {e}", g.display()))?;
        check_version(&abs)?;
        return Ok(abs);
    }
    let dest = state_dir
        .join("otelcol")
        .join(OTELCOL_VERSION)
        .join("otelcol-contrib");
    if dest.is_file() {
        if check_version(&dest).is_ok() {
            return Ok(dest);
        }
        let _ = std::fs::remove_file(&dest); // a damaged copy: fetch it again below
    }
    let (asset, sha) = pin()?;
    let dir = dest.parent().expect("dest has a parent");
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let name = format!("otelcol-contrib_{OTELCOL_VERSION}_{asset}.tar.gz");
    let url = format!("{RELEASES}/v{OTELCOL_VERSION}/{name}");
    let part = dir.join(format!("{name}.part"));
    crate::say(&format!(
        "beacon-sender: fetching otelcol-contrib {OTELCOL_VERSION} (about 100 MB)..."
    ));
    let ran = util::run_named(
        "curl",
        &[
            "-fsSL",
            "--connect-timeout",
            "20",
            "--max-time",
            "300",
            "--retry",
            "2",
            "-o",
            &part.to_string_lossy(),
            &url,
        ],
        Duration::from_secs(1000), // three tries of 300 s, plus the connects
    );
    let result = match ran {
        Ok(r) if r.ok() => install_tarball(&part, sha, &dest),
        Ok(r) => Err(format!(
            "cannot download {url}: curl exited {}: {}",
            r.code,
            r.stderr.trim()
        )),
        Err(e) => Err(format!("cannot download {url}: {e}")),
    };
    let _ = std::fs::remove_file(&part); // kept only while it is being checked
    result.map(|()| dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tarball(dir: &Path) -> PathBuf {
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("otelcol-contrib"), b"#!/bin/sh\n").unwrap();
        std::fs::write(src.join("README.md"), b"r").unwrap();
        let t = dir.join("t.tar.gz");
        let ok = std::process::Command::new("tar")
            .args([
                "-czf",
                &t.to_string_lossy(),
                "-C",
                &src.to_string_lossy(),
                "otelcol-contrib",
                "README.md",
            ])
            .status()
            .unwrap()
            .success();
        assert!(ok);
        t
    }

    #[test]
    fn a_wrong_checksum_unpacks_nothing() {
        let d = tempfile::tempdir().unwrap();
        let t = tarball(d.path());
        let dest = d.path().join("out/otelcol-contrib");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        let err = install_tarball(&t, &"0".repeat(64), &dest).unwrap_err();
        assert!(err.contains("checksum mismatch"), "{err}");
        assert_eq!(
            std::fs::read_dir(dest.parent().unwrap()).unwrap().count(),
            0
        );
    }

    #[test]
    fn the_right_checksum_places_only_the_binary() {
        let d = tempfile::tempdir().unwrap();
        let t = tarball(d.path());
        let sha = sha256_of(&t).unwrap();
        let dest = d.path().join("out/otelcol-contrib");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        install_tarball(&t, &sha, &dest).unwrap();
        assert!(dest.is_file());
        let names: Vec<_> = std::fs::read_dir(dest.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["otelcol-contrib"]);
    }

    #[test]
    fn this_machines_pin_is_found() {
        let (asset, _) = pin().unwrap();
        let os = match std::env::consts::OS {
            "macos" => "darwin",
            other => other,
        };
        assert!(asset.starts_with(os), "{asset}");
        for want in ["linux_amd64", "linux_arm64", "darwin_amd64", "darwin_arm64"] {
            assert!(PINS.iter().any(|(_, _, a, _)| *a == want), "{want}");
        }
    }

    #[test]
    fn every_pin_is_a_sha256() {
        for (_, _, _, sha) in PINS {
            assert_eq!(sha.len(), 64);
            assert!(sha.chars().all(|c| c.is_ascii_hexdigit()));
        }
    }
}
