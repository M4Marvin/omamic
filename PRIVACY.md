# Privacy

This document describes data handled by the current omamic implementation. It is derived from the desktop and Android source code. The primary privacy property is direct, encrypted phone-to-desktop communication over the local network; there is no omamic account, cloud audio relay or telemetry.

## What stays local

- Microphone audio and desktop playback audio travel only between the paired phone and desktop as QUIC/TLS 1.3 traffic on the LAN or USB tethering. Audio is held in memory buffers and is not recorded to disk by the application.
- Voice processing (noise suppression, filters, leveling, limiter and EQ) runs on the desktop. Suppression models are read from local files on the desktop; the DeepFilterNet model is downloaded only during build/packaging, not at runtime.
- Pairing decisions, trusted phone certificates and settings stay in the local state directories described below. The desktop pairing approval prompt is a local notification/terminal prompt or Windows toast.
- The FOSS Android flavor has no advertising dependency and makes no HTTP requests of its own. The Play flavor includes Google Mobile Ads and the Google User Messaging Platform SDK; that SDK can contact Google services for consent and ad delivery according to its own policies. The choice of flavor does not change the local audio path.

## Network surface

### Desktop listeners and LAN discovery

- The desktop opens a QUIC/UDP listener on port **47165** (default identity bind `[::]:47165`, with IPv4 fallback when IPv6 is unavailable). This listener is the only audio transport endpoint; it accepts connections only after certificate and pairing/trust checks.
- The desktop advertises `_omamic._udp.local.` over mDNS on UDP **5353** so phones can discover it. This is LAN multicast. Setting `OMAMIC_DISABLE_DISCOVERY` stops the service-record publication. `omamic doctor` checks whether mDNS/5353 is available.
- Linux creates a Unix-domain control socket under `$XDG_RUNTIME_DIR/omamic/omamic.sock` (or the state directory fallback) for local CLI requests; it accepts only same-UID peers. Windows uses a named pipe `\\.\pipe\omamic-<user-SID>` and verifies the pipe owner. Neither is a network socket.
- The service does not connect to a remote control service, relay or account server.

### Android network use

- The phone connects outward to the desktop's UDP 47165 QUIC endpoint on Wi-Fi, Ethernet or USB tethering, using its own ephemeral UDP socket.
- Nearby discovery uses Android NSD for `_omamic._udp.local.` and, when discovering a computer over USB tethering, sends mDNS queries to multicast group `224.0.0.251` port 5353 on the USB interface (`UsbMdns.kt`).
- The app has no update-check request, telemetry endpoint or analytics SDK in the FOSS flavor.
- The **Play** flavor adds Google Mobile Ads and the Google User Messaging Platform SDK (`android/app/src/play/AndroidManifest.xml`, `android/app/src/play/java/audio/omamic/Ads.kt`). Those libraries can make network requests to Google to obtain consent information, initialize the ads SDK and load banners; they are absent from the FOSS flavor.

### Desktop outbound requests

| Platform | Destination | Trigger | Details |
| --- | --- | --- | --- |
| Windows only | `https://api.github.com/repos/M4Marvin/omamic/releases/latest` | Release builds (`debug_assertions` off) with the persisted `check_updates` setting enabled (default `true`) | HTTPS GET through WinHTTP (using the system proxy configuration when present), 5-second connect/send/receive timeouts, response capped at 256 KiB. The result only compares the latest stable release tag with the running version; it does not download or install anything. Checks are limited to once per 24 hours using `%LOCALAPPDATA%\omamic\last_update_check`. The release page URL is `https://github.com/M4Marvin/omamic/releases/latest`. There is no runtime update check on Linux or Android. |

The Windows check is the only potentially off-device request in the Rust desktop code. Pairing and media traffic remain on the local network. Build-time scripts (`packaging/fetch-model.sh`, release publishing) are not part of the running application.

## Android permissions

The main manifest declares exactly these ten permissions (`android/app/src/main/AndroidManifest.xml`):

| Permission | Reason in code |
| --- | --- |
| `android.permission.INTERNET` | Create QUIC/UDP sockets for phone-to-desktop audio/control traffic; in the Play flavor, the Google Mobile Ads/UMP SDK also requires network access. |
| `android.permission.ACCESS_LOCAL_NETWORK` | Required by modern Android for reaching devices on the local network (the QUIC peer and local discovery). |
| `android.permission.ACCESS_NETWORK_STATE` | Observe available Wi-Fi/Ethernet/USB networks through `ConnectivityManager` so the app can react to local network availability (`Connectivity.kt`). |
| `android.permission.CHANGE_WIFI_MULTICAST_STATE` | Acquire a Wi-Fi multicast lock for mDNS/NSD discovery (`NearbyDiscovery.kt`). |
| `android.permission.RECORD_AUDIO` | Capture microphone audio for the microphone stream; runs as a foreground microphone service when active. |
| `android.permission.POST_NOTIFICATIONS` | Show the ongoing foreground-session notification on Android versions that require notification permission (`SessionService.kt`, `SessionController.kt`). |
| `android.permission.FOREGROUND_SERVICE` | Keep the audio session service alive while the app is backgrounded (`SessionService.kt`). |
| `android.permission.FOREGROUND_SERVICE_MICROPHONE` | Declares the foreground service's microphone type. |
| `android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK` | Declares the foreground service's media playback type for the listen direction. |
| `android.permission.WAKE_LOCK` | Holds a partial wake lock while a duplex/listen session is active so the CPU and audio path do not sleep (`SessionService.kt`). |

The Play flavor's manifest only adds Google Mobile Ads metadata (`com.google.android.gms.ads.APPLICATION_ID` and `DELAY_APP_MEASUREMENT_INIT`); it does not add Android permissions.

## Local storage and deletion

### Linux desktop

State directory: `$XDG_STATE_HOME/omamic`, or `~/.local/state/omamic` when `XDG_STATE_HOME` is unset or not absolute. Files are private to the user (directory 0700, files 0600):

- `identity.json` — desktop certificate, private key and bind address. The private key is protected only by file permissions on Linux.
- `trust.json` — paired phones: certificate, display name and last-seen timestamp (at most 16).
- `settings.json` — saved output route, label, voice/EQ settings, trusted-mode flag and `check_updates`.
- `agent.lock` — single-instance lock.

The runtime control socket lives under `$XDG_RUNTIME_DIR/omamic/omamic.sock` and is ephemeral. Logs go to stderr, or to the systemd journal when run as the user service; the app does not create a Linux log file.

`omamic forget NAME|ID` or `omamic forget --all` removes trust entries from `trust.json` only. It does not delete `identity.json` or `settings.json`. To remove all desktop-local data, stop the service and delete the state directory (and the runtime socket directory if present).

### Windows desktop

State directory: `%LOCALAPPDATA%\omamic`, containing the same `identity.json`, `trust.json`, `settings.json`, `agent.lock`, plus `last_update_check`. `identity.json` is encrypted with user-scoped Windows DPAPI; other files are plain private state. `omamicw.exe` writes `omamic.log` (rotated to `omamic.old.log`, with `omamic.fallback.log` on rotation failure) to this directory. The installer registers an autostart value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, an executable-scoped Windows Firewall rule for UDP 47165 on private/domain profiles, and notification activation registry keys are created under `HKCU\Software\Classes` when toasts are used.

`omamic forget` removes trust entries only. The uninstaller removes the firewall rule and its own autostart/registration entries, but does not delete `%LOCALAPPDATA%\omamic`; delete that directory manually to remove identity, trust, settings and logs.

### Android

- `identity.gcm` in the app's no-backup files directory stores the phone certificate/private key and saved desktops (including the selected desktop). It is AES-GCM encrypted with a non-exportable key in Android Keystore (`omamic.identity`); writes use `AtomicFile` with `fsync`.
- Preferences DataStore `preferences` stores the selected capture source, playback gain and trusted-pairing flag.
- Android backup is disabled (`android:allowBackup="false"`) and `data_extraction_rules.xml` excludes all app data from cloud backup and device transfer.

Clearing the app's storage or uninstalling the app deletes these files and the Keystore key. There is no in-app export or cloud sync of the phone registry. If the encrypted identity file is missing or fails authentication, the app creates a fresh identity and pairing trust must be re-established.

### Logs and diagnostics

`omamic doctor` reads local system state (service status, sound-server information, firewall rules, model checksums, autostart entries, Windows microphone privacy setting) and prints results; it makes no network requests. Debug logs can be enabled with `OMAMIC_LOG=debug`; they are local stderr/journal output (or the Windows log file) and do not include audio samples. The voice audit test can write WAV/report files only when explicitly run with `OMAMIC_AUDIT_DIR`/`OMAMIC_AUDIT_SCENARIO` as a developer test.
