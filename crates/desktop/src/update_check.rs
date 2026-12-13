// Only the Windows tray asks for updates; the parser stays cross-platform
// so its tests run everywhere.
#![cfg_attr(not(windows), allow(dead_code))]

use serde::Deserialize;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const RELEASES_API_HOST: &str = "api.github.com";
const RELEASES_API_PATH: &str = "/repos/M4Marvin/omamic/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/M4Marvin/omamic/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
}

/// Parses a `vX.Y.Z` or `X.Y.Z` stable version string. Pre-release tags (containing `-`)
/// return `None` so pre-releases are never offered as stable updates.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    if trimmed.contains('-') {
        return None;
    }
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Returns `true` when `candidate` is strictly newer than `current` (both stable `X.Y.Z`).
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(next), Some(curr)) => next > curr,
        _ => false,
    }
}

pub fn parse_release_json(body: &[u8], current_version: &str) -> Option<UpdateInfo> {
    let release: GitHubRelease = serde_json::from_slice(body).ok()?;
    if release.draft || release.prerelease {
        return None;
    }
    if !is_newer(&release.tag_name, current_version) {
        return None;
    }
    let version = release
        .tag_name
        .trim()
        .strip_prefix('v')
        .unwrap_or(release.tag_name.trim())
        .to_owned();
    let url = if release.html_url.starts_with("https://") {
        release.html_url
    } else {
        RELEASES_PAGE_URL.to_owned()
    };
    Some(UpdateInfo { version, url })
}

fn should_check_now(stamp_path: &Path, now_secs: u64) -> bool {
    let Ok(raw) = std::fs::read_to_string(stamp_path) else {
        return true;
    };
    let Ok(last_secs) = raw.trim().parse::<u64>() else {
        return true;
    };
    now_secs.saturating_sub(last_secs) >= CHECK_INTERVAL.as_secs()
}

fn record_check(stamp_path: &Path, now_secs: u64) {
    let _ = std::fs::write(stamp_path, now_secs.to_string());
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(windows)]
pub fn check_once_if_due(enabled: bool) -> Option<UpdateInfo> {
    if cfg!(debug_assertions) || !enabled {
        return None;
    }
    let dir = crate::identity::directory().ok()?;
    let stamp = dir.join("last_update_check");
    let now = unix_now();
    if !should_check_now(&stamp, now) {
        return None;
    }
    // Stamp only a completed check: an offline start must not suppress the
    // next look for a whole day.
    let body = fetch_latest_release_winhttp()?;
    record_check(&stamp, now);
    parse_release_json(&body, env!("CARGO_PKG_VERSION"))
}

#[cfg(windows)]
fn fetch_latest_release_winhttp() -> Option<Vec<u8>> {
    use std::ffi::c_void;
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };

    struct HandleGuard(*mut c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an open WinHTTP handle owned by this guard.
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }

    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let agent = wide(&format!("omamic/{}", env!("CARGO_PKG_VERSION")));
    let host = wide(RELEASES_API_HOST);
    let path = wide(RELEASES_API_PATH);
    let method = wide("GET");

    // SAFETY: WinHTTP handles are opened and wrapped in `HandleGuard` for cleanup.
    let session = HandleGuard(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        return None;
    }
    // A release check must never hang the tray thread that called it.
    // SAFETY: `session.0` is a live handle; five seconds for every phase.
    if unsafe { WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 5000) } == 0 {
        return None;
    }

    // SAFETY: `session.0` is valid and `host` is NUL-terminated.
    let connect = HandleGuard(unsafe { WinHttpConnect(session.0, host.as_ptr(), 443, 0) });
    if connect.0.is_null() {
        return None;
    }

    // SAFETY: `connect.0` is valid and strings are NUL-terminated.
    let request = HandleGuard(unsafe {
        WinHttpOpenRequest(
            connect.0,
            method.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if request.0.is_null() {
        return None;
    }

    // SAFETY: sends the GET request with no extra headers or body.
    if unsafe { WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) } == 0
    {
        return None;
    }

    // SAFETY: waits for the response headers.
    if unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) } == 0 {
        return None;
    }
    // Only a real 200 may stamp the rate limiter: a rate-limited or
    // server-error response says nothing about a newer release.
    let mut status: u32 = 0;
    let mut status_size = std::mem::size_of::<u32>() as u32;
    // SAFETY: a plain u32 out value with the size passed in.
    let got_status = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            std::ptr::from_mut(&mut status).cast(),
            &mut status_size,
            std::ptr::null_mut(),
        )
    };
    if got_status == 0 || status != 200 {
        return None;
    }

    let mut out = Vec::new();
    loop {
        let mut available = 0u32;
        // SAFETY: queries bytes available to read from the response stream.
        if unsafe { WinHttpQueryDataAvailable(request.0, &mut available) } == 0 {
            return None;
        }
        if available == 0 {
            break;
        }
        if out.len() + available as usize > 256 * 1024 {
            return None;
        }
        let mut chunk = vec![0u8; available as usize];
        let mut read = 0u32;
        // SAFETY: `chunk` has `available` bytes of capacity.
        if unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                available,
                &mut read,
            )
        } == 0
        {
            return None;
        }
        out.extend_from_slice(&chunk[..read as usize]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_tags_and_rejects_prereleases() {
        assert_eq!(parse_semver("v0.5.1"), Some((0, 5, 1)));
        assert_eq!(parse_semver("1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("v0.6.0-rc1"), None);
        assert_eq!(parse_semver("not-a-version"), None);

        assert!(is_newer("v0.5.1", "0.5.0"));
        assert!(is_newer("v0.6.0", "0.5.9"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("v0.5.0", "0.5.0"));
        assert!(!is_newer("v0.4.9", "0.5.0"));
        assert!(!is_newer("v0.6.0-beta.1", "0.5.0"));
    }

    #[test]
    fn parses_github_release_payload() {
        let json = br#"{
            "tag_name": "v0.6.0",
            "html_url": "https://github.com/M4Marvin/omamic/releases/tag/v0.6.0",
            "prerelease": false,
            "draft": false
        }"#;
        let info = parse_release_json(json, "0.5.0").unwrap();
        assert_eq!(info.version, "0.6.0");
        assert_eq!(
            info.url,
            "https://github.com/M4Marvin/omamic/releases/tag/v0.6.0"
        );

        assert!(parse_release_json(json, "0.6.0").is_none());

        let prerelease = br#"{
            "tag_name": "v0.6.0",
            "html_url": "https://github.com/M4Marvin/omamic/releases/tag/v0.6.0",
            "prerelease": true,
            "draft": false
        }"#;
        assert!(parse_release_json(prerelease, "0.5.0").is_none());
    }

    #[test]
    fn rate_limits_checks_to_24_hours() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let path = std::env::temp_dir().join(format!(
            "omamic-update-stamp-{:016x}",
            u64::from_ne_bytes(nonce)
        ));
        assert!(should_check_now(&path, 1_000_000));
        record_check(&path, 1_000_000);
        assert!(!should_check_now(&path, 1_000_000 + 3600));
        assert!(should_check_now(&path, 1_000_000 + 86_400));
        let _ = std::fs::remove_file(path);
    }
}
