//! Single-writer persistence actor: every settings/trust write runs
//! strictly FIFO, one at a time, on a blocking thread, so concurrent
//! saves can never race or clobber fields the caller did not touch
//! (every save carries the full PersistedSettings/TrustStore value).
use crate::coordinator::CoordinatorInput;
use crate::log::warning;
use omamic_state::desktop::DesktopEvent;
use omamic_state::trust::TrustStore;
use omamic_state::types::{Code, OpId, PersistedSettings};
use std::path::{Path, PathBuf};
use tokio::sync::{mpsc, oneshot};

const SETTINGS_LIMIT: usize = 16 * 1024;
const TRUST_LIMIT: usize = 64 * 1024;

pub type LoadedSettings = PersistedSettings;

fn quarantine(path: &Path) {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let target = path.with_extension(format!("json.corrupt.{stamp}"));
    if let Err(error) = std::fs::rename(path, &target) {
        warning!(
            "could not quarantine corrupt file {}: {error}",
            path.display()
        );
    }
}

/// Loads settings, migrating legacy v2 JSON when the v3 shape does not
/// parse. Absent or unreadable settings fall back to defaults (a corrupt
/// file is quarantined beside the original first).
pub fn load_settings(path: &Path) -> LoadedSettings {
    let bytes = match crate::platform::read_limited(path, SETTINGS_LIMIT) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return PersistedSettings::default();
        }
        Err(error) => {
            warning!(
                "unable to read settings ({}); starting with defaults",
                error
            );
            quarantine(path);
            return PersistedSettings::default();
        }
    };
    if let Ok(settings) = serde_json::from_slice::<PersistedSettings>(&bytes) {
        return settings;
    }
    match PersistedSettings::from_v2_json(&bytes) {
        Ok(settings) => settings,
        Err(error) => {
            warning!("settings are not valid v2 or v3 JSON ({error}); quarantining");
            quarantine(path);
            PersistedSettings::default()
        }
    }
}

/// Loads the trust store, trying the v3 shape first and migrating the
/// legacy v2 file when that fails. An absent file is an empty store.
pub fn load_trust(path: &Path) -> Result<TrustStore, String> {
    let bytes = match crate::platform::read_limited(path, TRUST_LIMIT) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(TrustStore::new());
        }
        Err(error) => return Err(format!("unable to read trust file: {error}")),
    };
    if let Ok(trust) = serde_json::from_slice::<TrustStore>(&bytes) {
        return Ok(trust);
    }
    TrustStore::from_v2_json(&bytes).map_err(|error| format!("invalid trust file: {error}"))
}

enum PersistCommand {
    SaveSettings {
        op: OpId,
        settings: PersistedSettings,
    },
    SaveTrust {
        op: OpId,
        trust: TrustStore,
    },
    Flush(oneshot::Sender<()>),
}

/// Cloneable handle to the single writer task.
#[derive(Clone)]
pub struct PersistenceHandle {
    tx: mpsc::UnboundedSender<PersistCommand>,
}

impl PersistenceHandle {
    pub fn spawn(
        settings_path: PathBuf,
        trust_path: PathBuf,
        events: mpsc::UnboundedSender<CoordinatorInput>,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(command) = rx.recv().await {
                match command {
                    PersistCommand::SaveSettings { op, settings } => {
                        let result = write_settings(&settings_path, &settings).await;
                        emit(&events, DesktopEvent::SettingsPersisted { op, result });
                    }
                    PersistCommand::SaveTrust { op, trust } => {
                        write_trust(&trust_path, &events, op, &trust).await;
                    }
                    PersistCommand::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        Self { tx }
    }

    pub fn save_settings(&self, op: OpId, settings: PersistedSettings) {
        if self
            .tx
            .send(PersistCommand::SaveSettings { op, settings })
            .is_err()
        {
            warning!("persistence writer is gone; settings save lost");
        }
    }

    pub fn save_trust(&self, op: OpId, trust: TrustStore) {
        if self
            .tx
            .send(PersistCommand::SaveTrust { op, trust })
            .is_err()
        {
            warning!("persistence writer is gone; trust save lost");
        }
    }

    /// Resolves after every previously queued write has completed.
    pub async fn flush(&self) {
        let (done, rx) = oneshot::channel();
        if self.tx.send(PersistCommand::Flush(done)).is_ok() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), rx).await;
        }
    }
}

fn emit(events: &mpsc::UnboundedSender<CoordinatorInput>, event: DesktopEvent) {
    let _ = events.send(CoordinatorInput::Desktop(event));
}

async fn write_settings(path: &Path, settings: &PersistedSettings) -> Result<(), Code> {
    let bytes = serde_json::to_vec(settings).map_err(|_| Code::Invalid)?;
    let path = path.to_path_buf();
    let written = tokio::task::spawn_blocking(move || {
        crate::platform::write_atomic(&path, &bytes)
            .and_then(|()| crate::platform::sync_parent(path.parent().unwrap_or(path.as_path())))
    })
    .await;
    match written {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => {
            warning!("settings save failed: {error}");
            Err(Code::Busy)
        }
        Err(_) => Err(Code::Busy),
    }
}

enum TrustFail {
    Write,
    Sync,
}

async fn write_trust(
    path: &Path,
    events: &mpsc::UnboundedSender<CoordinatorInput>,
    op: OpId,
    trust: &TrustStore,
) {
    let bytes = match serde_json::to_vec(trust) {
        Ok(bytes) => bytes,
        Err(_) => {
            emit(
                events,
                DesktopEvent::TrustPersisted {
                    op,
                    result: Err(Code::Invalid),
                },
            );
            return;
        }
    };
    let path = path.to_path_buf();
    let written = tokio::task::spawn_blocking(move || {
        crate::platform::write_atomic(&path, &bytes).map_err(|_| TrustFail::Write)?;
        crate::platform::sync_parent(path.parent().unwrap_or(path.as_path()))
            .map_err(|_| TrustFail::Sync)
    })
    .await;
    match written {
        Ok(Ok(())) => emit(events, DesktopEvent::TrustPersisted { op, result: Ok(()) }),
        Ok(Err(TrustFail::Write)) => emit(
            events,
            DesktopEvent::TrustPersisted {
                op,
                result: Err(Code::Busy),
            },
        ),
        // The file was replaced but the directory sync failed: the new
        // trust data may not survive a crash, so the core must treat
        // storage as failed rather than trusting the save.
        Ok(Err(TrustFail::Sync)) => {
            emit(events, DesktopEvent::TrustPersisted { op, result: Ok(()) });
            emit(events, DesktopEvent::StorageDurabilityUncertain);
        }
        Err(_) => emit(
            events,
            DesktopEvent::TrustPersisted {
                op,
                result: Err(Code::Busy),
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omamic_state::types::{Revision, Suppression};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn scratch(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "omamic-persistence-{name}-{}-{stamp}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn settings_load_migrates_legacy_v2_json_preserving_fields() {
        let dir = scratch("v2");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            br#"{"revision":7,"route":{"Mirror":{"name":null}},"label":null,"voice":{"suppression":"rnnoise","level":"balanced","voice_chain":{"high_pass":true,"voice_gate_expander":false,"auto_leveling":true},"eq_db":[1,-2,3]},"trusted":true,"check_updates":false}"#,
        )
        .expect("write v2 settings");
        let loaded = load_settings(&path);
        assert_eq!(loaded.revision, Revision(7));
        assert!(loaded.saved_trusted);
        assert!(!loaded.check_updates, "check_updates preserved");
        assert_eq!(loaded.voice.suppression, Suppression::Rnnoise);
        assert_eq!(loaded.voice.eq_db[0].get(), 1);
        assert_eq!(loaded.voice.eq_db[1].get(), -2);
        assert!(!loaded.voice.voice_chain.voice_gate_expander);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_load_quarantines_corrupt_json_and_returns_defaults() {
        let dir = scratch("corrupt");
        let path = dir.join("settings.json");
        std::fs::write(&path, b"{not json").expect("write corrupt settings");
        let loaded = load_settings(&path);
        assert_eq!(loaded, PersistedSettings::default());
        assert!(!path.exists(), "corrupt file moved aside");
        let quarantined = std::fs::read_dir(&dir)
            .expect("read scratch dir")
            .filter_map(|entry| entry.ok())
            .any(|entry| entry.file_name().to_string_lossy().contains(".corrupt."));
        assert!(quarantined, "a .corrupt. quarantine file exists");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn serialized_writer_preserves_fifo_order_without_clobbering_check_updates() {
        let dir = scratch("fifo");
        let settings_path = dir.join("settings.json");
        let trust_path = dir.join("identity.json");
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let handle = PersistenceHandle::spawn(settings_path.clone(), trust_path, events_tx);

        let first = PersistedSettings {
            revision: Revision(1),
            check_updates: false,
            voice: omamic_state::types::VoiceSettings {
                suppression: Suppression::Rnnoise,
                ..Default::default()
            },
            ..Default::default()
        };
        let second = PersistedSettings {
            revision: Revision(2),
            ..first.clone()
        };

        handle.save_settings(OpId(1), first);
        handle.save_settings(OpId(2), second.clone());
        handle.flush().await;

        // Acknowledgements arrive in FIFO order, both successful.
        for expected_op in [OpId(1), OpId(2)] {
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), events_rx.recv())
                .await
                .expect("persist ack in time")
                .expect("persist ack");
            match event {
                CoordinatorInput::Desktop(DesktopEvent::SettingsPersisted { op, result }) => {
                    assert_eq!(op, expected_op);
                    assert_eq!(result, Ok(()));
                }
                _ => panic!("expected SettingsPersisted, got another coordinator input"),
            }
        }
        let loaded = load_settings(&settings_path);
        assert_eq!(loaded, second, "last write wins, whole value preserved");
        assert!(!loaded.check_updates);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
