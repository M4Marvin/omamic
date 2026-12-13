use crate::log::error;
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
    #[serde(default, deserialize_with = "deserialize_voice_resilient")]
    pub voice: omamic_core::protocol::VoiceSettings,
    /// Trusted network: pair phones without asking. Disabled by default so a
    /// fresh install prompts; `--trusted`/`--untrusted` override it for one run.
    #[serde(default = "default_trusted")]
    pub trusted: bool,
    /// Poll GitHub Releases at most once per 24 hours in release builds.
    #[serde(default = "default_check_updates")]
    pub check_updates: bool,
}
/// An older or incompatible `voice` object must reset only the voice chain:
/// the rest of the file (trusted networks, route) survives untouched instead
/// of being quarantined and silently forgotten.
fn deserialize_voice_resilient<'de, D>(
    deserializer: D,
) -> Result<omamic_core::protocol::VoiceSettings, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    match serde_json::from_value(value) {
        Ok(voice) => Ok(voice),
        Err(error) => {
            crate::log::warning!("resetting incompatible voice settings to defaults: {error}");
            Ok(omamic_core::protocol::VoiceSettings::default())
        }
    }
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
/// Returns `new` with its `trusted` flag replaced by the one saved on disk.
/// Persisting a voice/route change must preserve the saved flag: the CLI
/// `--trusted`/`--untrusted` override is for one run and must never be
/// written back into `settings.json` (see `cli::HELP`).
pub fn preserve_saved_trusted(mut new: Settings, saved_trusted: bool) -> Settings {
    new.trusted = saved_trusted;
    new
}

pub fn load() -> Result<Settings, Box<dyn std::error::Error>> {
    read(&crate::identity::directory()?.join("settings.json"))
}
fn read(path: &Path) -> Result<Settings, Box<dyn std::error::Error>> {
    match crate::platform::read_limited(path, 16_384) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(settings) => Ok(settings),
            Err(error) => {
                quarantine(path, &error.to_string());
                Ok(Settings::default())
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => {
            // A directory, a symlink loop, a root-owned file or bad bytes must
            // never wedge the daemon without a listener: quarantine what we
            // can, log, and start with defaults.
            quarantine(path, &e.to_string());
            error!("unable to load settings.json ({e}); starting with defaults");
            Ok(Settings::default())
        }
    }
}

/// Keeps an unreadable file beside the original so the daemon boots with
/// defaults instead of restart-looping, and the person can inspect it.
fn quarantine(path: &Path, reason: &str) {
    // Nanoseconds: rapid retries must never collide on one name.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let target = path.with_extension(format!("json.corrupt.{stamp}"));
    match std::fs::rename(path, &target) {
        Ok(()) => error!(
            "quarantined unreadable or oversized settings.json as {}: {reason}",
            target.display()
        ),
        // A read-only parent or EACCES must not fail the boot either.
        Err(error) => error!("could not quarantine settings.json: {error}"),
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
    fn an_incompatible_voice_object_resets_only_voice() {
        let dir = scratch("voice");
        let path = dir.join("settings.json");
        fs::write(
            &path,
            br#"{"revision":3,"trusted":true,"voice":{"suppression":"legacy_unknown_algo"}}"#,
        )
        .unwrap();
        let settings = read(&path).unwrap();
        assert!(settings.trusted, "the rest of the file survives");
        assert_eq!(settings.revision, 3);
        assert_eq!(
            settings.voice,
            omamic_core::protocol::VoiceSettings::default()
        );
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn fresh_install_requires_explicit_pairing_approval() {
        assert!(!Settings::default().trusted);
        let restored: Settings = serde_json::from_slice(br#"{"revision":0,"route":null}"#).unwrap();
        assert!(!restored.trusted);
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "omamic-settings-{name}-{:016x}",
            u64::from_ne_bytes(nonce)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_settings_directory_boots_with_defaults() {
        let dir = scratch("directory");
        let path = dir.join("settings.json");
        fs::create_dir(&path).unwrap();
        let settings = read(&path).unwrap();
        assert!(!settings.trusted);
        assert_eq!(settings.revision, 0);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_settings_file_boots_with_defaults() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("unreadable");
        let path = dir.join("settings.json");
        fs::write(&path, br#"{"revision":9,"route":null}"#).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        // Root ignores mode bits; the assertion is meaningless there.
        if fs::read(&path).is_ok() {
            return;
        }
        let settings = read(&path).unwrap();
        assert_eq!(settings.revision, 0);
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn oversized_settings_are_quarantined_and_defaults_return() {
        let dir = scratch("oversized");
        let path = dir.join("settings.json");
        fs::write(&path, vec![b'{'; 20_000]).unwrap();
        let settings = read(&path).unwrap();
        assert!(!settings.trusted);
        assert!(!path.exists(), "the oversized file is moved aside");
        let quarantined: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupt."))
            .collect();
        assert_eq!(quarantined.len(), 1, "exactly one quarantined copy");
    }

    #[test]
    fn malformed_settings_are_quarantined_and_defaults_return() {
        let dir = scratch("malformed");
        let path = dir.join("settings.json");
        fs::write(&path, b"{not json").unwrap();
        let settings = read(&path).unwrap();
        assert_eq!(settings.revision, 0);
        assert!(!path.exists());
        assert!(
            fs::read_dir(&dir)
                .unwrap()
                .filter_map(|entry| entry.ok())
                .any(|entry| entry.file_name().to_string_lossy().contains(".corrupt."))
        );
    }

    #[test]
    fn persisting_a_change_keeps_the_saved_trusted_flag_not_the_cli_override() {
        let dir = scratch("trusted-leak");
        let path = dir.join("settings.json");
        // settings.json on disk says trusted:false (prompt before pairing).
        write(
            &path,
            &Settings {
                trusted: false,
                ..Default::default()
            },
        )
        .unwrap();
        let on_disk = read(&path).unwrap();
        assert!(!on_disk.trusted);
        // A voice/route change built while running with the one-run CLI
        // override trusted=true must not persist that override.
        let changed = Settings {
            revision: 9,
            trusted: true,
            ..Default::default()
        };
        let changed = preserve_saved_trusted(changed, on_disk.trusted);
        write(&path, &changed).unwrap();
        let restored = read(&path).unwrap();
        assert!(!restored.trusted, "one-run --trusted must not persist");
        assert_eq!(restored.revision, 9);
        fs::remove_dir_all(dir).ok();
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
        assert!(
            !path.exists(),
            "unreadable settings are quarantined, not kept"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
