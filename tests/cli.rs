//! The binary end to end, in a temp HOME, with a fake `launchctl`, a fake
//! `systemctl` and a fake `otelcol-contrib` on PATH, so nothing is downloaded
//! and no service manager is touched. The `macos` tests run on macOS, the
//! `linux` ones on Linux.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Fx {
    dir: tempfile::TempDir,
}

fn executable(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Fx {
    fn new() -> Fx {
        let fx = Fx {
            dir: tempfile::tempdir().unwrap(),
        };
        let bin = fx.p("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(fx.p("home")).unwrap();
        // launchd stand-in: logs each call; bootstrap marks the label loaded,
        // bootout unloads it; FAKE_BOOTSTRAP_FAIL makes bootstrap fail.
        executable(
            &bin.join("launchctl"),
            &format!(
                "#!/bin/sh\nd={d}\necho \"$@\" >> \"$d/launchctl.log\"\nfor a; do last=$a; done\ncase \"$last\" in *beacon-relay*) s=.relay;; *) s=;; esac\ncase \"$1\" in\n  bootstrap) [ -n \"$FAKE_BOOTSTRAP_FAIL\" ] && {{ echo 'Bootstrap failed: 5' >&2; exit 5; }}; if [ -s \"$d/lag\" ] && [ \"$(cat \"$d/lag\")\" -gt 0 ]; then echo 'Bootstrap failed: 5: Input/output error' >&2; exit 5; fi; touch \"$d/loaded$s\";;\n  bootout) [ -n \"$FAKE_BOOTOUT_FAIL\" ] && exit 5; [ -f \"$d/loaded$s\" ] || exit 3; rm -f \"$d/loaded$s\"; [ -n \"$FAKE_BOOTOUT_LAG\" ] && echo \"$FAKE_BOOTOUT_LAG\" > \"$d/lag\";;\n  print) if [ -s \"$d/lag\" ]; then n=$(cat \"$d/lag\"); if [ \"$n\" -gt 0 ]; then echo $((n-1)) > \"$d/lag\"; exit 0; fi; fi; [ -f \"$d/loaded$s\" ] || exit 113;;\nesac\nexit 0\n",
                d = fx.dir.path().display()
            ),
        );
        // systemd stand-in: logs each call; enable --now marks the unit active,
        // disable --now clears it, per unit name; FAKE_ENABLE_FAIL and FAKE_NO_USER_MANAGER
        // make enable and show-environment fail.
        executable(
            &bin.join("systemctl"),
            &format!(
                "#!/bin/sh\nd={d}\necho \"$@\" >> \"$d/systemctl.log\"\nshift\nfor a; do last=$a; done\nu=$(basename \"$last\")\ncase \"$1\" in\n  show-environment) [ -n \"$FAKE_NO_USER_MANAGER\" ] && {{ echo 'Failed to connect to bus' >&2; exit 1; }};;\n  enable) [ -n \"$FAKE_ENABLE_FAIL\" ] && {{ echo 'Failed to enable unit' >&2; exit 1; }}; touch \"$d/active.$u\";;\n  disable) [ -n \"$FAKE_DISABLE_FAIL\" ] && exit 1; rm -f \"$d/active.$u\";;\n  show) if [ -f \"$d/active.$u\" ]; then echo \"${{FAKE_ACTIVE_STATE:-active}}\"; else echo inactive; fi;;\nesac\nexit 0\n",
                d = fx.dir.path().display()
            ),
        );
        executable(
            &bin.join("otelcol-contrib"),
            "#!/bin/sh\ncase \"$1\" in\n  --version) echo 'otelcol-contrib version 0.165.0';;\n  validate) exit 0;;\nesac\n",
        );
        fx
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn run(&self, args: &[&str], envs: &[(&str, &str)]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_beacon-sender"));
        c.args(args)
            .env_clear()
            .env("HOME", self.p("home"))
            .env("PATH", format!("{}:/usr/bin:/bin", self.p("bin").display()))
            .env("USER", "beacon-sender-test-user");
        for (k, v) in envs {
            c.env(k, v);
        }
        c.output().unwrap()
    }

    fn install(&self, envs: &[(&str, &str)]) -> Output {
        let otelcol = self.p("bin/otelcol-contrib");
        self.run(&["install", "--otelcol", otelcol.to_str().unwrap()], envs)
    }

    fn settings_path(&self) -> PathBuf {
        self.p("home/.claude/settings.json")
    }
    fn settings(&self) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(self.settings_path()).unwrap()).unwrap()
    }
    fn state(&self) -> PathBuf {
        self.p("home/.local/state/beacon-sender")
    }
    #[cfg(target_os = "macos")]
    fn plist(&self) -> PathBuf {
        self.p("home/Library/LaunchAgents/com.greenharness.beacon-sender.plist")
    }
    #[cfg(target_os = "linux")]
    fn unit(&self) -> PathBuf {
        self.p("home/.config/systemd/user/com.greenharness.beacon-sender.service")
    }
    fn status(&self) -> serde_json::Value {
        let o = self.run(&["status"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        serde_json::from_slice(&o.stdout).unwrap()
    }
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

const EP: &[(&str, &str)] = &[("BEACON_SENDER_ENDPOINT", "https://beacons.example")];

#[test]
fn version_and_help_go_to_stdout() {
    let fx = Fx::new();
    let o = fx.run(&["--version"], &[]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        format!("beacon-sender {}\n", env!("CARGO_PKG_VERSION"))
    );
    let o = fx.run(&["install", "--help"], &[]);
    assert_eq!(o.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o.stdout).contains("BEACON_SENDER_ENDPOINT"));
}

#[test]
fn an_unknown_flag_is_usage() {
    let fx = Fx::new();
    let o = fx.run(&["install", "--nope"], EP);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("unknown argument --nope"));
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    #[test]
    fn install_writes_the_config_the_agent_and_the_settings() {
        let fx = Fx::new();
        std::fs::create_dir_all(fx.p("home/.claude")).unwrap();
        std::fs::write(fx.settings_path(), r#"{"theme":"dark","env":{"KEEP":"1"}}"#).unwrap();
        let o = fx.install(EP);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        let config = std::fs::read_to_string(fx.state().join("collector.yaml")).unwrap();
        assert!(config.contains("max_size: 2000"));
        assert!(config.contains("queue_size: 100000"));
        assert!(config.contains("https://beacons.example/v1/logs"));
        assert!(fx.plist().is_file());
        assert!(fx.state().join("storage").is_dir());
        let s = fx.settings();
        assert_eq!(s["theme"], "dark");
        assert_eq!(s["env"]["KEEP"], "1");
        assert_eq!(s["env"]["GREENBELAY_BEACONS"], "on");
        assert_eq!(
            s["env"]["GREENBELAY_BEACONS_ENDPOINT"],
            "https://beacons.example"
        );
        let log = std::fs::read_to_string(fx.p("launchctl.log")).unwrap();
        assert!(log.contains("bootstrap gui/"), "{log}");
        let e = err(&o);
        assert!(
            e.contains("beacons on -> https://beacons.example; undo: beacon-sender uninstall"),
            "{e}"
        );
        assert!(e.trim_end().ends_with(
            "server-managed settings (claude.ai console) are not checked by this install"
        ));
        assert!(o.stdout.is_empty());
        assert_eq!(fx.status()["state"], "present");
    }

    #[test]
    fn a_second_install_leaves_the_settings_byte_identical() {
        let fx = Fx::new();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        let before = std::fs::read(fx.settings_path()).unwrap();
        let o = fx.install(EP);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert_eq!(std::fs::read(fx.settings_path()).unwrap(), before);
        assert_eq!(fx.status()["state"], "present");
    }

    #[test]
    fn uninstall_removes_all_three_and_keeps_foreign_keys() {
        let fx = Fx::new();
        std::fs::create_dir_all(fx.p("home/.claude")).unwrap();
        std::fs::write(fx.settings_path(), r#"{"env":{"KEEP":"1"}}"#).unwrap();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        let o = fx.run(&["uninstall"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert!(!fx.plist().exists());
        assert!(!fx.state().exists());
        assert!(!fx.p("loaded").exists());
        assert_eq!(fx.settings(), serde_json::json!({"env":{"KEEP":"1"}}));
        assert_eq!(fx.status()["state"], "absent");
        let o = fx.run(&["uninstall"], &[]);
        assert_eq!(o.status.code(), Some(0));
        assert!(err(&o).contains("nothing installed"));
    }

    #[test]
    fn a_lan_endpoint_goes_through_the_relay_and_uninstall_removes_it() {
        let fx = Fx::new();
        let relay = fx.p("home/Library/LaunchAgents/com.greenharness.beacon-relay.plist");
        let on = [
            ("BEACON_SENDER_ENDPOINT", "https://beacons.example"),
            ("BEACON_SENDER_RELAY", "on"),
        ];
        let o = fx.install(&on);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        let plist = std::fs::read_to_string(&relay).unwrap();
        assert!(plist.contains("<string>/usr/bin/nc</string>"));
        assert!(plist.contains("<string>beacons.example</string>"));
        let config = std::fs::read_to_string(fx.state().join("collector.yaml")).unwrap();
        assert!(config.contains(r#"logs_endpoint: "https://127.0.0.1:47443/v1/logs""#));
        assert!(config.contains(r#"server_name_override: "beacons.example""#));
        assert!(config.contains(r#"Host: "beacons.example""#));
        assert!(fx.p("loaded.relay").exists());
        assert_eq!(fx.status()["relay"]["loaded"], true);
        assert_eq!(fx.status()["state"], "present");
        // A reinstall that no longer needs the relay removes it.
        let off = [
            ("BEACON_SENDER_ENDPOINT", "https://beacons.example"),
            ("BEACON_SENDER_RELAY", "off"),
        ];
        assert_eq!(fx.install(&off).status.code(), Some(0));
        assert!(!relay.exists());
        assert!(!fx.p("loaded.relay").exists());
        let config = std::fs::read_to_string(fx.state().join("collector.yaml")).unwrap();
        assert!(config.contains(r#"logs_endpoint: "https://beacons.example/v1/logs""#));
        assert!(!config.contains("server_name_override"));
        // Uninstall removes it too.
        assert_eq!(fx.install(&on).status.code(), Some(0));
        let o = fx.run(&["uninstall"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert!(!relay.exists());
        assert!(!fx.p("loaded.relay").exists());
        assert_eq!(fx.status()["state"], "absent");
    }

    #[test]
    fn a_host_that_does_not_resolve_keeps_a_present_relay_and_warns_otherwise() {
        let fx = Fx::new();
        let ep = [("BEACON_SENDER_ENDPOINT", "https://nohost.invalid")];
        let relay = fx.p("home/Library/LaunchAgents/com.greenharness.beacon-relay.plist");
        let o = fx.install(&ep);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert!(err(&o).contains("cannot resolve"));
        assert!(!relay.exists());
        let config = std::fs::read_to_string(fx.state().join("collector.yaml")).unwrap();
        assert!(config.contains(r#"logs_endpoint: "https://nohost.invalid/v1/logs""#));
        // With a relay already installed for it, the relay stays in use.
        let on = [
            ("BEACON_SENDER_ENDPOINT", "https://nohost.invalid"),
            ("BEACON_SENDER_RELAY", "on"),
        ];
        assert_eq!(fx.install(&on).status.code(), Some(0));
        assert_eq!(fx.install(&ep).status.code(), Some(0));
        assert!(relay.exists());
        let config = std::fs::read_to_string(fx.state().join("collector.yaml")).unwrap();
        assert!(config.contains("https://127.0.0.1:47443/v1/logs"));
    }

    #[test]
    fn a_bad_relay_override_is_usage() {
        let fx = Fx::new();
        let o = fx.install(&[
            ("BEACON_SENDER_ENDPOINT", "https://beacons.example"),
            ("BEACON_SENDER_RELAY", "maybe"),
        ]);
        assert_eq!(o.status.code(), Some(2));
        assert!(err(&o).contains("use on, off or auto"));
        assert!(!fx.state().exists(), "nothing is written");
    }

    #[test]
    fn uninstall_leaves_a_value_the_person_had_already_set() {
        let fx = Fx::new();
        std::fs::create_dir_all(fx.p("home/.claude")).unwrap();
        std::fs::write(fx.settings_path(), r#"{"env":{"GREENBELAY_BEACONS":"on"}}"#).unwrap();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        assert_eq!(fx.run(&["uninstall"], &[]).status.code(), Some(0));
        assert_eq!(
            fx.settings(),
            serde_json::json!({"env":{"GREENBELAY_BEACONS":"on"}})
        );
    }

    #[test]
    fn a_failure_at_the_agent_step_is_partial_and_a_rerun_repairs_it() {
        let fx = Fx::new();
        let mut env = EP.to_vec();
        env.push(("FAKE_BOOTSTRAP_FAIL", "1"));
        let o = fx.install(&env);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains(
            "partial install; run: beacon-sender install again, or beacon-sender uninstall"
        ));
        assert!(!fx.settings_path().exists(), "settings are written last");
        assert_eq!(fx.status()["state"], "partial");
        let o = fx.install(EP);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert_eq!(fx.status()["state"], "present");
    }

    #[test]
    fn a_missing_endpoint_is_usage_and_writes_nothing() {
        let fx = Fx::new();
        let o = fx.install(&[]);
        assert_eq!(o.status.code(), Some(2));
        assert!(err(&o).contains(
            "no endpoint: set BEACON_SENDER_ENDPOINT=https://... and run again (grh install beacon-sender)"
        ));
        assert!(!fx.state().exists());
    }

    #[test]
    fn an_endpoint_with_a_password_or_a_lone_cert_is_usage() {
        let fx = Fx::new();
        let o = fx.install(&[("BEACON_SENDER_ENDPOINT", "https://u:p@b.example")]);
        assert_eq!(o.status.code(), Some(2));
        assert!(err(&o).contains("must not carry a user or password"));
        let mut env = EP.to_vec();
        env.push(("BEACON_SENDER_CLIENT_CERT", "/etc/hosts"));
        let o = fx.install(&env);
        assert_eq!(o.status.code(), Some(2));
        assert!(err(&o).contains("a client certificate needs its key"));
        assert!(!fx.state().exists());
    }

    #[test]
    fn the_persons_own_endpoint_refuses_and_is_left_alone() {
        let fx = Fx::new();
        std::fs::create_dir_all(fx.p("home/.claude")).unwrap();
        let mine = r#"{"env":{"GREENBELAY_BEACONS_ENDPOINT":"https://mine.example"}}"#;
        std::fs::write(fx.settings_path(), mine).unwrap();
        let o = fx.install(EP);
        assert_eq!(o.status.code(), Some(3));
        assert!(
            err(&o).contains("GREENBELAY_BEACONS_ENDPOINT=https://mine.example"),
            "{}",
            err(&o)
        );
        assert!(err(&o).contains("nothing was written"));
        assert_eq!(std::fs::read_to_string(fx.settings_path()).unwrap(), mine);
        assert!(!fx.state().exists());
    }

    #[test]
    fn an_unparseable_settings_file_fails_and_stays_byte_identical() {
        let fx = Fx::new();
        std::fs::create_dir_all(fx.p("home/.claude")).unwrap();
        std::fs::write(fx.settings_path(), "{oops").unwrap();
        let o = fx.install(EP);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("left as it is"));
        assert_eq!(
            std::fs::read_to_string(fx.settings_path()).unwrap(),
            "{oops"
        );
    }

    #[test]
    fn a_wrong_otelcol_version_is_refused() {
        let fx = Fx::new();
        let other = fx.p("bin/other-otelcol");
        executable(
            &other,
            "#!/bin/sh\necho 'otelcol-contrib version 0.100.0'\n",
        );
        let o = fx.run(&["install", "--otelcol", other.to_str().unwrap()], EP);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("not 0.165.0"), "{}", err(&o));
    }

    #[test]
    fn uninstall_keeps_everything_while_the_agent_stays_loaded() {
        let fx = Fx::new();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        let o = fx.run(&["uninstall"], &[("FAKE_BOOTOUT_FAIL", "1")]);
        assert_eq!(o.status.code(), Some(1));
        assert!(
            err(&o).contains("still loaded; nothing else was removed"),
            "{}",
            err(&o)
        );
        assert!(fx.plist().is_file() && fx.state().is_dir());
        assert_eq!(fx.settings()["env"]["GREENBELAY_BEACONS"], "on");
        assert_eq!(fx.run(&["uninstall"], &[]).status.code(), Some(0));
        assert_eq!(fx.status()["state"], "absent");
    }

    #[test]
    fn uninstall_waits_for_launchd_to_tear_the_agent_down() {
        let fx = Fx::new();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        // launchd still lists the service for a moment after bootout returns.
        let o = fx.run(&["uninstall"], &[("FAKE_BOOTOUT_LAG", "3")]);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert!(!fx.plist().exists() && !fx.state().exists());
    }

    #[test]
    fn a_reinstall_waits_for_launchd_before_bootstrap() {
        let fx = Fx::new();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        // While launchd still lists the old agent, bootstrap fails (the fake).
        let mut env = EP.to_vec();
        env.push(("FAKE_BOOTOUT_LAG", "3"));
        let o = fx.install(&env);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert_eq!(fx.status()["state"], "present");
    }

    #[test]
    fn uninstall_with_a_corrupt_record_says_which_keys_it_left() {
        let fx = Fx::new();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        std::fs::write(fx.state().join("install.json"), "{broken").unwrap();
        let o = fx.run(&["uninstall"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert!(err(&o).contains("were left as they are"), "{}", err(&o));
        assert!(!fx.plist().exists() && !fx.state().exists());
    }

    #[test]
    fn a_symlinked_settings_file_stays_a_symlink() {
        let fx = Fx::new();
        let target = fx.p("dotfiles/settings.json");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, r#"{"theme":"dark"}"#).unwrap();
        std::fs::create_dir_all(fx.p("home/.claude")).unwrap();
        std::os::unix::fs::symlink(&target, fx.settings_path()).unwrap();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        let link = std::fs::symlink_metadata(fx.settings_path()).unwrap();
        assert!(link.file_type().is_symlink());
        let s: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(s["env"]["GREENBELAY_BEACONS"], "on");
        assert_eq!(fx.run(&["uninstall"], &[]).status.code(), Some(0));
        assert!(std::fs::symlink_metadata(fx.settings_path())
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn status_fails_on_an_unreadable_settings_file() {
        let fx = Fx::new();
        std::fs::create_dir_all(fx.p("home/.claude")).unwrap();
        std::fs::write(fx.settings_path(), "{oops").unwrap();
        let o = fx.run(&["status"], &[]);
        assert_eq!(o.status.code(), Some(1));
        assert!(o.stdout.is_empty());
    }

    #[test]
    fn status_is_absent_with_nothing_installed() {
        let fx = Fx::new();
        let s = fx.status();
        assert_eq!(s["state"], "absent");
        assert_eq!(s["managed_conflict"], false);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    #[test]
    fn install_writes_the_unit_the_config_and_the_settings() {
        let fx = Fx::new();
        std::fs::create_dir_all(fx.p("home/.claude")).unwrap();
        std::fs::write(fx.settings_path(), r#"{"theme":"dark","env":{"KEEP":"1"}}"#).unwrap();
        let o = fx.install(EP);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        let config = std::fs::read_to_string(fx.state().join("collector.yaml")).unwrap();
        assert!(config.contains("max_size: 2000"));
        assert!(config.contains("https://beacons.example/v1/logs"));
        assert!(!config.contains("47443"), "no relay on Linux");
        let unit = std::fs::read_to_string(fx.unit()).unwrap();
        assert!(unit.contains("ExecStart="), "{unit}");
        assert!(unit.contains("--feature-gates=+stanza.synchronousLogEmitter"));
        assert!(unit.contains("Restart=always"));
        assert!(
            fx.p("active.com.greenharness.beacon-sender.service")
                .exists(),
            "the unit is enabled and started"
        );
        let log = std::fs::read_to_string(fx.p("systemctl.log")).unwrap();
        assert!(
            log.contains(&format!("--user enable --now {}", fx.unit().display())),
            "{log}"
        );
        let s = fx.settings();
        assert_eq!(s["theme"], "dark");
        assert_eq!(s["env"]["KEEP"], "1");
        assert_eq!(s["env"]["GREENBELAY_BEACONS"], "on");
        assert_eq!(
            s["env"]["GREENBELAY_BEACONS_ENDPOINT"],
            "https://beacons.example"
        );
        assert!(err(&o).contains("systemd user unit"), "{}", err(&o));
        assert!(o.stdout.is_empty());
        let st = fx.status();
        assert_eq!(st["state"], "present");
        assert_eq!(st["agent"]["loaded"], true);
        assert_eq!(st["relay"]["file"], false);
        assert_eq!(st["relay"]["loaded"], false);
    }

    #[test]
    fn a_second_install_leaves_the_settings_byte_identical() {
        let fx = Fx::new();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        let before = std::fs::read(fx.settings_path()).unwrap();
        let o = fx.install(EP);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert_eq!(std::fs::read(fx.settings_path()).unwrap(), before);
        assert_eq!(fx.status()["state"], "present");
    }

    #[test]
    fn uninstall_removes_all_three_and_keeps_foreign_keys() {
        let fx = Fx::new();
        std::fs::create_dir_all(fx.p("home/.claude")).unwrap();
        std::fs::write(fx.settings_path(), r#"{"env":{"KEEP":"1"}}"#).unwrap();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        let o = fx.run(&["uninstall"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert!(!fx.unit().exists());
        assert!(!fx.state().exists());
        assert!(!fx
            .p("active.com.greenharness.beacon-sender.service")
            .exists());
        assert_eq!(fx.settings(), serde_json::json!({"env":{"KEEP":"1"}}));
        assert_eq!(fx.status()["state"], "absent");
        let o = fx.run(&["uninstall"], &[]);
        assert_eq!(o.status.code(), Some(0));
        assert!(err(&o).contains("nothing installed"));
    }

    #[test]
    fn the_relay_is_a_macos_thing() {
        let fx = Fx::new();
        let o = fx.install(&[
            ("BEACON_SENDER_ENDPOINT", "https://beacons.example"),
            ("BEACON_SENDER_RELAY", "on"),
        ]);
        assert_eq!(o.status.code(), Some(2));
        assert!(err(&o).contains("macOS only"), "{}", err(&o));
        assert!(!fx.state().exists());
        // A LAN endpoint on Linux goes straight to the host.
        let lan = [("BEACON_SENDER_ENDPOINT", "https://192.168.1.166")];
        assert_eq!(fx.install(&lan).status.code(), Some(0));
        let config = std::fs::read_to_string(fx.state().join("collector.yaml")).unwrap();
        assert!(config.contains(r#"logs_endpoint: "https://192.168.1.166/v1/logs""#));
    }

    #[test]
    fn no_user_manager_refuses_and_writes_nothing() {
        let fx = Fx::new();
        let mut env = EP.to_vec();
        env.push(("FAKE_NO_USER_MANAGER", "1"));
        let o = fx.install(&env);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("systemd user manager"), "{}", err(&o));
        assert!(err(&o).contains("nothing was written"));
        assert!(!fx.state().exists());
        assert!(!fx.unit().exists());
        assert!(!fx.settings_path().exists());
    }

    #[test]
    fn a_failure_at_the_unit_step_is_partial_and_a_rerun_repairs_it() {
        let fx = Fx::new();
        let mut env = EP.to_vec();
        env.push(("FAKE_ENABLE_FAIL", "1"));
        let o = fx.install(&env);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("partial install"), "{}", err(&o));
        assert!(!fx.settings_path().exists(), "settings are written last");
        assert_eq!(fx.status()["state"], "partial");
        let o = fx.install(EP);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert_eq!(fx.status()["state"], "present");
    }

    #[test]
    fn status_is_absent_with_nothing_installed() {
        let fx = Fx::new();
        let s = fx.status();
        assert_eq!(s["state"], "absent");
        assert_eq!(s["managed_conflict"], false);
    }

    #[test]
    fn a_unit_between_restarts_still_counts_as_loaded() {
        let fx = Fx::new();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        let o = fx.run(&["status"], &[("FAKE_ACTIVE_STATE", "activating")]);
        let st: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(st["agent"]["loaded"], true);
        assert_eq!(st["state"], "present");
        let o = fx.run(&["status"], &[("FAKE_ACTIVE_STATE", "failed")]);
        let st: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(st["state"], "partial");
    }

    #[test]
    fn uninstall_keeps_everything_while_the_unit_stays_loaded() {
        let fx = Fx::new();
        assert_eq!(fx.install(EP).status.code(), Some(0));
        let o = fx.run(&["uninstall"], &[("FAKE_DISABLE_FAIL", "1")]);
        assert_eq!(o.status.code(), Some(1));
        assert!(
            err(&o).contains("still loaded; nothing else was removed"),
            "{}",
            err(&o)
        );
        assert!(fx.unit().is_file() && fx.state().is_dir());
        assert_eq!(fx.settings()["env"]["GREENBELAY_BEACONS"], "on");
        assert_eq!(fx.run(&["uninstall"], &[]).status.code(), Some(0));
        assert_eq!(fx.status()["state"], "absent");
    }
}
