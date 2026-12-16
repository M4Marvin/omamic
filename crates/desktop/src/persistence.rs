use crate::coordinator::CoordinatorInput;
use crate::log::warning;
use omamic_state::desktop::DesktopEvent;
use omamic_state::trust::TrustStore;
use omamic_state::types::{Code, OpId, PersistedSettings};
use std::path::{Path, PathBuf};
use tokio::sync::{mpsc, oneshot};

const SETTINGS_LIMIT: usize = 16 * 1024;
const TRUST_LIMIT: usize = 64 * 1024;

#[derive(Clone)]
pub struct LoadedSettings {
    pub settings: PersistedSettings,
    pub paired_empty: bool,
    pub trust: Result<TrustStore, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PersistError {
    WriteFailed(String),
    SyncUncertain(String),
}

impl std::fmt::Display for PersistError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PersistError::WriteFailed(message) => {
                write!(f, "persist failed before rename: {message}")
            }
            PersistError::SyncUncertain(message) => write!(
                f,
                "persist replaced on disk but sync failed; durability uncertain: {message}"
            ),
        }
    }
}

impl std::error::Error for PersistError {}

#[derive(Clone, Debug)]
pub struct DesktopStore {
    dir: PathBuf,
}

impl DesktopStore {
    pub fn open(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn identity_path(&self) -> PathBuf {
        self.dir.join("identity.json")
    }

    fn trust_path(&self) -> PathBuf {
        self.dir.join("trust.json")
    }

    fn settings_path(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    pub fn load_settings(&self) -> PersistedSettings {
        let path = self.settings_path();
        let bytes = match crate::platform::read_limited(&path, SETTINGS_LIMIT) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return PersistedSettings::default();
            }
            Err(error) => {
                warning!(
                    "unable to read settings ({}); starting with defaults",
                    error
                );
                quarantine(&path);
                return PersistedSettings::default();
            }
        };
        match serde_json::from_slice::<PersistedSettings>(&bytes) {
            Ok(settings) => settings,
            Err(error) => {
                warning!("settings are not valid v3 JSON ({error}); quarantining");
                quarantine(&path);
                PersistedSettings::default()
            }
        }
    }

    pub fn load_trust(&self) -> Result<TrustStore, String> {
        match crate::platform::read_limited(&self.trust_path(), TRUST_LIMIT) {
            Ok(bytes) => serde_json::from_slice::<TrustStore>(&bytes)
                .map_err(|error| format!("invalid trust file: {error}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(TrustStore::default()),
            Err(error) => Err(format!("unable to read trust file: {error}")),
        }
    }

    pub fn load_or_create_identity(
        &self,
    ) -> std::result::Result<crate::identity::Identity, Box<dyn std::error::Error>> {
        crate::identity::load_or_create(&self.identity_path())
    }

    pub fn write_trust(&self, trust: &TrustStore) -> Result<(), PersistError> {
        let bytes = serde_json::to_vec(trust)
            .map_err(|error| PersistError::WriteFailed(error.to_string()))?;
        crate::platform::write_atomic(&self.trust_path(), &bytes)
            .map_err(|error| PersistError::WriteFailed(error.to_string()))?;
        crate::platform::sync_parent(&self.dir)
            .map_err(|error| PersistError::SyncUncertain(error.to_string()))
    }

    pub fn write_settings(&self, settings: &PersistedSettings) -> Result<(), PersistError> {
        let bytes = serde_json::to_vec(settings)
            .map_err(|error| PersistError::WriteFailed(error.to_string()))?;
        crate::platform::write_atomic(&self.settings_path(), &bytes)
            .map_err(|error| PersistError::WriteFailed(error.to_string()))?;
        crate::platform::sync_parent(&self.dir)
            .map_err(|error| PersistError::SyncUncertain(error.to_string()))
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PersistKind {
    Trust,
    Settings,
}

fn emit_result(
    events: &mpsc::UnboundedSender<CoordinatorInput>,
    kind: PersistKind,
    op: OpId,
    result: Result<(), PersistError>,
) {
    let persisted = |result: Result<(), Code>| match kind {
        PersistKind::Trust => DesktopEvent::TrustPersisted { op, result },
        PersistKind::Settings => DesktopEvent::SettingsPersisted { op, result },
    };
    match result {
        Ok(()) => emit(events, persisted(Ok(()))),
        Err(PersistError::WriteFailed(message)) => {
            warning!("{kind:?} save failed before rename: {message}");
            emit(events, persisted(Err(Code::Busy)));
        }
        Err(PersistError::SyncUncertain(message)) => {
            warning!("{kind:?} save synced uncertain: {message}");
            emit(events, persisted(Err(Code::Busy)));
            emit(events, DesktopEvent::StorageDurabilityUncertain);
        }
    }
}

#[derive(Clone)]
pub struct PersistenceHandle {
    tx: mpsc::UnboundedSender<PersistCommand>,
    events: mpsc::UnboundedSender<CoordinatorInput>,
}

impl PersistenceHandle {
    pub fn spawn(store: DesktopStore, events: mpsc::UnboundedSender<CoordinatorInput>) -> Self {
        let handle_events = events.clone();
        let (tx, mut rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(command) = rx.recv().await {
                match command {
                    PersistCommand::SaveSettings { op, settings } => {
                        let writer = store.clone();
                        let written =
                            tokio::task::spawn_blocking(move || writer.write_settings(&settings))
                                .await;
                        let result = written.unwrap_or_else(|_| {
                            Err(PersistError::WriteFailed(
                                "settings writer task failed".into(),
                            ))
                        });
                        emit_result(&events, PersistKind::Settings, op, result);
                    }
                    PersistCommand::SaveTrust { op, trust } => {
                        let writer = store.clone();
                        let written =
                            tokio::task::spawn_blocking(move || writer.write_trust(&trust)).await;
                        let result = written.unwrap_or_else(|_| {
                            Err(PersistError::WriteFailed("trust writer task failed".into()))
                        });
                        emit_result(&events, PersistKind::Trust, op, result);
                    }
                    PersistCommand::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        Self {
            tx,
            events: handle_events,
        }
    }

    pub fn save_settings(&self, op: OpId, settings: PersistedSettings) {
        if self
            .tx
            .send(PersistCommand::SaveSettings { op, settings })
            .is_err()
        {
            warning!("persistence writer is gone; reporting settings save failed");
            emit(
                &self.events,
                DesktopEvent::SettingsPersisted {
                    op,
                    result: Err(Code::Busy),
                },
            );
        }
    }

    pub fn save_trust(&self, op: OpId, trust: TrustStore) {
        if self
            .tx
            .send(PersistCommand::SaveTrust { op, trust })
            .is_err()
        {
            warning!("persistence writer is gone; reporting trust save failed");
            emit(
                &self.events,
                DesktopEvent::TrustPersisted {
                    op,
                    result: Err(Code::Busy),
                },
            );
        }
    }

    pub async fn flush(&self) -> Result<(), String> {
        let (done, rx) = oneshot::channel();
        self.tx
            .send(PersistCommand::Flush(done))
            .map_err(|_| "persistence writer is gone".to_string())?;
        tokio::time::timeout(std::time::Duration::from_secs(5), rx)
            .await
            .map_err(|_| "persistence flush timed out".to_string())?
            .map_err(|_| "persistence writer dropped the flush acknowledgement".to_string())
    }
}

fn emit(events: &mpsc::UnboundedSender<CoordinatorInput>, event: DesktopEvent) {
    let _ = events.send(CoordinatorInput::Desktop(event));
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
    fn settings_load_quarantines_corrupt_json_and_returns_defaults() {
        let dir = scratch("corrupt");
        let path = dir.join("settings.json");
        std::fs::write(&path, b"{not json").expect("write corrupt settings");
        let loaded = DesktopStore::open(dir.clone()).load_settings();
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
        let store = DesktopStore::open(dir.clone());
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let handle = PersistenceHandle::spawn(store.clone(), events_tx);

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
        handle.flush().await.expect("flush completes");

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
        let loaded = store.load_settings();
        assert_eq!(loaded, second, "last write wins, whole value preserved");
        assert!(!loaded.check_updates);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_store_load_trust_fails_closed_on_corrupt_trust_json() {
        let dir = scratch("corrupt-trust");
        std::fs::write(dir.join("trust.json"), b"{not json").expect("write corrupt trust");
        let store = DesktopStore::open(dir.clone());
        assert!(
            store.load_trust().is_err(),
            "corrupt trust.json must fail closed, never decode as empty"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn sync_uncertain_emits_err_before_storage_durability_uncertain() {
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        emit_result(
            &events_tx,
            PersistKind::Trust,
            OpId(1),
            Err(PersistError::SyncUncertain("dirsync failed".into())),
        );
        emit_result(
            &events_tx,
            PersistKind::Settings,
            OpId(2),
            Err(PersistError::SyncUncertain("dirsync failed".into())),
        );
        match events_rx.recv().await.expect("trust persisted event") {
            CoordinatorInput::Desktop(DesktopEvent::TrustPersisted { op, result }) => {
                assert_eq!(op, OpId(1));
                assert_eq!(result, Err(Code::Busy));
            }
            _other => panic!("expected TrustPersisted Err first"),
        }
        match events_rx.recv().await.expect("storage uncertain event") {
            CoordinatorInput::Desktop(DesktopEvent::StorageDurabilityUncertain) => {}
            _other => panic!("expected StorageDurabilityUncertain second"),
        }
        match events_rx.recv().await.expect("settings persisted event") {
            CoordinatorInput::Desktop(DesktopEvent::SettingsPersisted { op, result }) => {
                assert_eq!(op, OpId(2));
                assert_eq!(result, Err(Code::Busy));
            }
            _other => panic!("expected SettingsPersisted Err first"),
        }
        match events_rx.recv().await.expect("storage uncertain event") {
            CoordinatorInput::Desktop(DesktopEvent::StorageDurabilityUncertain) => {}
            _other => panic!("expected StorageDurabilityUncertain second"),
        }
    }

    #[test]
    fn dead_actor_immediately_reports_busy_for_settings_and_trust() {
        let (closed_tx, closed_rx) = mpsc::unbounded_channel();
        drop(closed_rx);
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let handle = PersistenceHandle {
            tx: closed_tx,
            events: events_tx,
        };
        handle.save_settings(OpId(3), PersistedSettings::default());
        match events_rx.try_recv().expect("immediate settings failure") {
            CoordinatorInput::Desktop(DesktopEvent::SettingsPersisted { op, result }) => {
                assert_eq!(op, OpId(3));
                assert_eq!(result, Err(Code::Busy));
            }
            _other => panic!("expected SettingsPersisted Busy"),
        }
        handle.save_trust(OpId(4), TrustStore::new());
        match events_rx.try_recv().expect("immediate trust failure") {
            CoordinatorInput::Desktop(DesktopEvent::TrustPersisted { op, result }) => {
                assert_eq!(op, OpId(4));
                assert_eq!(result, Err(Code::Busy));
            }
            _other => panic!("expected TrustPersisted Busy"),
        }
    }
}
