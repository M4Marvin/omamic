# Voiceover Cues & Audio Remux Guide

The primary deliverable of `omamic-launch` renders a **silent master** (`AudioMap::none()`, 1 video stream at 1920x1080 @ 60fps, 30.0s).

## Attaching Voiceover Audio

### Option A — Native `OMAMIC_VO_WAV` Hook (Recommended)
Export a 30.0s stereo or mono `.wav` aligned to the exact act timestamps below, then render directly with:

```bash
OMAMIC_VO_WAV=/path/to/voiceover.wav cargo run --release -- render -o omamic-launch-vo.mp4
```

When `OMAMIC_VO_WAV` is set and the file exists, `src/main.rs` decodes it via `fframes_media::PreloadedAudioData` and attaches it as `AudioTrack::new("vo.wav", Second(0.0)..Eof).voice()`.

### Option B — One-Command FFmpeg Remux (No Re-encode of Video)

```bash
ffmpeg -y -i omamic-launch.mp4 -i voiceover.wav -c:v copy -c:a aac -b:a 192k -shortest omamic-launch-vo.mp4
```

---

## Timestamped Voiceover Script (Acts 1–6 · 30.0s)

| Act | Time Range | Visual Beat | Voiceover Line (Delivery Notes) |
| :--- | :--- | :--- | :--- |
| **Act 1 — Setup** | `0.2s – 4.5s` | Desk POV; host pairs (`● beast`) at `2.0s` | **"No boom arm. No tangled headset. Just the phone on your desk—paired in milliseconds over local QUIC."** *(calm, direct)* |
| **Act 2 — AI Dictation** | `4.5s – 9.5s` | Tap `Start Mic` (`5.2s`); AI prompt types (`5.35s–9.3s`) | **"Tap once to talk directly to your AI tools, hands off the keyboard."** *(steady cadence)* |
| **Act 3 — Gaming Comms** | `9.5s – 14.5s` | Tactical HUD; `Mute` flip (`11.5s`) -> `Unmute` (`13.4s`) | **"Need silence mid-match? Hit mute—an instant desk state you can see from two feet away."** *(crisp pause on `11.5s` mute)* |
| **Act 4 — Streaming & DSP** | `14.5s – 19.0s` | OBS dock; `14.5s–15.8s` raw fan noise -> `15.8s–19.0s` DFN3 + 3-Band EQ | **"Hear the room fan? *(1.3s raw fan-noise bed)* One tap engages real-time neural denoise and three-band EQ. *(2.0s clean studio vocal)* Zero bulky mic."** *(3s raw-vs-DFN3 A/B beat anchored at `15.8s`)* |
| **Act 5 — PC Audio & Dual Mode** | `19.0s – 25.5s` | `Start PC Audio` (`19.8s`), fader `65%->100%` (`20.4s–21.8s`), Landscape cut (`22.8s`) | **"Flip on PC audio to hear your games and videos through your phone—mic and stereo audio, together."** *(confident)* |
| **Act 6 — End Card** | `25.5s – 30.0s` | Brand mark, pills, `1.5s` silent hold (`28.5s–30.0s`) | **"omamic. Mic in. PC audio out. Zero cloud."** *(land cleanly before `28.5s` hold)* |
