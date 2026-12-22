# Phase 8 — Google Play Compliance Audit, `.aab` Hardening & Submission Kit

- **Date:** 2026-12-23
- **Branch:** `feat/play-store-compliance` (off `dev`)
- **Project:** `/home/marvin/codes/omamic/android` (`applicationId = audio.omamic`, `play` flavor)
- **Compliance playbook:** `~/repositories/app-store-compliance` at `01948b1e1c3401fd4b7e9d4e6dce9b90e19a7b9b`, rule pack `v2.5.7`
- **Scope guardrails:** No desktop Rust or `omamic/3` wire protocol files were changed. No Google Play Services, Firebase, Crashlytics, ads, billing, or analytics SDK was added. No keystore, password, or release binary was committed.

---

## 1. Compliance Guard Run

### Before fixes

Command:

```bash
bash ~/repositories/app-store-compliance/agent-os/hooks/app-store-compliance-guard.sh "/home/marvin/codes/omamic/android"
```

Result: exit `0`, `CLEAR`, `critical=0 high=4 medium=1`.

| Severity | Pattern ID | Location | Disposition |
|---|---|---|---|
| HIGH | `GOOGLE-DATASAFETY-MISMATCH` | `android/gradle/verification-metadata.xml:1731` | **False positive / documented.** Guard matches `com.facebook` (the ktfmt formatter group) and stale metadata strings in the Gradle checksum inventory. `playReleaseRuntimeClasspath` contains no analytics, ads, Firebase, Play Services, attribution, or telemetry SDK (see §4). |
| HIGH | `GOOGLE-MISSING-PRIVACY-POLICY` | Android sources | **Fixed.** Added in-app Privacy Policy row in Control Center pointing to `https://omamic.m4marvin.com/privacy` (live HTTP 200), with `privacyPolicyUrl` and localized strings. |
| HIGH | `BOTH-UNSAFE-DEEPLINK` | `android/app/src/main/AndroidManifest.xml:28` | **Fixed.** Added assetlinks reference in the manifest comment and created `site/.well-known/assetlinks.json` with the FOSS release certificate SHA-256 plus a clearly marked slot for Google Play App Signing's SHA-256. |
| HIGH | `ANDROID-RUNTIME-PERMISSIONS` | `android/app/src/main/java/audio/omamic/PermissionGate.kt:27` | **Fixed.** Added a real local-network rationale dialog (`showPermissionRationale`) before the API 37 runtime request and graceful denial state (`message_local_network_needed`). |
| MEDIUM | `GOOGLE-12-TESTER-RULE` | Manual account check | **Documented manual.** New personal developer accounts need 12 testers for 14 consecutive days of closed testing. Recorded in the submission kit as `pending_human`. |

### After fixes

Result: exit `0`, **`CLEAR`. 0 critical risks in the code scan.** `critical=0 high=1 medium=1`.

Remaining output:
- `HIGH GOOGLE-DATASAFETY-MISMATCH` at `android/gradle/verification-metadata.xml:1731` — proven false positive above; runtime dependency audit is clear.
- `MEDIUM GOOGLE-12-TESTER-RULE` — manual Play Console/account requirement.

---

## 2. Technical Play Store Blockers

### 2.1 Notification rate-limit fix (224 Hz → state-change only)

- **Root cause:** `SessionController.reconcileService()` called `SessionService.notify()` for every snapshot while active. Meter/RTT snapshot updates changed snapshot versions without changing alert-relevant state, so `NotificationManager.notify()` ran repeatedly and Android logged:
  `NotificationManager: Shedding notify (update) ... input 224.26688`.
- **Fix:** `SessionService.kt:40-51` adds a `NotificationKey` over `(state, microphoneRunning, micWanted, muted, listeningRunning, desktop)`. `SessionService.notify()` at `SessionService.kt:319-361` returns before building/posting when the key matches `lastNotificationKey`. Real state transitions still post immediately; `lastNotificationKey` resets on promotion/teardown/destroy.
- **Tests:**
  - `SessionServiceTest.rapidTelemetrySnapshotsDoNotRepostNotification` emits 64 rapid telemetry snapshots (changing `microphoneLevel`, `rttMs`, version) and asserts exactly 1 notification post for unchanged state, then 1 more for a real muted-state transition.
  - Test command: `ANDROID_HOME=$HOME/Android/Sdk ./gradlew :app:testPlayDebugUnitTest` → exit `0`.
- **Runtime logcat status:** Physical `A059P` was unreachable over ADB during this run, so the 60-second live `adb logcat` proof was **not** captured. Do not claim the hardware logcat check passed; run it after installing the signed build (commands in §5).

### 2.2 `targetSdk` / `ACCESS_LOCAL_NETWORK`

- `android/app/build.gradle.kts`: `compileSdk = 37`, `targetSdk = 37` (≥ 36 Play floor).
- `android/app/src/main/AndroidManifest.xml:4` declares `android.permission.ACCESS_LOCAL_NETWORK`.
- Runtime request: `SessionController.startDiscovery()` (`SessionController.kt:696-729`) requests `ACCESS_LOCAL_NETWORK` on API 37+ and now calls the UI rationale first (`localNetworkRationale` at `SessionController.kt:139`, wired in `MainActivity.kt:97-105`).
- Rationale dialog strings: `local_network_rationale_title` / `local_network_rationale_body` plus `action_not_now` / `action_allow` (English + Spanish).
- Denial UX: sets `discovering = false` and `message_local_network_needed` with `NoteKind.LOCAL_NETWORK_NEEDED`; discovery stays stopped until retry.
- Exact Play Console Local Network Permission declaration text is in `docs/play-store/DATA_SAFETY_AND_DECLARATIONS.md` §3.

### 2.3 Foreground service types per active channel

- `SessionService.serviceTypes()` returns only the active types:
  - Mic only → `FOREGROUND_SERVICE_TYPE_MICROPHONE`
  - PC Audio only → `FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK`
  - Duplex → `FOREGROUND_SERVICE_TYPE_MICROPHONE | FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK`
- Manifest declares only `microphone|mediaPlayback` on the non-exported `SessionService` (`apkanalyzer` shows `0x82`).
- `SessionController.authorize()` only requests `RECORD_AUDIO` when `mic=true`; PC-only start does not need `RECORD_AUDIO`.
- New tests:
  - `SessionServiceTest.micOnlyUsesMicrophoneForegroundType`
  - `SessionServiceTest.pcAudioWithoutRecordAudioStartsMediaPlaybackOnly` (denies `RECORD_AUDIO`, starts PC Audio, asserts `MEDIA_PLAYBACK` only, foreground active, locks held, engine started with `mic=false, playback=true`)
  - Existing duplex test still passes.

### 2.4 16 KB page-size alignment

Builds:
- `ANDROID_HOME=$HOME/Android/Sdk ./gradlew :app:assemblePlayRelease` → exit `0`
- `ANDROID_HOME=$HOME/Android/Sdk ./gradlew :app:bundlePlayRelease` → exit `0`
- `ANDROID_HOME=$HOME/Android/Sdk ./gradlew :app:lintPlayRelease` → exit `0` (warnings only; no errors)

Artifacts inspected:
- APK: `android/app/build/outputs/apk/play/release/app-play-release-unsigned.apk`
- AAB: `android/app/build/outputs/bundle/playRelease/app-play-release.aab`
- Mapping: `android/app/build/outputs/mapping/playRelease/mapping.txt` (31,920,791 bytes)
- Native symbols: `android/app/build/outputs/native-debug-symbols/playRelease/native-debug-symbols.zip` (11,841,634 bytes; 14 `.sym` entries including arm64-v8a and x86_64 `libomamic_phone.so.sym`)
- `packaging/check-version.sh` → exit `0` (`versionCode=7`, `versionName=0.7.0`)

`llvm-readelf -Wl` proof (all `LOAD` segments in both APK and AAB have `Align >= 0x4000`):
- All 12 packaged `.so` files (6 per ABI, arm64-v8a and x86_64, identical in APK and AAB) had every `LOAD` segment at `0x4000`:
  - `libandroidx.graphics.path.so`, `libc++_shared.so`, `libdatastore_shared_counter.so`, `libjnidispatch.so`, `liboboe.so`, `libomamic_phone.so`
  - `libomamic_phone.so`: arm64-v8a LOAD offsets `0x0`, `0x864d70`, `0x8982a0` — all `0x4000`; x86_64 LOAD offsets `0x0`, `0x8f5970`, `0x9297c0` — all `0x4000`.
- Every `.so` has a `GNU_RELRO` program header; Android 16 KB validation is governed by `PT_LOAD p_align = 0x4000` (llvm-readelf prints `GNU_RELRO` p_align as `0x1`/`0x40`, normal for RELRO; the 16 KB load alignment check passes and no linker fix was needed because `crates/phone/src/android/CMakeLists.txt` already passes `-Wl,-z,max-page-size=16384,-z,common-page-size=16384`).
- `zipalign -c -P 16 -v 4 app-play-release-unsigned.apk` → `Verification successful`, exit `0`.
- `bundletool dump config --bundle=app-play-release.aab` (bundletool 1.18.3 from Gradle cache) →
  `"uncompressNativeLibraries": { "enabled": true, "alignment": "PAGE_ALIGNMENT_16K" }`.

### 2.5 Dependencies, manifest, links

- `playReleaseRuntimeClasspath` (gradle dependencies): only Compose BOM/UI/foundation/animation-core/material3, activity-compose, annotation, datastore-preferences, kotlinx-coroutines-android, Oboe, JNA. **Zero** analytics, ads, billing, Firebase, Play Services, Crashlytics, AppsFlyer, Adjust, or Facebook runtime SDKs.
- `apkanalyzer manifest print app-play-release-unsigned.apk`:
  - `package="audio.omamic"`, `versionCode="7"`, `versionName="0.7.0"`, `minSdkVersion="24"`, `targetSdkVersion="37"`, `compileSdkVersion="37"`
  - `android:debuggable` absent (release default `false`)
  - `android:allowBackup="false"`, `android:fullBackupContent="false"`, `android:dataExtractionRules="@ref/0x7f0d0001"`, `android:usesCleartextTraffic="false"`
  - permissions: `INTERNET`, `ACCESS_LOCAL_NETWORK`, `ACCESS_NETWORK_STATE`, `CHANGE_WIFI_MULTICAST_STATE`, `RECORD_AUDIO`, `POST_NOTIFICATIONS`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MICROPHONE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, `WAKE_LOCK`
  - no `REQUEST_INSTALL_PACKAGES`, no contacts/location/SMS/call-log/camera/storage permissions
  - one activity (`MainActivity`), zero harness/preview activities in release manifest; `DesignSystemHarnessActivity` exists only in `src/debug/AndroidManifest.xml`
  - one service (`SessionService`, `exported=false`, `foregroundServiceType=0x82`)
  - app-links intent filter for `https://omamic.m4marvin.com/pair`
- In-app strings/sheets: no F-Droid/external APK/GitHub download CTA in `android/`; only third-party URLs are theme/icon source credits in design code (not user-facing CTAs). Privacy Policy link is in Control Center.
- `https://omamic.m4marvin.com/.well-known/assetlinks.json` currently returns HTTP 404; deploy the new `site/.well-known/assetlinks.json`. The FOSS release signer SHA-256 was read from the existing signed FOSS APK `dist/omamic-0.6.0.apk` via `apksigner verify --print-certs`: `61:47:DF:A7:2D:3F:95:7B:DD:66:A8:78:AE:9A:46:B8:75:82:A0:C9:00:BF:89:CF:A5:C5:41:22:25:46:12:1C`. Before Play upload, replace `REPLACE_WITH_GOOGLE_PLAY_APP_SIGNING_SHA256` with the Play App Signing certificate SHA-256 from Play Console.
- `https://omamic.m4marvin.com/privacy` returns HTTP 200.

---

## 3. Audit of Other Applicable Google Play Patterns

| Pattern | Result | Evidence |
|---|---|---|
| `GOOGLE-TARGET-API` | PASS | `compileSdk=37`, `targetSdk=37` |
| `ANDROID-R8-OPTIMIZATION-MISSING` | PASS | `isMinifyEnabled = true`, `isShrinkResources = true`; `mapping.txt` generated |
| `ANDROID-DEBUGGABLE-RELEASE` | PASS | release manifest has no `debuggable` |
| `ANDROID-INSECURE-BACKUP` | PASS | `allowBackup=false`, extraction rules exclude root |
| `ANDROID-DYNAMIC-CODE-LOADING` | PASS | no DexClassLoader / dynamic code loading |
| `ANDROID-ADVERTISING-ID` | PASS | no AD_ID or GMS ads SDK |
| `ANDROID-LOCAL-NETWORK-PERMISSION` | PASS | declared and runtime-requested with rationale on API 37 |
| `ANDROID-FGS-SPECIAL-USE-UNDECLARED` | PASS | only `microphone` and `mediaPlayback` types; no `specialUse` |
| `ANDROID-64BIT-ABI-MISSING` | PASS | arm64-v8a and x86_64 built; no 32-bit-only ABI |
| `BOTH-SECURE-STORAGE` | PASS | pairing registry encrypted with AES-GCM/Android Keystore; no plain SharedPreferences secrets |
| `BOTH-UNREACHABLE-METADATA-URL` | ACTION | privacy URL is 200; deploy assetlinks.json before Play review |
| `GOOGLE-PLAY-BILLING` / `GOOGLE-PAYMENTS-DONATION-LINK` / `GOOGLE-PLAY-BILLING-V8-REQUIRED` | N/A | no purchases, subscriptions, or donation links |
| `GOOGLE-FAMILIES-AD-SDK`, `GOOGLE-ANON-CHAT-MINOR-BLOCK`, `GOOGLE-GENAI-NCII-CONTROLS`, `BOTH-AI-GENERATED-CONTENT` | N/A | no ads, chat, AI generation, or child-targeted features |
| `GOOGLE-PERM-ACCESSIBILITY-MISUSE`, `GOOGLE-PERM-ALL-FILES`, `GOOGLE-PERM-BACKGROUND-LOCATION`, `GOOGLE-PERM-SMS-CALLLOG`, `GOOGLE-CONTACTS-PICKER-REQUIRED`, `GOOGLE-LOCATION-BUTTON-SCOPE`, `GOOGLE-PHOTO-VIDEO-PERMISSIONS-DECLARATION` | N/A | none of those permissions/APIs declared |
| `ANDROID-HEALTH-PERMISSIONS` / `GOOGLE-ORG-REGISTRATION-REQUIRED` | N/A | not a health, finance, VPN, or regulated category |
| `GOOGLE-UNRATED-APP-BANNED` | MANUAL | IARC questionnaire answers drafted in submission kit; console pending_human |
| `GOOGLE-12-TESTER-RULE` | MANUAL | pending_human in submission kit |
| `GOOGLE-PLAY-APP-REGISTRATION-MISSING` | MANUAL | register `audio.omamic` in Play Console / developer verification |

---

## 4. Phase 3 Gate Status (Honest Split)

Automated gates executed and passed:
- `ANDROID_HOME=$HOME/Android/Sdk ./gradlew :app:testPlayDebugUnitTest :app:assemblePlayRelease :app:bundlePlayRelease :app:lintPlayRelease --console=plain` → exit `0`
- `./packaging/check-version.sh` → exit `0`
- `zipalign -c -P 16 -v 4 app-play-release-unsigned.apk` → exit `0`
- `llvm-readelf -Wl` all 12 packaged `.so`: every `LOAD` `Align=0x4000`
- `bundletool dump config`: `PAGE_ALIGNMENT_16K`
- `bash ~/repositories/app-store-compliance/agent-os/hooks/app-store-compliance-guard.sh "/home/marvin/codes/omamic/android"` → exit `0`, `CLEAR`, `0` critical

Not executed (blocked, not claimed):
- **Physical `A059P` signed `playRelease` smoke:** `adb devices` returned no devices; `adb mdns services` returned no A059P; `adb connect adb-00170153J004012-Kc5YYG._adb-tls-connect._tcp` failed to resolve; prior IP `192.168.0.205:39211` returned `No route to host`. No emulator was used.
- **Signing:** no `OMAMIC_KEYSTORE_*` / `ANDROID_KEYSTORE_*` environment variables or signing properties were configured in the agent environment. `omamic-release.keystore` exists locally as an ignored, untracked file; its password is not available to the agent. No signed APK/AAB was produced and no secrets were printed or committed.

### Commands for the user (exact 3 signing/install commands)

Set the password variables privately, then run:

```bash
# 1. Sign the Play upload AAB with the release/upload key (alias: omamic)
jarsigner -keystore "$OMAMIC_RELEASE_KEYSTORE" -storepass "$OMAMIC_KEYSTORE_PASSWORD" -keypass "$OMAMIC_KEY_PASSWORD" -sigalg SHA256withRSA -digestalg SHA-256 -signedjar android/app/build/outputs/bundle/playRelease/app-play-release-signed.aab android/app/build/outputs/bundle/playRelease/app-play-release.aab omamic

# 2. Sign the playRelease APK for local physical-device smoke testing
"$ANDROID_HOME/build-tools/36.0.0/apksigner" sign --ks "$OMAMIC_RELEASE_KEYSTORE" --ks-key-alias omamic --ks-pass "env:OMAMIC_KEYSTORE_PASSWORD" --key-pass "env:OMAMIC_KEY_PASSWORD" --out android/app/build/outputs/apk/play/release/app-play-release-signed.apk android/app/build/outputs/apk/play/release/app-play-release-unsigned.apk

# 3. Install on physical A059P over wireless ADB
adb -s A059P install -r android/app/build/outputs/apk/play/release/app-play-release-signed.apk
```

After install, capture the hardware checks:

```bash
adb -s A059P logcat -c
# Run a 60-second live duplex session on the phone, then:
timeout 65 adb -s A059P logcat -d -v time | grep -E 'NotificationManager: Shedding notify|OmamicSvc' || true
adb -s A059P shell dumpsys activity services audio.omamic | grep -E 'foregroundServiceType|isForeground|SessionService'
```

Expected logcat proof: zero `NotificationManager: Shedding notify` lines across the 60-second live session.

---

## 5. Phase 4 Submission Kit

Created under `docs/play-store/`:
- `PLAY_LISTING.md` — title (25 chars), short description (74 chars), full description (1,533 chars), restrained hardware voice, free Linux/Windows desktop companion disclosed, no F-Droid/APK/sideload CTA.
- `DATA_SAFETY_AND_DECLARATIONS.md` — Data Safety answers, FGS declarations for `microphone` and `mediaPlayback`, 45-second screen-recording script, exact Local Network Permission declaration, IARC/content rating, target audience, ads, app access, asset inventory.
- `REVIEW_NOTES.md` — adapted review notes template with review/test instructions, no-login access, companion desktop app instructions, placeholder unlisted YouTube URL.
- `.app-review-readiness.json` — automated checks truthful; manual Play Console checks `pending_human`/`n/a` with reasons.
- `site/.well-known/assetlinks.json` — ready-to-deploy App Links template with FOSS SHA-256 and Play App Signing placeholder.

Asset inventory result: 512×512 icon present; 1024×500 feature graphic present; phone screenshots exist but Phase 5A captures are 1080×2392 and fastlane captures are 540×1200 — need Play 9:16 crop/capture before upload. This is flagged in the declaration doc and readiness file.
