//! Windows-only internal helper commands (audio defaults snapshot/restore and VB-CABLE setup).
//!
//! Full COM / VB-CABLE implementations plug in during Phase 3 on Windows. On non-Windows
//! targets these entrypoints return descriptive errors while keeping the atomic JSON snapshot
//! format and serialization helpers tested cross-platform.

#[cfg(any(windows, test))]
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::ExitCode;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(any(windows, test))]
const MAX_SNAPSHOT_BYTES: usize = 256 * 1024;

#[cfg(any(windows, test))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioEndpointRecord {
    pub id: String,
    pub friendly_name: String,
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDefaultsSnapshot {
    pub captured_at_unix: u64,
    pub render_console: Option<AudioEndpointRecord>,
    pub render_communications: Option<AudioEndpointRecord>,
    pub capture_console: Option<AudioEndpointRecord>,
    pub capture_communications: Option<AudioEndpointRecord>,
}

/// Writes an [`AudioDefaultsSnapshot`] as pretty JSON atomically using platform private writes.
#[cfg(any(windows, test))]
pub fn write_snapshot_file(path: &Path, snapshot: &AudioDefaultsSnapshot) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        crate::platform::create_directory(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(snapshot)?;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err("audio defaults snapshot exceeds size limit".into());
    }
    crate::platform::write_atomic(path, &bytes)?;
    Ok(())
}

/// Reads and validates an [`AudioDefaultsSnapshot`] from JSON.
#[cfg(any(windows, test))]
pub fn read_snapshot_file(path: &Path) -> Result<AudioDefaultsSnapshot> {
    let bytes = crate::platform::read_limited(path, MAX_SNAPSHOT_BYTES)?;
    let snapshot: AudioDefaultsSnapshot = serde_json::from_slice(&bytes)?;
    Ok(snapshot)
}

#[cfg(not(windows))]
pub fn audio_snapshot(out: &Path) -> Result<()> {
    let _ = out;
    Err("Windows-only internal helper: audio-snapshot is not supported on this platform".into())
}

#[cfg(not(windows))]
pub fn audio_restore(input: &Path) -> Result<()> {
    let _ = input;
    Err("Windows-only internal helper: audio-restore is not supported on this platform".into())
}

#[cfg(not(windows))]
pub fn setup_vbcable(snapshot_restore: bool) -> Result<ExitCode> {
    let _ = snapshot_restore;
    Err("Windows-only internal helper: setup-vbcable is not supported on this platform".into())
}

#[cfg(windows)]
pub fn audio_snapshot(out: &Path) -> Result<()> {
    let _ = out;
    Err("Windows audio-snapshot COM implementation is scheduled for Phase 3".into())
}

#[cfg(windows)]
pub fn audio_restore(input: &Path) -> Result<()> {
    let _ = input;
    Err("Windows audio-restore COM implementation is scheduled for Phase 3".into())
}

#[cfg(windows)]
pub fn setup_vbcable(snapshot_restore: bool) -> Result<ExitCode> {
    let _ = snapshot_restore;
    Err("Windows setup-vbcable implementation is scheduled for Phase 3".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(label: &str) -> PathBuf {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).expect("nonce");
        let dir = std::env::temp_dir().join(format!(
            "omamic-internal-{label}-{:016x}",
            u64::from_ne_bytes(nonce)
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn snapshot_atomic_json_round_trips() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("nested").join("audio-defaults.json");
        let snapshot = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_000,
            render_console: Some(AudioEndpointRecord {
                id: "{0.0.0.00000000}.{render-console}".into(),
                friendly_name: "Speakers (Realtek)".into(),
            }),
            render_communications: Some(AudioEndpointRecord {
                id: "{0.0.0.00000000}.{render-comm}".into(),
                friendly_name: "Headset Earphone".into(),
            }),
            capture_console: None,
            capture_communications: Some(AudioEndpointRecord {
                id: "{0.0.1.00000000}.{capture-comm}".into(),
                friendly_name: "Microphone Array".into(),
            }),
        };

        write_snapshot_file(&path, &snapshot).expect("write snapshot");
        let reloaded = read_snapshot_file(&path).expect("read snapshot");
        assert_eq!(reloaded, snapshot);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_snapshot_rejects_corrupt_json() {
        let dir = temp_dir("corrupt");
        let path = dir.join("bad.json");
        fs::write(&path, b"{not valid json").expect("write bad json");
        assert!(read_snapshot_file(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_helpers_return_clear_errors() {
        let path = Path::new("/tmp/omamic-unused-snapshot.json");
        let err = audio_snapshot(path).expect_err("audio_snapshot must fail off Windows");
        assert!(err.to_string().contains("Windows-only internal helper"));
        let err = audio_restore(path).expect_err("audio_restore must fail off Windows");
        assert!(err.to_string().contains("Windows-only internal helper"));
        let err = setup_vbcable(true).expect_err("setup_vbcable must fail off Windows");
        assert!(err.to_string().contains("Windows-only internal helper"));
    }
}
