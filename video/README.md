# omamic launch video

26-second, 1920×1080, 60 FPS launch video built with
[fframes](https://github.com/dmtrKovalenko/fframes) (Rust + SVG + Skia).

Final output: `out/omamic-launch.mp4` (committed artifacts ignored).

## Build & render

```sh
cargo build --release
cargo run --release -- render -o out/omamic-launch.mp4
```

Useful CLI (replaces watching the whole render): `timeline`, `inspect`,
`strip <range> -n 10`, `frame <times>`, `preview <time>`, `audio analyze`.

## Structure

- `src/lib.rs` — the video: six scenes (Pain, Fix, Wipe+Dictation, Bento,
  Install, EndCard) on a 120 BPM / 0.5 s beat grid, Catppuccin Mocha palette.
- `media/` — embedded fonts (Inter, JetBrains Mono), synthesized SFX, the
  music bed and the OmniVoice voiceover wavs.

## Regenerating audio assets

The `scripts/` generators are pure-python (numpy / soundfile); the TTS one
needs a venv with `torch` (CUDA), `omnivoice`, `soundfile`, `numpy`:

```sh
scripts/make_sfx.py    # UI click, toggle snap, check chime, whoosh -> media/
scripts/make_beat.py   # 120 BPM music bed -> media/beat.wav
scripts/make_voice.py  # OmniVoice voice design -> media/vo*.wav (needs GPU)
```

Voice lines and pronunciation overrides (CMUdict phones for `omamic` /
`omarchy`) live in `scripts/make_voice.py`; track start times there must match
the windows wired in `src/lib.rs` (`fn audio`).

## Optional live-action assets

Drop files into `assets/` at the project root and they are picked up at
runtime; anything missing falls back to a placeholder backdrop (never fails):

- `clip-fail.mp4`, `clip-fix.mp4` — scene 1/2–3 footage
- `audio-raw.wav`, `audio-clean.wav` (16-bit PCM) — replaces the scene 3
  narration with the raw-vs-filtered mic A/B
- `logos/{superwhisper,wispr-flow,hex}.png|jpg` — logo dock (SVG falls back
  to name pills)
