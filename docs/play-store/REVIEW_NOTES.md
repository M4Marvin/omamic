# Google Play Review Notes — omamic

Adapted from `mjmirza/app-store-compliance/templates/REVIEW-NOTES-TEMPLATE.md` for the Play Console **App access** and review instructions fields. Copy the text block into the Play Console review notes / App access instructions.

```text
1. SCREEN RECORDING
Demo video URL: https://youtu.be/REPLACE_WITH_45S_UNLISTED_DEMO
The recording must be captured on a physical Android device (A059P, audio.omamic), uploaded as an unlisted YouTube video, and show:
- Cold app launch and persisted theme
- Unpaired screen and pair/computer selection
- Start Mic with the Android microphone permission prompt and foreground notification
- Mute/unmute and Stop actions
- Start PC Audio (duplex) with the ongoing notification
- Local network rationale dialog and graceful denial/retry
- Stop session and notification removal
- No account registration, login, deletion, purchase, subscription, or UGC flow exists in this app

2. APP PURPOSE
Problem it solves: omamic turns an Android phone into a wireless or USB-connected microphone and speaker for the user's computer.
Value it provides: It is a privacy-first local-network audio utility for people who need a microphone or speaker on a Linux or Windows PC without cloud accounts or telemetry. Audio is encrypted in transit and stays on the user's local network.

3. ACCESS INSTRUCTIONS AND TEST CREDENTIALS
No account or login is required. No test credentials are needed.
Steps to reach the core features on the submitted build:
1. Open omamic (audio.omamic). The app opens with the persisted theme; no account screen exists.
2. The unpaired screen explains that the free companion desktop app is required on the computer. Tap Hosts & Pairing / Pair computer to see saved/nearby computers. On API 37+, the local network rationale dialog explains why ACCESS_LOCAL_NETWORK is needed.
3. Tap the top-bar Hosts control or the unpaired card to review Hosts & Pairing. On a second device or emulator, no login is needed to inspect the UI. Live pairing requires the free open-source companion desktop app for Linux or Windows from https://omamic.m4marvin.com/ on the same LAN or a USB connection.
4. Tap the top-bar Control Center control to inspect themes, keep-screen-awake, haptics, diagnostics, and the in-app Privacy Policy link (https://omamic.m4marvin.com/privacy).
5. With the companion desktop app running on the same LAN, tap Pair, check the six-digit code on both screens, then tap Trust & Pair. After pairing, tap Start Mic (grant microphone permission) and Start PC Audio. The ongoing notification shows Stop, Mute/Unmute. To prove PC Audio works without microphone permission, deny RECORD_AUDIO and start PC Audio alone.
6. Microphone capture runs only while Start Mic is active; PC Audio playback runs only while Start PC Audio is active. Both stop from the app or the notification.
The app has no accounts, no demo login, no in-app purchases, and no subscriptions.

4. EXTERNAL SERVICES
Service / Purpose
None. There is no backend, account service, analytics, ads, crash-reporting, or cloud audio relay. The app connects only to the user's paired computer over the local network (mDNS/NSD discovery plus direct local QUIC/UDP); the desktop companion is open source at https://github.com/M4Marvin/omamic.

5. REGIONAL DIFFERENCES
This app works the same in every region. There are no purchases, subscriptions, ads, or region-gated features.

6. REGULATED INDUSTRY DOCUMENTATION
Not applicable. omamic is a local audio utility, not a health, finance, gambling, insurance, or legal app.
```

## Evidence notes for the reviewer

- **No PC required to verify the UI:** the unpaired screen, Hosts & Pairing sheet, Control Center sheet, diagnostics, and Privacy Policy link all open without a login or paired computer.
- **Companion desktop requirement is disclosed in-app** on the unpaired screen and in the full description.
- **Permissions:** `RECORD_AUDIO` is requested only after Start Mic; `ACCESS_LOCAL_NETWORK` is requested only when discovery starts on API 37+ with a rationale dialog; notifications are optional for session controls. No contacts, location, SMS, call log, camera, or all-files permissions are requested.
- **Foreground services:** `microphone` and `mediaPlayback` declarations and the required screen-recording script are in `DATA_SAFETY_AND_DECLARATIONS.md`.
- **Replacement URL:** replace the unlisted video placeholder before submitting in Play Console. This is a human step.
