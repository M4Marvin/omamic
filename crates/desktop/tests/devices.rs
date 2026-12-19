#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Saved {
    directory: PathBuf,
}

impl Saved {
    fn with(name: &str, phones: &[&str]) -> Self {
        let directory = std::env::temp_dir().join(format!("omamic-{name}-{}", std::process::id()));
        let state = directory.join("omamic");
        fs::create_dir_all(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let desktop = rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).unwrap();
        let trusted: Vec<_> = phones
            .iter()
            .map(|name| {
                let phone =
                    rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).unwrap();
                omamic_state::trust::SavedPeer::new(
                    omamic_state::types::CertDer::new(phone.cert.der().to_vec()).unwrap(),
                    omamic_state::types::DisplayName::new(*name).unwrap(),
                    omamic_state::types::UnixSecs(1000),
                )
            })
            .collect();
        let identity = serde_json::json!({
            "certificate": desktop.cert.der().to_vec(),
            "private_key": desktop.signing_key.serialize_der(),
            "bind": "127.0.0.1:0",
        });
        let path = state.join("identity.json");
        fs::write(&path, identity.to_string()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let trust = omamic_state::trust::TrustStore::from_persisted(trusted).unwrap();
        fs::write(
            state.join("trust.json"),
            serde_json::to_vec(&trust).unwrap(),
        )
        .unwrap();
        Self { directory }
    }

    fn omamic(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_omamic"))
            .args(args)
            .env("XDG_STATE_HOME", &self.directory)
            .env("XDG_RUNTIME_DIR", &self.directory)
            .output()
            .unwrap()
    }

    fn devices(&self) -> String {
        String::from_utf8(self.omamic(&["devices"]).stdout).unwrap()
    }
}

impl Drop for Saved {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

#[test]
fn forgetting_a_saved_phone_without_the_daemon_keeps_the_others() {
    let saved = Saved::with("forget", &["Kitchen", "Desk"]);
    let forget = saved.omamic(&["forget", "Kitchen"]);
    assert!(forget.status.success(), "{forget:?}");
    let devices = saved.devices();
    assert!(!devices.contains("Kitchen"), "{devices}");
    assert!(devices.contains("Desk"), "{devices}");
}

#[test]
fn forgetting_every_saved_phone_without_the_daemon_leaves_none() {
    let saved = Saved::with("forget-all", &["Kitchen", "Desk"]);
    let forget = saved.omamic(&["forget", "--all"]);
    assert!(forget.status.success(), "{forget:?}");
    assert!(String::from_utf8_lossy(&forget.stdout).contains("Forgot 2 phones"));
    assert!(saved.devices().contains("No phones are paired"));
}

#[test]
fn offline_status_json_and_human_report_offline_state() {
    let saved = Saved::with("status-offline", &[]);
    let json_out = saved.omamic(&["status", "--json"]);
    assert!(json_out.status.success(), "{json_out:?}");
    let parsed: serde_json::Value =
        serde_json::from_slice(&json_out.stdout).expect("valid status JSON");
    assert_eq!(parsed["v"], 1);
    assert_eq!(parsed["running"], false);
    assert_eq!(parsed["state"], "offline");

    let watch_out = saved.omamic(&["status", "--json", "--watch"]);
    assert!(watch_out.status.success(), "{watch_out:?}");
    let watch_line = String::from_utf8(watch_out.stdout).expect("utf8 watch output");
    let watch_parsed: serde_json::Value =
        serde_json::from_str(watch_line.trim()).expect("valid watch offline JSON");
    assert_eq!(watch_parsed["running"], false);
    assert_eq!(watch_parsed["state"], "offline");

    let human_out = saved.omamic(&["status"]);
    assert!(human_out.status.success(), "{human_out:?}");
    assert!(String::from_utf8_lossy(&human_out.stdout).contains("offline"));

    let stop_out = saved.omamic(&["stop"]);
    assert!(stop_out.status.success(), "{stop_out:?}");
    assert!(String::from_utf8_lossy(&stop_out.stdout).contains("not running"));
}
