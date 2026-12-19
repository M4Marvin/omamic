#!/usr/bin/env python3
"""Generate the studio audio kit (VO, tactile UI SFX, and 30s underscore) for omamic fframes."""

import argparse
import asyncio
import json
import os
import subprocess
import tempfile
import urllib.error
import urllib.request
import wave
from pathlib import Path

import numpy as np

SAMPLE_RATE = 48000
MEDIA_DIR = Path(__file__).resolve().parent.parent / "media"
EDGE_VOICE = "en-US-AndrewMultilingualNeural"

# Chris - Charming, Down-to-Earth: natural, warm, conversational studio male narrator
DEFAULT_ELEVENLABS_VOICE_ID = "iP95p4xoKVk53GoZ742B"
# ElevenLabs flagship TTS model (v4) with v3 and multilingual_v2 fallbacks.
DEFAULT_TTS_MODEL = "eleven_v4"
TTS_FALLBACK_MODELS = ("eleven_v4", "eleven_v3", "eleven_multilingual_v2")
SFX_MODELS = ("eleven_text_to_sound_v3", "eleven_text_to_sound_v2")
MUSIC_MODELS = ("music_v2_5", "music_v2", "music_v1")
_UNALLOWED_OUTPUT_FORMATS: set[str] = set()

VO_SPECS = [
    {
        "filename": "vo-act1.wav",
        "text": "No boom arm. No tangled headset. Just the phone on your desk, paired over local QUIC.",
        "start_t": 0.35,
        "max_dur": 4.10,
        "init_rate": 6,
        "speed": 1.15,
        "fan_noise": False,
    },
    {
        "filename": "vo-act2.wav",
        "text": "Tap once to talk directly to your AI tools. Hands off the keyboard.",
        "start_t": 4.95,
        "max_dur": 4.30,
        "init_rate": 4,
        "speed": 1.04,
        "fan_noise": False,
    },
    {
        "filename": "vo-act3a.wav",
        "text": "Need silence mid-match?",
        "start_t": 9.65,
        "max_dur": 1.75,
        "init_rate": 4,
        "speed": 1.04,
        "fan_noise": False,
    },
    {
        "filename": "vo-act3b.wav",
        "text": "Hit mute. An instant desk state you can see from two feet away.",
        "start_t": 11.75,
        "max_dur": 2.65,
        "init_rate": 10,
        "speed": 1.20,
        "fan_noise": False,
    },
    {
        "filename": "vo-act4a.wav",
        "text": "Hear that desk fan?",
        "start_t": 14.55,
        "max_dur": 1.25,
        "init_rate": 6,
        "speed": 1.04,
        "fan_noise": True,
    },
    {
        "filename": "vo-act4b.wav",
        "text": "One tap turns on neural denoise and three-band EQ. Zero bulky mic.",
        "start_t": 15.95,
        "max_dur": 3.15,
        "init_rate": 42,
        "speed": 1.20,
        "fan_noise": False,
    },
    {
        "filename": "vo-act5.wav",
        "text": "Turn on PC audio to hear your games and videos right through your phone. Studio mic and stereo audio, together.",
        "start_t": 19.45,
        "max_dur": 5.75,
        "init_rate": 8,
        "speed": 1.08,
        "fan_noise": False,
    },
    {
        "filename": "vo-act6.wav",
        "text": "Oma-Mic. Mic in. PC audio out. Zero cloud.",
        "start_t": 25.80,
        "max_dur": 3.20,
        "init_rate": 12,
        "speed": 1.12,
        "fan_noise": False,
    },
]

SFX_SPECS = [
    {
        "filename": "sfx-connect.wav",
        "prompt": "subtle minimalist two-tone warm glass-marimba hardware pairing chime, clean dry studio",
        "duration_seconds": 0.7,
        "channels": 1,
    },
    {
        "filename": "sfx-mic-on.wav",
        "prompt": "crisp tactile machined aluminum hardware toggle switch click engaging, damped studio microphone button press, clean dry",
        "duration_seconds": 0.5,
        "channels": 1,
    },
    {
        "filename": "sfx-mute.wav",
        "prompt": "solid damped low-pitched studio hardware mute switch thump turning off, clean dry",
        "duration_seconds": 0.6,
        "channels": 1,
    },
    {
        "filename": "sfx-unmute.wav",
        "prompt": "crisp clean precision hardware switch unmuting back on, light mechanical click, clean dry",
        "duration_seconds": 0.5,
        "channels": 1,
    },
    {
        "filename": "sfx-dsp.wav",
        "prompt": "subtle clean studio audio filter switch snap with tiny airy high-frequency polish sweep",
        "duration_seconds": 0.6,
        "channels": 1,
    },
    {
        "filename": "sfx-pc-on.wav",
        "prompt": "warm subtle stereo hardware audio routing chime, soft analog synth harmonic bloom",
        "duration_seconds": 0.7,
        "channels": 2,
    },
    {
        "filename": "sfx-detent.wav",
        "prompt": "tiny crisp machined metal fader detent tick snapping into center notch, very short clean dry",
        "duration_seconds": 0.5,
        "channels": 1,
    },
]

FAN_HUM_PROMPT = "Quiet desktop computer cooling fan hum and subtle room air noise, steady continuous ambient background"

UNDERSCORE_PROMPT = (
    "Minimalist architectural dark ambient electronic underscore for a sleek hardware audio "
    "product launch film, inspired by Braun and Teenage Engineering design. Warm analog electric "
    "piano pad chords, subtle deep muted sub bass pulse, crisp soft brushed percussion at 108 BPM, "
    "restrained, spacious, clean studio mix, calm warm chord resolution at the end, instrumental only, "
    "no vocals, no aggressive drops."
)


def run_cmd(cmd: list[str]) -> str:
    try:
        res = subprocess.run(cmd, check=True, capture_output=True, text=True)
        return res.stdout
    except subprocess.CalledProcessError as exc:
        if exc.stderr:
            print(f"Command failed ({' '.join(cmd)}): {exc.stderr}", flush=True)
        raise


def ffprobe_info(path: Path) -> dict:
    out = run_cmd([
        "ffprobe",
        "-v", "error",
        "-show_entries", "format=duration:stream=sample_rate,channels",
        "-of", "json",
        str(path),
    ])
    data = json.loads(out)
    stream = data["streams"][0]
    return {
        "duration": float(data["format"]["duration"]),
        "sample_rate": int(stream["sample_rate"]),
        "channels": int(stream["channels"]),
    }


def write_wav_mono(path: Path, samples: np.ndarray, sample_rate: int = SAMPLE_RATE) -> None:
    pcm = np.clip(np.round(samples * 32767.0), -32768, 32767).astype("<i2")
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        wf.writeframes(pcm.tobytes())


def write_wav_stereo(path: Path, left: np.ndarray, right: np.ndarray, sample_rate: int = SAMPLE_RATE) -> None:
    n = min(len(left), len(right))
    interleaved = np.empty((n, 2), dtype="<i2")
    interleaved[:, 0] = np.clip(np.round(left[:n] * 32767.0), -32768, 32767).astype("<i2")
    interleaved[:, 1] = np.clip(np.round(right[:n] * 32767.0), -32768, 32767).astype("<i2")
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(2)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        wf.writeframes(interleaved.tobytes())


def read_wav_mono(path: Path) -> np.ndarray:
    with wave.open(str(path), "rb") as wf:
        assert wf.getnchannels() == 1
        assert wf.getsampwidth() == 2
        frames = wf.readframes(wf.getnframes())
    return np.frombuffer(frames, dtype="<i2").astype(np.float64) / 32768.0


def read_wav_stereo(path: Path) -> tuple[np.ndarray, np.ndarray]:
    with wave.open(str(path), "rb") as wf:
        assert wf.getnchannels() == 2
        assert wf.getsampwidth() == 2
        frames = wf.readframes(wf.getnframes())
    interleaved = np.frombuffer(frames, dtype="<i2").astype(np.float64).reshape(-1, 2) / 32768.0
    return interleaved[:, 0], interleaved[:, 1]


def peak_normalize(samples: np.ndarray, target_db: float) -> np.ndarray:
    peak = float(np.max(np.abs(samples))) if samples.size > 0 else 0.0
    if peak < 1e-9:
        return samples
    gain = (10.0 ** (target_db / 20.0)) / peak
    return samples * gain


def elevenlabs_post(
    api_key: str,
    endpoint: str,
    body: dict,
    formats: tuple[str, ...],
    timeout: int = 30,
) -> bytes:
    """POST JSON to ElevenLabs API trying preferred output_format values in order."""
    last_err: Exception | None = None
    for fmt in formats:
        if fmt in _UNALLOWED_OUTPUT_FORMATS:
            continue
        url = f"https://api.elevenlabs.io{endpoint}?output_format={fmt}"
        req = urllib.request.Request(
            url,
            data=json.dumps(body).encode("utf-8"),
            headers={
                "xi-api-key": api_key,
                "Content-Type": "application/json",
                "Accept": "audio/mpeg",
            },
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                return resp.read()
        except urllib.error.HTTPError as exc:
            last_err = exc
            if exc.code in (400, 403):
                err_body = exc.read().decode("utf-8", "replace")
                if "output_format" in err_body:
                    _UNALLOWED_OUTPUT_FORMATS.add(fmt)
                    continue
                raise urllib.error.HTTPError(
                    exc.url, exc.code, err_body, exc.headers, None
                ) from exc
            raise
    assert last_err is not None
    raise last_err


async def synthesize_tts_raw(
    text: str,
    rate_pct: int,
    out_mp3: Path,
    speed: float = 1.0,
    previous_text: str | None = None,
    next_text: str | None = None,
) -> str:
    api_key = os.environ.get("ELEVENLABS_API_KEY", "").strip()
    if api_key:
        voice_id = os.environ.get("ELEVENLABS_VOICE_ID", DEFAULT_ELEVENLABS_VOICE_ID)
        preferred_model = os.environ.get("ELEVENLABS_TTS_MODEL", DEFAULT_TTS_MODEL)
        models = tuple(dict.fromkeys([preferred_model, *TTS_FALLBACK_MODELS]))

        def _fetch() -> tuple[bytes, str]:
            for model_id in models:
                voice_settings: dict = {
                    "stability": 0.5,
                    "similarity_boost": 0.78,
                    "style": 0.0,
                    "use_speaker_boost": True,
                }
                if abs(speed - 1.0) > 1e-3:
                    voice_settings["speed"] = max(0.7, min(1.2, float(speed)))
                base_body: dict = {
                    "text": text,
                    "model_id": model_id,
                    "voice_settings": voice_settings,
                }
                body_with_ctx = dict(base_body)
                if previous_text:
                    body_with_ctx["previous_text"] = previous_text
                if next_text:
                    body_with_ctx["next_text"] = next_text

                candidates = [body_with_ctx]
                if previous_text or next_text:
                    candidates.append(base_body)

                for body in candidates:
                    try:
                        data = elevenlabs_post(
                            api_key,
                            f"/v1/text-to-speech/{voice_id}",
                            body,
                            ("mp3_44100_192", "mp3_44100_128"),
                            timeout=30,
                        )
                        return data, model_id
                    except urllib.error.HTTPError as exc:
                        if exc.code in (400, 422):
                            continue
                        if exc.code == 404:
                            break
                        raise
            raise RuntimeError("All ElevenLabs TTS model attempts failed")

        data, used_model = await asyncio.to_thread(_fetch)
        out_mp3.write_bytes(data)
        return used_model

    rate_str = f"+{rate_pct}%" if rate_pct >= 0 else f"{rate_pct}%"
    import edge_tts  # noqa: PLC0415

    last_err = None
    for retry in range(4):
        try:
            comm = edge_tts.Communicate(text, EDGE_VOICE, rate=rate_str)
            await comm.save(str(out_mp3))
            return EDGE_VOICE
        except Exception as exc:
            last_err = exc
            await asyncio.sleep(1.0 * (retry + 1))
    raise last_err


def polish_voice(
    raw_mp3: Path,
    out_wav: Path,
    atempo: float = 1.0,
    tight_pauses: bool = False,
) -> None:
    tempo_filter = f"atempo={atempo:.4f}," if atempo > 1.005 else ""
    pause_filter = (
        "silenceremove=stop_periods=-1:stop_duration=0.14:stop_threshold=-40dB:stop_silence=0.11,"
        if tight_pauses
        else ""
    )
    filter_chain = (
        "silenceremove=start_periods=1:start_duration=0:start_threshold=-46dB:start_silence=0.01,"
        "areverse,"
        "silenceremove=start_periods=1:start_duration=0:start_threshold=-46dB:start_silence=0.01,"
        "areverse,"
        f"{pause_filter}"
        f"{tempo_filter}"
        "highpass=f=75"
    )
    run_cmd([
        "ffmpeg", "-y", "-loglevel", "error",
        "-i", str(raw_mp3),
        "-af", filter_chain,
        "-ar", str(SAMPLE_RATE),
        "-ac", "1",
        "-c:a", "pcm_s16le",
        str(out_wav),
    ])
    samples = read_wav_mono(out_wav)
    samples = peak_normalize(samples, target_db=-2.0)
    write_wav_mono(out_wav, samples)


def generate_fan_hum_samples(api_key: str, tmp: Path) -> np.ndarray | None:
    """Generate 2.0s real desktop cooling fan hum via ElevenLabs SFX API."""
    if not api_key:
        return None
    fan_mp3 = tmp / "fan_hum.mp3"
    fan_wav = tmp / "fan_hum.wav"
    for model_id in SFX_MODELS:
        try:
            data = elevenlabs_post(
                api_key,
                "/v1/sound-generation",
                {
                    "text": FAN_HUM_PROMPT,
                    "model_id": model_id,
                    "duration_seconds": 2.0,
                    "prompt_influence": 0.45,
                },
                ("mp3_44100_192", "mp3_44100_128"),
                timeout=30,
            )
            fan_mp3.write_bytes(data)
            run_cmd([
                "ffmpeg", "-y", "-loglevel", "error",
                "-i", str(fan_mp3),
                "-af", "highpass=f=50",
                "-ar", str(SAMPLE_RATE),
                "-ac", "1",
                "-c:a", "pcm_s16le",
                str(fan_wav),
            ])
            print(f"SFX fan-hum generated via {model_id}", flush=True)
            return read_wav_mono(fan_wav)
        except urllib.error.HTTPError as exc:
            if exc.code in (400, 404, 422):
                continue
            raise
    return None


def add_pc_fan_bed(wav_path: Path, real_fan_samples: np.ndarray | None = None) -> None:
    """Mix real PC desk-fan hum at -15 dB relative to voice under vo-act4a.wav."""
    voice = read_wav_mono(wav_path)
    n = len(voice)
    voice_rms = float(np.sqrt(np.mean(voice ** 2)))
    target_noise_rms = voice_rms * (10.0 ** (-15.0 / 20.0))

    if real_fan_samples is not None and len(real_fan_samples) > n:
        offset = min(int(0.25 * SAMPLE_RATE), max(0, len(real_fan_samples) - n))
        raw_noise = real_fan_samples[offset : offset + n].copy()
    else:
        rng = np.random.default_rng(42)
        white = rng.standard_normal(n)
        freqs = np.fft.rfftfreq(n, 1.0 / SAMPLE_RATE)
        spec = np.fft.rfft(white)
        pink_spec = spec / np.sqrt(np.maximum(freqs, 20.0))
        pink = np.fft.irfft(pink_spec, n=n)
        lp_spec = pink_spec / np.sqrt(1.0 + (freqs / 1800.0) ** 2)
        lp_air = np.fft.irfft(lp_spec, n=n)
        pink = pink / max(1e-9, float(np.std(pink)))
        lp_air = lp_air / max(1e-9, float(np.std(lp_air)))
        t = np.arange(n, dtype=np.float64) / SAMPLE_RATE
        hum = (
            0.45 * np.sin(2.0 * np.pi * 118.0 * t)
            + 0.22 * np.sin(2.0 * np.pi * 236.0 * t + 0.4)
            + 0.10 * np.sin(2.0 * np.pi * 354.0 * t + 1.1)
        )
        raw_noise = 0.65 * lp_air + 0.22 * pink + 0.45 * hum

    noise_rms = float(np.sqrt(np.mean(raw_noise ** 2)))
    scale = target_noise_rms / max(1e-9, noise_rms)

    fade_n = min(int(0.015 * SAMPLE_RATE), n // 4)
    env = np.ones(n, dtype=np.float64)
    if fade_n > 0:
        env[:fade_n] = np.linspace(0.0, 1.0, fade_n)
        env[-fade_n:] = np.linspace(1.0, 0.0, fade_n)

    mixed = voice + raw_noise * scale * env
    mixed = peak_normalize(mixed, target_db=-2.0)
    write_wav_mono(wav_path, mixed)


async def process_one_vo(
    spec: dict,
    tmp: Path,
    previous_text: str | None = None,
    next_text: str | None = None,
    real_fan_samples: np.ndarray | None = None,
) -> str:
    out_wav = MEDIA_DIR / spec["filename"]
    rate = spec["init_rate"]
    raw_mp3 = tmp / f"{spec['filename']}.mp3"
    use_elevenlabs = bool(os.environ.get("ELEVENLABS_API_KEY", "").strip())

    used_model = await synthesize_tts_raw(
        spec["text"],
        rate,
        raw_mp3,
        speed=spec.get("speed", 1.0),
        previous_text=previous_text,
        next_text=next_text,
    )
    await asyncio.to_thread(polish_voice, raw_mp3, out_wav)
    dur = (await asyncio.to_thread(ffprobe_info, out_wav))["duration"]

    if not use_elevenlabs and dur > spec["max_dur"] and rate < 60:
        needed_rate = int(round((100 + rate) * (dur / (spec["max_dur"] * 0.95)) - 100))
        rate = min(60, max(rate + 8, needed_rate))
        await synthesize_tts_raw(spec["text"], rate, raw_mp3)
        await asyncio.to_thread(polish_voice, raw_mp3, out_wav)
        dur = (await asyncio.to_thread(ffprobe_info, out_wav))["duration"]

    tight = False
    tempo = 1.0
    if dur > spec["max_dur"]:
        tight = True
        await asyncio.to_thread(polish_voice, raw_mp3, out_wav, 1.0, True)
        dur = (await asyncio.to_thread(ffprobe_info, out_wav))["duration"]

    if dur > spec["max_dur"]:
        tempo = min(1.45, dur / (spec["max_dur"] * 0.99))
        await asyncio.to_thread(polish_voice, raw_mp3, out_wav, tempo, tight)
        dur = (await asyncio.to_thread(ffprobe_info, out_wav))["duration"]

    if spec["fan_noise"]:
        await asyncio.to_thread(add_pc_fan_bed, out_wav, real_fan_samples)

    print(
        f"VO {spec['filename']}: dur={dur:.3f}s, tight={tight}, atempo={tempo:.4f}",
        flush=True,
    )
    return used_model


async def generate_voiceovers_async(only: str | None = None) -> None:
    api_key = os.environ.get("ELEVENLABS_API_KEY", "").strip()
    only_norm = only.strip() if only else None
    targets = [
        (i, spec)
        for i, spec in enumerate(VO_SPECS)
        if only_norm is None
        or spec["filename"] == only_norm
        or Path(spec["filename"]).stem == only_norm
    ]
    if not targets:
        return
    needs_fan = any(spec["fan_noise"] for _, spec in targets)
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        real_fan_samples = (
            await asyncio.to_thread(generate_fan_hum_samples, api_key, tmp)
            if needs_fan
            else None
        )
        used_models = set()
        for i, spec in targets:
            prev_txt = VO_SPECS[i - 1]["text"] if i > 0 else None
            next_txt = VO_SPECS[i + 1]["text"] if i + 1 < len(VO_SPECS) else None
            used_model = await process_one_vo(
                spec,
                tmp,
                previous_text=prev_txt,
                next_text=next_txt,
                real_fan_samples=real_fan_samples if spec["fan_noise"] else None,
            )
            used_models.add(used_model)
        print(f"TTS models used: {sorted(used_models)}", flush=True)


def env_perc(t: np.ndarray, attack: float, decay: float) -> np.ndarray:
    out = np.zeros_like(t, dtype=np.float64)
    active = t >= 0.0
    atk = active & (t < attack)
    dec = active & (t >= attack)
    out[atk] = t[atk] / max(1e-6, attack)
    out[dec] = np.exp(-(t[dec] - attack) / max(1e-6, decay))
    return out


def generate_sfx_fallback() -> None:
    rng = np.random.default_rng(1337)

    t = np.arange(int(0.22 * SAMPLE_RATE), dtype=np.float64) / SAMPLE_RATE
    e1 = env_perc(t, 0.005, 0.065)
    e2 = env_perc(t - 0.055, 0.005, 0.085)
    tone1 = np.sin(2.0 * np.pi * 587.33 * t) + 0.25 * np.sin(2.0 * np.pi * 1174.66 * t)
    tone2 = np.sin(2.0 * np.pi * 880.00 * (t - 0.055)) + 0.20 * np.sin(2.0 * np.pi * 1760.0 * (t - 0.055))
    write_wav_mono(MEDIA_DIR / "sfx-connect.wav", peak_normalize(0.55 * e1 * tone1 + 0.65 * e2 * tone2, -3.0))

    t = np.arange(int(0.12 * SAMPLE_RATE), dtype=np.float64) / SAMPLE_RATE
    click = env_perc(t, 0.001, 0.008) * (0.6 * np.sin(2.0 * np.pi * 1850.0 * t) + 0.4 * rng.uniform(-1.0, 1.0, len(t)))
    freq = 240.0 + 260.0 * (1.0 - np.exp(-t / 0.025))
    phase = np.cumsum(2.0 * np.pi * freq / SAMPLE_RATE)
    body = env_perc(t, 0.003, 0.032) * np.sin(phase)
    write_wav_mono(MEDIA_DIR / "sfx-mic-on.wav", peak_normalize(0.45 * click + 0.70 * body, -3.0))

    t = np.arange(int(0.14 * SAMPLE_RATE), dtype=np.float64) / SAMPLE_RATE
    freq = 75.0 + 85.0 * np.exp(-t / 0.020)
    phase = np.cumsum(2.0 * np.pi * freq / SAMPLE_RATE)
    thump = env_perc(t, 0.002, 0.038) * np.sin(phase)
    damped_click = env_perc(t, 0.001, 0.005) * np.sin(2.0 * np.pi * 920.0 * t) * 0.25
    write_wav_mono(MEDIA_DIR / "sfx-mute.wav", peak_normalize(thump + damped_click, -3.0))

    t = np.arange(int(0.12 * SAMPLE_RATE), dtype=np.float64) / SAMPLE_RATE
    freq = 480.0 + 320.0 * (1.0 - np.exp(-t / 0.022))
    phase = np.cumsum(2.0 * np.pi * freq / SAMPLE_RATE)
    snap = env_perc(t, 0.001, 0.006) * np.sin(2.0 * np.pi * 2400.0 * t) * 0.5
    body = env_perc(t, 0.002, 0.028) * np.sin(phase) * 0.7
    write_wav_mono(MEDIA_DIR / "sfx-unmute.wav", peak_normalize(snap + body, -3.0))

    t = np.arange(int(0.16 * SAMPLE_RATE), dtype=np.float64) / SAMPLE_RATE
    freq = 320.0 + 1850.0 * (1.0 - np.exp(-t / 0.035))
    phase = np.cumsum(2.0 * np.pi * freq / SAMPLE_RATE)
    sweep = env_perc(t, 0.003, 0.042) * np.sin(phase) * 0.65
    chime = env_perc(t - 0.015, 0.003, 0.045) * np.sin(2.0 * np.pi * 1174.66 * t) * 0.35
    write_wav_mono(MEDIA_DIR / "sfx-dsp.wav", peak_normalize(sweep + chime, -3.0))

    t = np.arange(int(0.24 * SAMPLE_RATE), dtype=np.float64) / SAMPLE_RATE
    e_l = env_perc(t, 0.006, 0.080)
    e_r = env_perc(t - 0.035, 0.006, 0.095)
    l_pc = e_l * (np.sin(2.0 * np.pi * 587.33 * t) + 0.2 * np.sin(2.0 * np.pi * 880.0 * t))
    r_pc = 0.35 * l_pc + e_r * (
        np.sin(2.0 * np.pi * 880.0 * (t - 0.035)) + 0.2 * np.sin(2.0 * np.pi * 1174.66 * (t - 0.035))
    )
    l_pc = l_pc + 0.35 * (e_r * np.sin(2.0 * np.pi * 880.0 * (t - 0.035)))
    peak = max(float(np.max(np.abs(l_pc))), float(np.max(np.abs(r_pc))), 1e-9)
    gain = (10.0 ** (-3.0 / 20.0)) / peak
    write_wav_stereo(MEDIA_DIR / "sfx-pc-on.wav", l_pc * gain, r_pc * gain)

    t = np.arange(int(0.06 * SAMPLE_RATE), dtype=np.float64) / SAMPLE_RATE
    tick = env_perc(t, 0.0005, 0.005) * (
        0.7 * np.sin(2.0 * np.pi * 3200.0 * t) + 0.4 * np.sin(2.0 * np.pi * 1150.0 * t)
    )
    write_wav_mono(MEDIA_DIR / "sfx-detent.wav", peak_normalize(tick, -3.0))


def generate_sfx() -> None:
    api_key = os.environ.get("ELEVENLABS_API_KEY", "").strip()
    if not api_key:
        generate_sfx_fallback()
        return

    used_models = set()
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        for spec in SFX_SPECS:
            raw_mp3 = tmp / f"{spec['filename']}.mp3"
            out_wav = MEDIA_DIR / spec["filename"]
            channels = spec["channels"]

            generated_model = None
            for model_id in SFX_MODELS:
                try:
                    data = elevenlabs_post(
                        api_key,
                        "/v1/sound-generation",
                        {
                            "text": spec["prompt"],
                            "model_id": model_id,
                            "duration_seconds": spec["duration_seconds"],
                            "prompt_influence": 0.45,
                        },
                        ("mp3_44100_192", "mp3_44100_128"),
                        timeout=45,
                    )
                    raw_mp3.write_bytes(data)
                    generated_model = model_id
                    break
                except urllib.error.HTTPError as exc:
                    if exc.code in (400, 404, 422):
                        continue
                    raise

            if generated_model is None:
                raise RuntimeError(f"Failed to generate SFX {spec['filename']}")

            used_models.add(generated_model)
            # Trim leading silence frame-accurately at transient onset and trailing dead silence
            filter_chain = (
                "silenceremove=start_periods=1:start_duration=0:start_threshold=-40dB:detection=peak,"
                "areverse,"
                "silenceremove=start_periods=1:start_duration=0:start_threshold=-55dB:start_silence=0.015:detection=peak,"
                "areverse,"
                "highpass=f=45"
            )
            run_cmd([
                "ffmpeg", "-y", "-loglevel", "error",
                "-i", str(raw_mp3),
                "-af", filter_chain,
                "-ar", str(SAMPLE_RATE),
                "-ac", str(channels),
                "-c:a", "pcm_s16le",
                str(out_wav),
            ])
            if channels == 2:
                left, right = read_wav_stereo(out_wav)
                peak = max(float(np.max(np.abs(left))), float(np.max(np.abs(right))), 1e-9)
                gain = (10.0 ** (-3.0 / 20.0)) / peak
                write_wav_stereo(out_wav, left * gain, right * gain)
            else:
                samples = read_wav_mono(out_wav)
                write_wav_mono(out_wav, peak_normalize(samples, -3.0))

    print(f"SFX models used: {sorted(used_models)}", flush=True)


def generate_underscore_synth() -> None:
    """Synthesize 30.0s 48kHz stereo restrained architectural studio underscore (108 BPM, D minor)."""
    dur = 30.0
    n = int(dur * SAMPLE_RATE)
    t = np.arange(n, dtype=np.float64) / SAMPLE_RATE
    beat_dur = 60.0 / 108.0
    bar_dur = beat_dur * 4.0
    eighth_dur = beat_dur * 0.5

    chords = [
        (73.42, [293.66, 349.23, 440.00, 523.25, 659.25]),
        (58.27, [233.08, 293.66, 349.23, 440.00, 523.25]),
        (98.00, [261.63, 349.23, 392.00, 466.16, 587.33]),
        (55.00, [220.00, 293.66, 329.63, 392.00, 523.25]),
    ]

    chord_idx = np.where(t >= 25.5, 0, (t / bar_dur).astype(np.int64) % len(chords))
    bass_freqs = np.array([c[0] for c in chords])[chord_idx]

    beat_pos = (t % beat_dur) / beat_dur
    sub_env = np.where(
        beat_pos < 0.12,
        np.sin(np.pi * np.minimum(1.0, beat_pos / 0.12)),
        np.exp(-(beat_pos - 0.12) * 3.5),
    )
    sub_env *= np.where(t >= 25.8, np.maximum(0.0, 1.0 - (t - 25.8) / 2.2), 1.0)
    bass_phase = np.cumsum(2.0 * np.pi * bass_freqs / SAMPLE_RATE)
    sub_s = 0.42 * sub_env * (0.85 * np.sin(bass_phase) + 0.15 * np.sin(2.0 * bass_phase))

    bar_t = t % bar_dur
    res_t = np.maximum(0.0, t - 25.5)
    pad_env = np.where(
        t >= 25.5,
        np.minimum(1.0, res_t / 0.25) * np.exp(-res_t * 0.22),
        np.minimum(1.0, bar_t / 0.18) * np.exp(-bar_t * 0.32),
    )

    swell = np.where(
        (t >= 19.0) & (t <= 25.2),
        1.0 + 0.32 * np.sin(np.pi * (t - 19.0) / 6.2),
        1.0,
    )

    pad_l = np.zeros(n, dtype=np.float64)
    pad_r = np.zeros(n, dtype=np.float64)
    tine_env = np.exp(-bar_t * 4.5) * 0.14
    for note_idx in range(5):
        note_freqs = np.array([c[1][note_idx] for c in chords])[chord_idx]
        detune = 0.0018 * (note_idx - 2)
        ph_l = np.cumsum(2.0 * np.pi * note_freqs * (1.0 - detune) / SAMPLE_RATE)
        ph_r = np.cumsum(2.0 * np.pi * note_freqs * (1.0 + detune) / SAMPLE_RATE)
        tine = tine_env * np.sin(3.0 * 0.5 * (ph_l + ph_r))
        pan = 0.5 + 0.22 * np.sin(note_idx * 1.7 + 0.3)
        pad_l += (np.sin(ph_l) + tine) * (1.0 - pan)
        pad_r += (np.sin(ph_r) + tine) * pan

    pad_gain = 0.14 * pad_env * swell
    pad_l *= pad_gain
    pad_r *= pad_gain

    rng = np.random.default_rng(2026)
    white = rng.uniform(-1.0, 1.0, n)
    hp_noise = np.diff(white, prepend=0.0) * 0.5
    eighth_idx = (t / eighth_dur).astype(np.int64)
    eighth_t = t % eighth_dur
    hat_mask = (t >= 0.8) & (t < 25.5) & ((eighth_idx % 2) == 1)
    hat_s = np.where(hat_mask, 0.045 * np.exp(-eighth_t / 0.012) * hp_noise * swell, 0.0)

    master = np.ones(n, dtype=np.float64)
    master = np.where(t < 0.4, t / 0.4, master)
    master = np.where(t > 28.0, np.maximum(0.0, (30.0 - t) / 2.0), master)

    left = (sub_s + pad_l + hat_s) * master
    right = (sub_s + pad_r + hat_s) * master

    peak = max(float(np.max(np.abs(left))), float(np.max(np.abs(right))), 1e-9)
    gain = (10.0 ** (-3.0 / 20.0)) / peak
    write_wav_stereo(MEDIA_DIR / "underscore.wav", left * gain, right * gain)


def generate_underscore() -> None:
    out_wav = MEDIA_DIR / "underscore.wav"
    api_key = os.environ.get("ELEVENLABS_API_KEY", "").strip()
    if api_key:
        with tempfile.TemporaryDirectory() as tmpdir:
            raw_mp3 = Path(tmpdir) / "underscore.mp3"
            for model_id in MUSIC_MODELS:
                try:
                    data = elevenlabs_post(
                        api_key,
                        "/v1/music",
                        {
                            "prompt": UNDERSCORE_PROMPT,
                            "model_id": model_id,
                            "music_length_ms": 30000,
                            "force_instrumental": True,
                        },
                        ("mp3_48000_192", "mp3_44100_128"),
                        timeout=120,
                    )
                    raw_mp3.write_bytes(data)
                    run_cmd([
                        "ffmpeg", "-y", "-loglevel", "error",
                        "-i", str(raw_mp3),
                        "-af", (
                            "apad=whole_dur=30.0,atrim=0:30.0,"
                            "afade=t=in:st=0:d=0.4,"
                            "afade=t=out:st=28.2:d=1.8"
                        ),
                        "-ar", str(SAMPLE_RATE),
                        "-ac", "2",
                        "-c:a", "pcm_s16le",
                        str(out_wav),
                    ])
                    left, right = read_wav_stereo(out_wav)
                    peak = max(float(np.max(np.abs(left))), float(np.max(np.abs(right))), 1e-9)
                    gain = (10.0 ** (-3.0 / 20.0)) / peak
                    write_wav_stereo(out_wav, left * gain, right * gain)
                    print(f"Underscore generated via {model_id}", flush=True)
                    return
                except urllib.error.HTTPError as exc:
                    if exc.code in (402, 403):
                        if out_wav.is_file():
                            print(
                                f"Music API unavailable on current plan (HTTP {exc.code}); preserving existing {out_wav.name}.",
                                flush=True,
                            )
                            return
                        break
                    if exc.code in (400, 404, 422):
                        continue
                    raise

    if out_wav.is_file() and api_key:
        print(f"Preserving existing {out_wav.name}.", flush=True)
        return
    generate_underscore_synth()


def verify_all() -> None:
    print("=== AUDIO KIT VERIFICATION ===")
    prev_end = 0.0
    errors: list[str] = []
    for spec in VO_SPECS:
        p = MEDIA_DIR / spec["filename"]
        info = ffprobe_info(p)
        end_t = spec["start_t"] + info["duration"]
        print(
            f"VO  {spec['filename']:16s} | {info['sample_rate']}Hz ch={info['channels']} | "
            f"dur={info['duration']:.3f}s (max {spec['max_dur']:.2f}s) | window {spec['start_t']:.2f}s..{end_t:.2f}s"
        )
        if info["sample_rate"] != SAMPLE_RATE:
            errors.append(f"{p.name} sample rate {info['sample_rate']}")
        if info["duration"] > spec["max_dur"]:
            errors.append(f"{p.name} duration {info['duration']:.3f}s > {spec['max_dur']:.3f}s")
        if spec["start_t"] < prev_end:
            errors.append(f"{p.name} overlaps previous VO ({spec['start_t']} < {prev_end:.3f})")
        prev_end = end_t

    for name in [
        "sfx-connect.wav", "sfx-mic-on.wav", "sfx-mute.wav", "sfx-unmute.wav",
        "sfx-dsp.wav", "sfx-pc-on.wav", "sfx-detent.wav", "underscore.wav",
    ]:
        p = MEDIA_DIR / name
        info = ffprobe_info(p)
        print(f"AUD {name:16s} | {info['sample_rate']}Hz ch={info['channels']} | dur={info['duration']:.3f}s")
        if info["sample_rate"] != SAMPLE_RATE:
            errors.append(f"{p.name} sample rate {info['sample_rate']}")

    if errors:
        raise AssertionError("; ".join(errors))


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate omamic fframes audio assets.")
    parser.add_argument("--skip-sfx", action="store_true", help="Keep existing sfx-*.wav files.")
    parser.add_argument(
        "--skip-underscore", action="store_true", help="Keep existing underscore.wav."
    )
    parser.add_argument(
        "--only",
        type=str,
        default=None,
        help="Regenerate only the specified VO clip (e.g. vo-act6.wav or vo-act6).",
    )
    args = parser.parse_args()

    MEDIA_DIR.mkdir(parents=True, exist_ok=True)
    asyncio.run(generate_voiceovers_async(only=args.only))
    if not args.only:
        if not args.skip_sfx:
            generate_sfx()
        if not args.skip_underscore:
            generate_underscore()
    verify_all()


if __name__ == "__main__":
    main()
