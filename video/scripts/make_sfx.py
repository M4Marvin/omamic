#!/usr/bin/env python3
"""Synthesize the UI sound effects for the omamic launch video (16-bit mono WAV)."""
import math, random, struct, wave
from pathlib import Path

SR = 48000
OUT = Path(__file__).resolve().parent.parent / "media"
random.seed(2601)


def write_wav(name, samples):
    path = OUT / name
    with wave.open(str(path), "w") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes(b"".join(
            struct.pack("<h", int(max(-1.0, min(1.0, s)) * 32000)) for s in samples
        ))
    print(f"{name}: {len(samples) / SR:.3f}s")


def click(freq=2100.0, dur=0.06, peak=0.5, noise=0.15):
    n = int(SR * dur)
    out = []
    for i in range(n):
        t = i / SR
        env = math.exp(-t * 60.0)
        s = peak * env * math.sin(2 * math.pi * freq * t)
        s += noise * peak * env * (random.random() * 2 - 1)
        out.append(s)
    return out


def toggle():
    n = int(SR * 0.09)
    out = []
    for i in range(n):
        t = i / SR
        f = 1500.0 - 400.0 * t / 0.09  # quick downward snap
        env = math.exp(-t * 40.0)
        s = 0.55 * env * math.sin(2 * math.pi * f * t)
        s += 0.2 * env * (random.random() * 2 - 1)
        out.append(s)
    return out


def check_chime():
    out = []
    for f, start, dur in [(880.0, 0.0, 0.12), (1174.66, 0.10, 0.22)]:
        n = int(SR * dur)
        buf = []
        for i in range(n):
            t = i / SR
            env = math.exp(-t * 14.0) * min(1.0, t / 0.01)
            buf.append(0.4 * env * math.sin(2 * math.pi * f * t))
        for i in range(n):
            idx = int(start * SR) + i
            if idx < len(out):
                out[idx] += buf[i]
            else:
                out.append(buf[i])
    # pad to full length
    total = int(SR * 0.36)
    out += [0.0] * (total - len(out))
    return out


def whoosh(dur=1.7):
    n = int(SR * dur)
    out = []
    lp = 0.0
    for i in range(n):
        t = i / SR
        p = t / dur
        # amplitude: swell up, taper down
        env = math.sin(math.pi * min(1.0, p)) ** 1.5 * 0.4
        # lowpass cutoff sweeps up with the sweep
        cutoff = 0.04 + 0.30 * p
        x = random.random() * 2 - 1
        lp += cutoff * (x - lp)
        out.append(lp * env * 2.2)
    return out


write_wav("sfx-click.wav", click())
write_wav("sfx-toggle.wav", toggle())
write_wav("sfx-check.wav", check_chime())
write_wav("sfx-whoosh.wav", whoosh())
