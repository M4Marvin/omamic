# Google Play Data Safety, Declarations & Store Questionnaire

This file records the answers supported by the `playRelease` build and its runtime dependency graph. Items that require a Play Console login are marked **pending_human**; do not treat this document as proof that a console form was submitted.

## 1. Data Safety form (exact answers)

| Play Console question | Answer | Evidence |
|---|---|---|
| Does your app collect or share any of the required user data types? | **No** | `./gradlew :app:dependencies --configuration playReleaseRuntimeClasspath` contains no analytics, ads, crash-reporting, attribution, billing, or telemetry SDKs. Data stays on-device and on the user's local network. |
| Data types collected | **None** | No account, no cloud relay, no server endpoint in the app, no contacts/location/health/file collection. |
| Data types shared with third parties | **None** | No third-party SDK collection. Audio goes directly to the user's paired computer over local QUIC/UDP. |
| Is all user data encrypted in transit? | **Yes** | TLS 1.3 / QUIC with pinned desktop certificate after pairing; no cleartext traffic (`android:usesCleartextTraffic="false"`). |
| Is all user data encrypted at rest? | **Yes** | Pairing registry in `noBackupFilesDir` is AES-GCM encrypted with a non-exportable Android Keystore key (`IdentityStore.kt`). |
| Can users request that their data be deleted? | **Not applicable to server data** | There is no account or server-side data. Users can Forget paired computers in the app, clear app storage, or uninstall the app. |
| Is data collection optional or required? | **Not applicable** | The app does not collect data. |

### Audited `playReleaseRuntimeClasspath`

```text
androidx.compose (BOM 2026.09.00; ui, foundation, animation-core, material3)
androidx.activity:activity-compose:1.12.4
androidx.annotation:annotation:1.9.1
androidx.datastore:datastore-preferences:1.2.1
org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0
com.google.oboe:oboe:1.11.0
net.java.dev.jna:jna:5.19.1
```

No `com.google.android.gms`, Firebase, Crashlytics, ads, billing, AppsFlyer, Adjust, Facebook, or analytics SDK appears in the runtime classpath.

### Guard false-positive note

The compliance guard reports `GOOGLE-DATASAFETY-MISMATCH` at `android/gradle/verification-metadata.xml:1731`. That file is a Gradle checksum inventory of build/test tooling: the matching lines are the ktfmt formatter group (`com.facebook`) and stale metadata entries, not packaged runtime dependencies. The `playReleaseRuntimeClasspath` tree above is the authoritative runtime proof.

## 2. Foreground service declarations

The app declares `android:foregroundServiceType="microphone|mediaPlayback"` only on `SessionService`, and `startForeground()` passes only the active type(s).

### `microphone`

- **Core use case:** Live phone microphone capture for the user-started Microphone channel, streamed directly to the user's paired computer as a virtual microphone. This is the app's core feature.
- **User-visible behaviour:** Starts only after the user taps Start Mic and grants `RECORD_AUDIO`; shows an ongoing notification with Stop and Mute controls; stops when the user stops or disconnects.
- **Declaration text:** `The app captures live microphone audio only when the user starts the Microphone feature. The audio is encrypted and sent directly to the user's paired computer on the local network to act as a virtual microphone. An ongoing notification with Stop and Mute controls is shown while capture runs.`

### `mediaPlayback`

- **Core use case:** Playback of the user's computer audio (PC Audio / Listen) on the phone while the user keeps the app in the background. This is the app's second core feature.
- **User-visible behaviour:** Starts only after the user taps Start PC Audio; shows an ongoing notification with Stop; stops when the user stops or disconnects.
- **Declaration text:** `The app plays audio received from the user's paired computer on the phone's audio output when the user starts PC Audio. Playback continues while the app is in the background so the phone can act as the computer's speaker. An ongoing notification with a Stop control is shown while playback runs.`

### 45-second screen-recording script (required for Play Console)

Record on a physical device (unlisted YouTube link). Show the device screen clearly and keep the recording at or under 45 seconds:

| Time | Shot / action | What the reviewer must see |
|---|---|---|
| 0:00–0:04 | Cold launch `omamic` from launcher | App opens into the persisted theme with no crash; unpaired/connected console is visible. |
| 0:04–0:09 | Open Hosts & Pairing; select paired PC if needed | Pairing list and local-network rationale/status are visible; the paired computer is selectable. |
| 0:09–0:15 | Tap **Start Mic**, then allow microphone permission when Android asks | System permission prompt appears, then Microphone status changes to **LIVE**; ongoing notification with **Mute** and **Stop** appears in the shade. |
| 0:15–0:21 | Pull down notification shade, then return to app | Ongoing notification shows Microphone On, Listening Off, and Stop/Mute actions; audio session continues. |
| 0:21–0:27 | Mute and unmute microphone from the notification action | Notification changes between Muted and On; audio controls update; no crash. |
| 0:27–0:33 | Start **PC Audio** while Microphone is active | Duplex session starts; PC Audio shows **LISTENING**; notification shows both Microphone On and Listen On. |
| 0:33–0:39 | Stop PC Audio, then stop Microphone (or tap Stop in notification) | Service stops cleanly; notification disappears; app returns to idle/off state. |
| 0:39–0:45 | Show `adb shell dumpsys activity services audio.omamic` or Settings > Apps > omamic > Battery/foreground info if available, then end recording | Confirms the foreground service is gone after stop and no residual notification remains. |

Optional extra proof (if time allows, separate short clip): deny `RECORD_AUDIO`, then start PC Audio alone; it succeeds with only `FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK` in `dumpsys activity services audio.omamic`.

## 3. Local Network Permission declaration (API 37 target)

`compileSdk = 37`, `targetSdk = 37`, and `android.permission.ACCESS_LOCAL_NETWORK` is declared in the manifest. On API 37+ the app requests it at runtime before discovery and shows a rationale dialog (`showPermissionRationale` in `MainActivity.kt`); denial shows `message_local_network_needed` and discovery stays stopped with a retry path.

**Exact Play Console declaration text:**

```text
audio.omamic uses android.permission.ACCESS_LOCAL_NETWORK to discover and connect to the user's paired computer on the same local network. The app uses network service discovery (mDNS/NSD) and direct local-quic/UDP sockets to the computer's IPv4 address. Local network access is required for the app's core function: streaming the phone's microphone audio to the computer and playing the computer's audio on the phone. Audio and pairing data are sent only to the user's paired computer on the local network and are never sent to the internet or to any server. If the user denies the permission, the app explains that local network access is needed to find computers and leaves discovery stopped until the user retries from Hosts & Pairing. No other feature depends on this permission.
```

Console status: **pending_human** (file the declaration in Play Console and complete the Play Console local-network pre-review check).

## 4. Content rating (IARC)

Recommended answers (utility app, no objectionable content):

| IARC question | Answer |
|---|---|
| Category | Utility / productivity |
| Violence, blood, gore | No |
| Sexual content or nudity | No |
| Profanity or crude humour | No |
| Alcohol, tobacco, drugs | No |
| Gambling, simulated gambling | No |
| User-generated content / social interaction | No |
| Shares user location | No |
| Purchases / advertising | No |
| Data sharing | No |

Expected rating: **Everyone / All ages** (confirm the generated IARC certificate in Play Console). Console status: **pending_human**.

## 5. Target audience, ads, app access, and other console items

| Item | Answer | Status |
|---|---|---|
| Target audience | **18 and over** (not designed for families; no child-directed features) | pending_human |
| Ads | **No ads** | pending_human |
| App access | **No login or account required**. No test credentials needed. Reviewer can inspect the unpaired UI, Hosts & Pairing, Control Center, Privacy Policy link, and diagnostics without a PC. Live audio requires the free Linux/Windows companion app on a local PC. | pending_human |
| In-app purchases / subscriptions | **None** | pending_human |
| Account deletion URL | **Not applicable** (no accounts or server-side data) | pending_human |
| Closed testing (new personal accounts) | 12 testers for 14 consecutive days for new personal developer accounts, if applicable | pending_human |
| Android developer verification | Register package `audio.omamic` in Play Console | pending_human |
| Privacy policy URL | `https://omamic.m4marvin.com/privacy` (live HTTP 200; linked in-app from Control Center) | pending_human in Play Console |
| App Links verification | Deploy `site/.well-known/assetlinks.json` and replace `REPLACE_WITH_GOOGLE_PLAY_APP_SIGNING_SHA256` with the Play App Signing certificate SHA-256 fingerprint | pending_human |

## 6. Asset inventory check

| Asset | Required | Present | Notes |
|---|---|---|---|
| 512×512 hi-res icon PNG | Yes | **Yes** | `docs/brand/omamic-icon-512.png` and `fastlane/metadata/android/en-US/images/icon.png` are 512×512 RGBA PNG. |
| 1024×500 feature graphic PNG | Yes | **Yes** | `docs/media/play-feature-graphic.png` and `fastlane/metadata/android/en-US/images/featureGraphic.png` are 1024×500. |
| Phone screenshots | Yes (at least 2) | **Present but needs Play crop** | Phase 5A hardware captures in `docs/reports/phase-5a/` are 1080×2392 (about 9:19.9, not 9:16). `fastlane/.../phoneScreenshots/{home,settings}.png` are 540×1200 (9:20). Play expects 16:9 or 9:16 phone screenshots; crop/pad to 1080×1920 (9:16) or capture a 9:16 build before upload. |
| 7-inch / 10-inch tablet screenshots | Only if targeting tablets | No | App is phone-focused; do not declare tablet support without captures. |
