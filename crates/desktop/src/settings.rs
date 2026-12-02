use crate::log::warning;
use omamic_core::protocol::Route;
use serde::{Deserialize, Serialize};
use std::path::Path;

fn default_trusted() -> bool {
    false
}

fn default_check_updates() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
pub struct Settings {
    pub revision: u64,
    pub route: Option<Route>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub voice: omamic_core::protocol::VoiceSettings,
    /// Trusted network: pair phones without asking. Disabled by default so a
    /// fresh install prompts; `--trusted`/`--untrusted` override it for one run.
    #[serde(default = "default_trusted")]
    pub trusted: bool,
    /// Poll GitHub Releases at most once per 24 hours in release builds.
    #[serde(default = "default_check_updates")]
    pub check_updates: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            revision: 0,
            route: None,
            label: None,
            voice: Default::default(),
            trusted: default_trusted(),
            check_updates: default_check_updates(),
        }
    }
}
impl Settings {
    /// The saved label names only the saved route.
    pub fn label_of(&self, route: &Route) -> Option<String> {
        if self.route.as_ref() == Some(route) {
            self.label.clone()
        } else {
            None
        }
    }
}
pub fn load() -> Result<Settings, Box<dyn std::error::Error>> {
    read(&crate::identity::directory()?.join("settings.json"))
}
fn read(path: &Path) -> Result<Settings, Box<dyn std::error::Error>> {
    match crate::platform::read_limited(path, 4096) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            warning!("ignoring unreadable settings.json: {error}");
            Settings::default()
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.into()),
    }
}
pub fn save(settings: &Settings) -> Result<(), Box<dyn std::error::Error>> {
    write(
        &crate::identity::directory()?.join("settings.json"),
        settings,
    )
}
fn write(path: &Path, settings: &Settings) -> Result<(), Box<dyn std::error::Error>> {
    crate::platform::write_atomic(path, &serde_json::to_vec(settings)?)?;
    crate::platform::sync_parent(path.parent().ok_or("settings parent")?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn fresh_install_requires_explicit_pairing_approval() {
        assert!(!Settings::default().trusted);
        let restored: Settings = serde_json::from_slice(br#"{"revision":0,"route":null}"#).unwrap();
        assert!(!restored.trusted);
    }

    #[test]
    fn route_commit_keeps_stable_names_and_revision() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "omamic-settings-{:016x}",
            u64::from_ne_bytes(nonce)
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.json");
        let settings = Settings {
            voice: Default::default(),
            revision: 7,
            route: Some(Route::Mirror {
                name: Some("alsa_output.physical".into()),
            }),
            label: Some("Speakers".into()),
            trusted: true,
            ..Default::default()
        };
        write(&path, &settings).unwrap();
        let restored: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(restored.revision, 7);
        assert_eq!(restored.route, settings.route);
        assert_eq!(restored.label, settings.label);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn settings_from_another_version_fall_back_to_defaults() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "omamic-settings-{:016x}",
            u64::from_ne_bytes(nonce)
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, br#"{"revision":"old","route":{"Removed":{}}}"#).unwrap();
        let restored = read(&path).unwrap();
        assert_eq!(restored.revision, 0);
        assert_eq!(restored.route, None);
        assert!(!restored.trusted);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
