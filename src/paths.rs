//! Where everything lives. Built once from the environment; the tests build
//! one by hand under a temp directory.

use std::path::{Path, PathBuf};

/// The launchd label (macOS), global to the user's session whatever `HOME`
/// says; on Linux the systemd user unit is `<label>.service`.
pub const LABEL: &str = "com.greenharness.beacon-sender";

/// The relay agent's label (see `agent::render_relay`).
pub const RELAY_LABEL: &str = "com.greenharness.beacon-relay";
/// The loopback port the relay listens on.
pub const RELAY_PORT: u16 = 47443;

/// The system directory Claude Code reads managed settings files from.
#[cfg(target_os = "linux")]
pub const MANAGED_DIR: &str = "/etc/claude-code";
#[cfg(not(target_os = "linux"))]
pub const MANAGED_DIR: &str = "/Library/Application Support/ClaudeCode";
/// The MDM managed-preferences directory.
pub const MANAGED_PREFS_DIR: &str = "/Library/Managed Preferences";
/// The managed-preferences domain Claude Code reads.
pub const MANAGED_DOMAIN: &str = "com.anthropic.claudecode";

#[derive(Debug, Clone)]
pub struct Paths {
    /// `$XDG_STATE_HOME/beacon-sender`, else `~/.local/state/beacon-sender`.
    pub state_dir: PathBuf,
    /// `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
    pub claude_dir: PathBuf,
    /// macOS: `~/Library/LaunchAgents/<label>.plist`. Linux:
    /// `$XDG_CONFIG_HOME/systemd/user/<label>.service`.
    pub agent_file: PathBuf,
    /// macOS: `~/Library/LaunchAgents/<relay label>.plist`. Linux has no relay;
    /// the path is never written there.
    pub relay_file: PathBuf,
    /// The directory of managed settings files.
    pub managed_dir: PathBuf,
    /// The MDM plists that may hold managed settings.
    pub managed_plists: Vec<PathBuf>,
}

impl Paths {
    /// From `HOME`, `XDG_STATE_HOME`, `CLAUDE_CONFIG_DIR` and `USER`.
    pub fn from_env() -> Result<Paths, String> {
        let home = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .ok_or("HOME is not set")?;
        let state_root = std::env::var_os("XDG_STATE_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/state"));
        let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude"));
        let mut managed_plists = Vec::new();
        if cfg!(target_os = "macos") {
            let prefs = Path::new(MANAGED_PREFS_DIR);
            managed_plists.push(prefs.join(format!("{MANAGED_DOMAIN}.plist")));
            if let Some(user) = std::env::var_os("USER").filter(|u| !u.is_empty()) {
                managed_plists.push(prefs.join(user).join(format!("{MANAGED_DOMAIN}.plist")));
            }
        }
        let (agent_file, relay_file) = if cfg!(target_os = "linux") {
            let config_root = std::env::var_os("XDG_CONFIG_HOME")
                .filter(|d| !d.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".config"));
            let units = config_root.join("systemd/user");
            (
                units.join(format!("{LABEL}.service")),
                units.join(format!("{RELAY_LABEL}.service")),
            )
        } else {
            (
                home.join(format!("Library/LaunchAgents/{LABEL}.plist")),
                home.join(format!("Library/LaunchAgents/{RELAY_LABEL}.plist")),
            )
        };
        Ok(Paths {
            state_dir: state_root.join("beacon-sender"),
            claude_dir,
            agent_file,
            relay_file,
            managed_dir: PathBuf::from(MANAGED_DIR),
            managed_plists,
        })
    }

    pub fn settings(&self) -> PathBuf {
        self.claude_dir.join("settings.json")
    }
    /// The glob the collector reads: the live spool and its rotations, never
    /// greenbelay's `beacons.lock`.
    pub fn spool_glob(&self) -> PathBuf {
        self.claude_dir.join("greenbelay/beacons.jsonl*")
    }
    pub fn config(&self) -> PathBuf {
        self.state_dir.join("collector.yaml")
    }
    pub fn storage(&self) -> PathBuf {
        self.state_dir.join("storage")
    }
    pub fn record(&self) -> PathBuf {
        self.state_dir.join("install.json")
    }
    pub fn log(&self) -> PathBuf {
        self.state_dir.join("collector.log")
    }
}
