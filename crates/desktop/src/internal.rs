//! Windows-only internal helper commands (audio defaults snapshot/restore and VB-CABLE setup).
//!
//! Full COM / VB-CABLE implementations live in `crate::windows::audio_policy` on Windows. On
//! non-Windows targets these entrypoints return descriptive errors while keeping the atomic JSON
//! snapshot format, restore planning, and download URL validation helpers tested cross-platform.

#[cfg(any(windows, test))]
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::ExitCode;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(any(windows, test))]
const MAX_SNAPSHOT_BYTES: usize = 256 * 1024;
#[cfg(windows)]
pub const VBCABLE_OFFICIAL_PAGE_URL: &str = "https://vb-audio.com/Cable/";
#[cfg(windows)]
pub const VBCABLE_DEFAULT_ZIP_URL: &str =
    "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip";
#[cfg(windows)]
pub const VBCABLE_REBOOT_MARKER: &str = "VBCABLE_REBOOT_REQUIRED=1";
#[cfg(windows)]
pub const VBCABLE_PACK_SHA256: &str =
    "bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90";
#[cfg(windows)]
pub const VBCABLE_SIGNER_SUBJECT_MARKERS: &[&str] = &["burel vincent", "entrepreneur individuel"];
#[cfg(windows)]
pub const DEFAULT_BACKUP_FILE_NAME: &str = "audio-defaults-backup.json";
#[cfg(windows)]
pub const PENDING_RESTORE_FILE_NAME: &str = "pending-vbcable-restore.json";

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

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointFlow {
    Render,
    Capture,
}

#[cfg(any(windows, test))]
impl EndpointFlow {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Render => "render",
            Self::Capture => "capture",
        }
    }
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreFlow {
    All,
    RenderOnly,
    #[allow(dead_code)]
    CaptureOnly,
}

#[cfg(any(windows, test))]
impl RestoreFlow {
    fn includes_render(self) -> bool {
        matches!(self, Self::All | Self::RenderOnly)
    }

    fn includes_capture(self) -> bool {
        matches!(self, Self::All | Self::CaptureOnly)
    }
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointRole {
    Console,
    Multimedia,
    Communications,
}

#[cfg(windows)]
impl EndpointRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Console => "eConsole",
            Self::Multimedia => "eMultimedia",
            Self::Communications => "eCommunications",
        }
    }
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreAction {
    pub flow: EndpointFlow,
    pub target: AudioEndpointRecord,
    pub replaced_name: String,
    pub roles: &'static [EndpointRole],
}

#[cfg(any(windows, test))]
pub fn is_vbcable_render_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("cable input")
        || lower.contains("vbaudiovacmme")
        || lower.contains("vbaudiovacwdm")
}

#[cfg(any(windows, test))]
pub fn is_vbcable_capture_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("cable output")
        || lower.contains("vbaudiovacmme")
        || lower.contains("vbaudiovacwdm")
}

#[cfg(any(windows, test))]
const ROLES_ALL: &[EndpointRole] = &[
    EndpointRole::Console,
    EndpointRole::Multimedia,
    EndpointRole::Communications,
];
#[cfg(any(windows, test))]
const ROLES_CONSOLE_MULTIMEDIA: &[EndpointRole] =
    &[EndpointRole::Console, EndpointRole::Multimedia];
#[cfg(any(windows, test))]
const ROLES_COMMUNICATIONS: &[EndpointRole] = &[EndpointRole::Communications];

#[cfg(any(windows, test))]
struct FlowPair<'a> {
    saved_console: Option<&'a AudioEndpointRecord>,
    saved_comm: Option<&'a AudioEndpointRecord>,
    current_console: Option<&'a AudioEndpointRecord>,
    current_comm: Option<&'a AudioEndpointRecord>,
}

#[cfg(any(windows, test))]
fn plan_flow_restores(
    flow: EndpointFlow,
    pair: FlowPair<'_>,
    is_vbcable: &dyn Fn(&AudioEndpointRecord) -> bool,
    is_available: &dyn Fn(&str) -> bool,
    actions: &mut Vec<RestoreAction>,
    warnings: &mut Vec<String>,
) {
    let flow_name = flow.as_str();
    let mut handled_comm = false;

    if let (Some(saved), Some(current)) = (pair.saved_console, pair.current_console)
        && !is_vbcable(saved)
        && is_vbcable(current)
        && saved.id != current.id
    {
        let current_comm_replaced = pair.current_comm.is_none_or(is_vbcable);
        let comm_matches_console =
            current_comm_replaced && pair.saved_comm.is_none_or(|comm| comm.id == saved.id);
        if is_available(&saved.id) {
            let roles = if comm_matches_console {
                handled_comm = true;
                ROLES_ALL
            } else {
                ROLES_CONSOLE_MULTIMEDIA
            };
            actions.push(RestoreAction {
                flow,
                target: saved.clone(),
                replaced_name: current.friendly_name.clone(),
                roles,
            });
        } else {
            if comm_matches_console {
                handled_comm = true;
            }
            warnings.push(format!(
                "saved default {flow_name} console device '{}' is no longer available; skipping restore",
                saved.friendly_name
            ));
        }
    }

    if !handled_comm
        && let (Some(saved), Some(current)) = (pair.saved_comm, pair.current_comm)
        && !is_vbcable(saved)
        && is_vbcable(current)
        && saved.id != current.id
    {
        if is_available(&saved.id) {
            actions.push(RestoreAction {
                flow,
                target: saved.clone(),
                replaced_name: current.friendly_name.clone(),
                roles: ROLES_COMMUNICATIONS,
            });
        } else {
            warnings.push(format!(
                "saved default {flow_name} communications device '{}' is no longer available; skipping restore",
                saved.friendly_name
            ));
        }
    }
}

/// Returns true when a snapshot contains at least one non-VB-CABLE endpoint worth preserving.
#[cfg(any(windows, test))]
pub fn snapshot_has_non_vbcable_endpoint(
    snapshot: &AudioDefaultsSnapshot,
    is_render_vbcable: &dyn Fn(&AudioEndpointRecord) -> bool,
    is_capture_vbcable: &dyn Fn(&AudioEndpointRecord) -> bool,
) -> bool {
    let keep = |record: &Option<AudioEndpointRecord>,
                is_vbcable: &dyn Fn(&AudioEndpointRecord) -> bool| {
        record
            .as_ref()
            .is_some_and(|endpoint| !is_vbcable(endpoint))
    };
    keep(&snapshot.render_console, is_render_vbcable)
        || keep(&snapshot.render_communications, is_render_vbcable)
        || keep(&snapshot.capture_console, is_capture_vbcable)
        || keep(&snapshot.capture_communications, is_capture_vbcable)
}

/// Preserves the first good original defaults snapshot instead of overwriting it later.
#[cfg(any(windows, test))]
pub fn should_write_defaults_backup(
    existing: Option<&AudioDefaultsSnapshot>,
    current: &AudioDefaultsSnapshot,
    is_render_vbcable: &dyn Fn(&AudioEndpointRecord) -> bool,
    is_capture_vbcable: &dyn Fn(&AudioEndpointRecord) -> bool,
) -> bool {
    if existing.is_some_and(|snapshot| {
        snapshot_has_non_vbcable_endpoint(snapshot, is_render_vbcable, is_capture_vbcable)
    }) {
        return false;
    }
    snapshot_has_non_vbcable_endpoint(current, is_render_vbcable, is_capture_vbcable)
}

/// Returns true when `candidate` canonicalizes strictly inside `root`.
#[cfg(any(windows, test))]
pub fn path_is_within_root(root: &Path, candidate: &Path) -> bool {
    let (Ok(root), Ok(candidate)) = (root.canonicalize(), candidate.canonicalize()) else {
        return false;
    };
    candidate.starts_with(root)
}

/// Computes SHA-256 hex digest used to pin downloaded installer archives.
#[cfg(any(windows, test))]
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Verifies a downloaded payload against a pinned lowercase SHA-256 digest.
#[cfg(any(windows, test))]
pub fn verify_pinned_sha256(bytes: &[u8], expected_hex: &str) -> bool {
    sha256_hex(bytes).eq_ignore_ascii_case(expected_hex.trim())
}

/// Computes which default audio endpoints should be restored after VB-CABLE installation.
///
/// Only replaces endpoints that are currently VB-CABLE and were previously non-VB-CABLE.
/// Missing saved devices emit warnings instead of errors so installation never fails.
#[cfg(any(windows, test))]
pub fn plan_default_restores(
    saved: &AudioDefaultsSnapshot,
    current: &AudioDefaultsSnapshot,
    flow: RestoreFlow,
    is_render_vbcable: &dyn Fn(&AudioEndpointRecord) -> bool,
    is_capture_vbcable: &dyn Fn(&AudioEndpointRecord) -> bool,
    is_available: &dyn Fn(&str) -> bool,
) -> (Vec<RestoreAction>, Vec<String>) {
    let mut actions = Vec::new();
    let mut warnings = Vec::new();

    if flow.includes_render() {
        plan_flow_restores(
            EndpointFlow::Render,
            FlowPair {
                saved_console: saved.render_console.as_ref(),
                saved_comm: saved.render_communications.as_ref(),
                current_console: current.render_console.as_ref(),
                current_comm: current.render_communications.as_ref(),
            },
            is_render_vbcable,
            is_available,
            &mut actions,
            &mut warnings,
        );
    }
    if flow.includes_capture() {
        plan_flow_restores(
            EndpointFlow::Capture,
            FlowPair {
                saved_console: saved.capture_console.as_ref(),
                saved_comm: saved.capture_communications.as_ref(),
                current_console: current.capture_console.as_ref(),
                current_comm: current.capture_communications.as_ref(),
            },
            is_capture_vbcable,
            is_available,
            &mut actions,
            &mut warnings,
        );
    }

    (actions, warnings)
}

/// Parses an HTTPS URL into `(host, port, path_and_query)`. Rejects HTTP, credentials, and invalid chars.
#[cfg(any(windows, test))]
pub fn parse_https_url(url: &str) -> Option<(String, u16, String)> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return None;
    }
    let rest = trimmed.strip_prefix("https://")?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() || authority.contains('@') || authority.contains('?') {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && !h.contains(':') => {
            let port: u16 = p.parse().ok()?;
            if port == 0 {
                return None;
            }
            (h, port)
        }
        Some(_) => return None,
        None => (authority, 443),
    };
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return None;
    }
    Some((host.to_owned(), port, path.to_owned()))
}

/// Extracts an official VB-CABLE driver pack zip URL from the VB-Audio download page HTML.
#[cfg(any(windows, test))]
pub fn parse_vbcable_zip_url(html: &str) -> Option<String> {
    let mut rest = html;
    while let Some(idx) = rest.find("href=") {
        rest = &rest[idx + "href=".len()..];
        let (raw_url, after) = if let Some(quoted) = rest.strip_prefix('"') {
            quoted.split_once('"')?
        } else if let Some(quoted) = rest.strip_prefix('\'') {
            quoted.split_once('\'')?
        } else {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(rest.len());
            (&rest[..end], &rest[end..])
        };
        rest = after;

        let candidate = raw_url.trim();
        let normalized = if candidate.starts_with("https://download.vb-audio.com/") {
            candidate.to_owned()
        } else if candidate.starts_with("/Download_CABLE/") {
            format!("https://download.vb-audio.com{candidate}")
        } else if candidate.starts_with("Download_CABLE/") {
            format!("https://download.vb-audio.com/{candidate}")
        } else {
            continue;
        };

        let lower = normalized.to_ascii_lowercase();
        if lower.starts_with("https://download.vb-audio.com/download_cable/")
            && lower.contains("vbcable_driver_pack")
            && lower.ends_with(".zip")
            && !normalized.contains("..")
            && parse_https_url(&normalized).is_some()
        {
            return Some(normalized);
        }
    }
    None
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
    let snapshot = crate::windows::audio_policy::snapshot_defaults()?;
    write_snapshot_file(out, &snapshot)?;
    crate::log::info!("saved Windows audio defaults snapshot to {}", out.display());
    Ok(())
}

#[cfg(windows)]
pub fn audio_restore(input: &Path) -> Result<()> {
    let snapshot = read_snapshot_file(input)?;
    let restored = crate::windows::audio_policy::restore_defaults(&snapshot, RestoreFlow::All)?;
    if restored.is_empty() {
        crate::log::info!("no default audio endpoints required restoration");
    } else {
        crate::log::info!("restored {} default audio endpoint(s)", restored.len());
    }
    Ok(())
}

#[cfg(windows)]
pub fn setup_vbcable(snapshot_restore: bool) -> Result<ExitCode> {
    crate::windows::audio_policy::setup_vbcable(snapshot_restore)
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

    fn rec(id: &str, name: &str) -> Option<AudioEndpointRecord> {
        Some(AudioEndpointRecord {
            id: id.into(),
            friendly_name: name.into(),
        })
    }

    #[test]
    fn snapshot_atomic_json_round_trips() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("nested").join("audio-defaults.json");
        let snapshot = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_000,
            render_console: rec("{0.0.0.00000000}.{render-console}", "Speakers (Realtek)"),
            render_communications: rec("{0.0.0.00000000}.{render-comm}", "Headset Earphone"),
            capture_console: None,
            capture_communications: rec("{0.0.1.00000000}.{capture-comm}", "Microphone Array"),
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

    #[test]
    fn restore_plan_restores_speaker_when_replaced_by_vbcable() {
        let saved = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_000,
            render_console: rec("{spk}", "Speakers (Realtek(R) Audio)"),
            render_communications: rec("{spk}", "Speakers (Realtek(R) Audio)"),
            capture_console: rec("{mic}", "Microphone Array"),
            capture_communications: rec("{mic}", "Microphone Array"),
        };
        let current = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_010,
            render_console: rec("{vbc-r}", "CABLE Input (VB-Audio Virtual Cable)"),
            render_communications: rec("{vbc-r}", "CABLE Input (VB-Audio Virtual Cable)"),
            capture_console: rec("{mic}", "Microphone Array"),
            capture_communications: rec("{mic}", "Microphone Array"),
        };

        let (actions, warnings) = plan_default_restores(
            &saved,
            &current,
            RestoreFlow::All,
            &|r| is_vbcable_render_name(&r.friendly_name),
            &|r| is_vbcable_capture_name(&r.friendly_name),
            &|id| id == "{spk}" || id == "{mic}",
        );
        assert!(warnings.is_empty());
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].flow, EndpointFlow::Render);
        assert_eq!(actions[0].target.id, "{spk}");
        assert_eq!(actions[0].roles, ROLES_ALL);
        assert!(actions[0].replaced_name.contains("CABLE Input"));
    }

    #[test]
    fn restore_plan_preserves_distinct_communications_endpoint() {
        let saved = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_000,
            render_console: rec("{spk}", "Speakers (Realtek)"),
            render_communications: rec("{headset}", "Headset Earphone"),
            capture_console: None,
            capture_communications: None,
        };
        let current = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_010,
            render_console: rec("{vbc-r}", "VBAudioVACMME"),
            render_communications: rec("{headset}", "Headset Earphone"),
            capture_console: None,
            capture_communications: None,
        };

        let (actions, warnings) = plan_default_restores(
            &saved,
            &current,
            RestoreFlow::All,
            &|r| is_vbcable_render_name(&r.friendly_name),
            &|r| is_vbcable_capture_name(&r.friendly_name),
            &|_| true,
        );
        assert!(warnings.is_empty());
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].target.id, "{spk}");
        assert_eq!(actions[0].roles, ROLES_CONSOLE_MULTIMEDIA);
    }

    #[test]
    fn restore_plan_warns_and_skips_when_saved_device_disappeared() {
        let saved = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_000,
            render_console: rec("{gone}", "USB DAC (Unplugged)"),
            render_communications: rec("{gone}", "USB DAC (Unplugged)"),
            capture_console: None,
            capture_communications: None,
        };
        let current = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_010,
            render_console: rec("{vbc-r}", "CABLE Input (VB-Audio Virtual Cable)"),
            render_communications: rec("{vbc-r}", "CABLE Input (VB-Audio Virtual Cable)"),
            capture_console: None,
            capture_communications: None,
        };

        let (actions, warnings) = plan_default_restores(
            &saved,
            &current,
            RestoreFlow::All,
            &|r| is_vbcable_render_name(&r.friendly_name),
            &|r| is_vbcable_capture_name(&r.friendly_name),
            &|id| id != "{gone}",
        );
        assert!(actions.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("USB DAC (Unplugged)"));
    }

    #[test]
    fn restore_plan_noops_for_non_vbcable_or_prior_vbcable() {
        let saved = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_000,
            render_console: rec("{vbc-old}", "CABLE Input (VB-Audio Virtual Cable)"),
            render_communications: rec("{vbc-old}", "CABLE Input (VB-Audio Virtual Cable)"),
            capture_console: rec("{mic-a}", "Desk Mic"),
            capture_communications: rec("{mic-a}", "Desk Mic"),
        };
        let current = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_010,
            render_console: rec("{vbc-new}", "VBAudioVACWDM"),
            render_communications: rec("{vbc-new}", "VBAudioVACWDM"),
            capture_console: rec("{mic-b}", "Webcam Mic"),
            capture_communications: rec("{mic-b}", "Webcam Mic"),
        };

        let (actions, warnings) = plan_default_restores(
            &saved,
            &current,
            RestoreFlow::All,
            &|r| is_vbcable_render_name(&r.friendly_name),
            &|r| is_vbcable_capture_name(&r.friendly_name),
            &|_| true,
        );
        assert!(actions.is_empty());
        assert!(warnings.is_empty());
    }

    #[test]
    fn restore_plan_handles_capture_endpoint_replacement() {
        let saved = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_000,
            render_console: None,
            render_communications: None,
            capture_console: rec("{mic-a}", "Yeti Stereo Microphone"),
            capture_communications: rec("{mic-b}", "Headset Mic"),
        };
        let current = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_010,
            render_console: None,
            render_communications: None,
            capture_console: rec("{vbc-c}", "CABLE Output (VB-Audio Virtual Cable)"),
            capture_communications: rec("{vbc-c}", "CABLE Output (VB-Audio Virtual Cable)"),
        };

        let (actions, warnings) = plan_default_restores(
            &saved,
            &current,
            RestoreFlow::All,
            &|r| is_vbcable_render_name(&r.friendly_name),
            &|r| is_vbcable_capture_name(&r.friendly_name),
            &|_| true,
        );
        assert!(warnings.is_empty());
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].flow, EndpointFlow::Capture);
        assert_eq!(actions[0].target.id, "{mic-a}");
        assert_eq!(actions[0].roles, ROLES_CONSOLE_MULTIMEDIA);
        assert_eq!(actions[1].flow, EndpointFlow::Capture);
        assert_eq!(actions[1].target.id, "{mic-b}");
        assert_eq!(actions[1].roles, ROLES_COMMUNICATIONS);
    }

    #[test]
    fn restore_plan_does_not_add_communications_when_saved_comm_absent_and_current_comm_physical() {
        let saved = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_000,
            render_console: rec("{spk}", "Speakers (Realtek)"),
            render_communications: None,
            capture_console: rec("{mic}", "Desk Mic"),
            capture_communications: None,
        };
        let current = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_010,
            render_console: rec("{vbc-r}", "CABLE Input (VB-Audio Virtual Cable)"),
            render_communications: rec("{headset}", "Physical Headset"),
            capture_console: rec("{vbc-c}", "CABLE Output (VB-Audio Virtual Cable)"),
            capture_communications: rec("{webcam}", "Physical Webcam Mic"),
        };

        let (actions, warnings) = plan_default_restores(
            &saved,
            &current,
            RestoreFlow::All,
            &|r| is_vbcable_render_name(&r.friendly_name),
            &|r| is_vbcable_capture_name(&r.friendly_name),
            &|_| true,
        );
        assert!(warnings.is_empty());
        let render_action = actions
            .iter()
            .find(|action| action.flow == EndpointFlow::Render)
            .expect("render console restore planned");
        assert_eq!(render_action.roles, ROLES_CONSOLE_MULTIMEDIA);
        assert_eq!(render_action.target.id, "{spk}");
        assert!(
            !actions
                .iter()
                .any(|action| action.roles.contains(&EndpointRole::Communications)),
            "physical communications endpoints must never be overwritten"
        );
    }

    #[test]
    fn defaults_backup_is_preserved_and_never_saved_as_all_vbcable() {
        let physical = AudioDefaultsSnapshot {
            captured_at_unix: 1,
            render_console: rec("{spk}", "Speakers"),
            render_communications: rec("{spk}", "Speakers"),
            capture_console: rec("{mic}", "Desk Mic"),
            capture_communications: rec("{mic}", "Desk Mic"),
        };
        let vbcable = AudioDefaultsSnapshot {
            captured_at_unix: 2,
            render_console: rec("{vbc-r}", "CABLE Input"),
            render_communications: rec("{vbc-r}", "CABLE Input"),
            capture_console: rec("{vbc-c}", "CABLE Output"),
            capture_communications: rec("{vbc-c}", "CABLE Output"),
        };
        let render = |r: &AudioEndpointRecord| is_vbcable_render_name(&r.friendly_name);
        let capture = |r: &AudioEndpointRecord| is_vbcable_capture_name(&r.friendly_name);
        assert!(!should_write_defaults_backup(
            Some(&physical),
            &vbcable,
            &render,
            &capture
        ));
        assert!(!should_write_defaults_backup(
            None, &vbcable, &render, &capture
        ));
        assert!(should_write_defaults_backup(
            None, &physical, &render, &capture
        ));
        assert!(should_write_defaults_backup(
            Some(&vbcable),
            &physical,
            &render,
            &capture
        ));
    }

    #[test]
    fn pinned_sha256_and_path_containment_helpers_work() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(verify_pinned_sha256(
            b"abc",
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        ));
        assert!(!verify_pinned_sha256(
            b"abd",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        ));

        let root = temp_dir("path-root");
        let inside = root.join("nested").join("file.bin");
        fs::create_dir_all(inside.parent().unwrap()).unwrap();
        fs::write(&inside, b"ok").unwrap();
        let outside = temp_dir("path-outside").join("escape.bin");
        fs::write(&outside, b"no").unwrap();
        assert!(path_is_within_root(&root, &inside));
        assert!(!path_is_within_root(&root, &outside));
        let _ = fs::remove_dir_all(&root);
        if let Some(parent) = outside.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }

    #[test]
    fn render_only_restore_leaves_vbcable_capture_default_untouched() {
        let saved = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_000,
            render_console: rec("{spk}", "Speakers (Realtek)"),
            render_communications: rec("{spk}", "Speakers (Realtek)"),
            capture_console: rec("{mic}", "Desk Mic"),
            capture_communications: rec("{mic}", "Desk Mic"),
        };
        let current = AudioDefaultsSnapshot {
            captured_at_unix: 1_700_000_010,
            render_console: rec("{vbc-r}", "CABLE Input (VB-Audio Virtual Cable)"),
            render_communications: rec("{vbc-r}", "CABLE Input (VB-Audio Virtual Cable)"),
            capture_console: rec("{vbc-c}", "CABLE Output (VB-Audio Virtual Cable)"),
            capture_communications: rec("{vbc-c}", "CABLE Output (VB-Audio Virtual Cable)"),
        };

        let (actions, warnings) = plan_default_restores(
            &saved,
            &current,
            RestoreFlow::RenderOnly,
            &|r| is_vbcable_render_name(&r.friendly_name),
            &|r| is_vbcable_capture_name(&r.friendly_name),
            &|_| true,
        );
        assert!(warnings.is_empty());
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].flow, EndpointFlow::Render);
        assert_eq!(actions[0].target.id, "{spk}");
        assert!(
            actions
                .iter()
                .all(|action| action.flow != EndpointFlow::Capture),
            "RenderOnly restore must not reset the VB-CABLE capture default microphone"
        );

        let (capture_actions, _) = plan_default_restores(
            &saved,
            &current,
            RestoreFlow::CaptureOnly,
            &|r| is_vbcable_render_name(&r.friendly_name),
            &|r| is_vbcable_capture_name(&r.friendly_name),
            &|_| true,
        );
        assert!(
            capture_actions
                .iter()
                .all(|action| action.flow == EndpointFlow::Capture),
            "CaptureOnly restore must not reset render playback"
        );
    }

    #[test]
    fn parse_vbcable_zip_url_extracts_official_pack_and_rejects_untrusted_links() {
        let html_untrusted = r#"<a href="https://evil.example/VBCABLE_Driver_Pack99.zip">bad</a><a href="http://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip">http</a>"#;
        assert_eq!(parse_vbcable_zip_url(html_untrusted), None);

        let html_traversal = r#"<a href="https://download.vb-audio.com/Download_CABLE/../VBCABLE_Driver_Pack46.zip">x</a>"#;
        assert_eq!(parse_vbcable_zip_url(html_traversal), None);

        let html_valid = r#"<a href="https://example.com/other.zip">other</a><a href="https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack47.zip">Download</a>"#;
        assert_eq!(
            parse_vbcable_zip_url(html_valid).as_deref(),
            Some("https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack47.zip")
        );

        let html_relative = r#"<a href='Download_CABLE/VBCABLE_Driver_Pack45.zip'>dl</a>"#;
        assert_eq!(
            parse_vbcable_zip_url(html_relative).as_deref(),
            Some("https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip")
        );
    }

    #[test]
    fn parse_https_url_validates_scheme_host_and_port() {
        assert_eq!(
            parse_https_url("https://download.vb-audio.com/Download_CABLE/pack.zip"),
            Some((
                "download.vb-audio.com".into(),
                443,
                "/Download_CABLE/pack.zip".into()
            ))
        );
        assert_eq!(
            parse_https_url("https://vb-audio.com:8443/Cable/"),
            Some(("vb-audio.com".into(), 8443, "/Cable/".into()))
        );
        assert_eq!(parse_https_url("http://vb-audio.com/Cable/"), None);
        assert_eq!(parse_https_url("https://user:pass@vb-audio.com/"), None);
        assert_eq!(parse_https_url("https://vb-audio.com:0/"), None);
        assert_eq!(parse_https_url("https://vb-audio.com/bad path"), None);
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
