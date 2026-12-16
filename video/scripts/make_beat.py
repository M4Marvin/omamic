#!/usr/bin/env python3
"""Light catchy 120 BPM beat for the omamic launch video (matches the 0.5s beat grid).

A minor, four-bar loop (Am | F | C | G). Sections build with the scenes:
kick -> hats -> clap -> arp, pad+boom outro at the end card.
"""
from pathlib import Path

import numpy as np
import wave

SR = 48000
DUR = 26.0
BPM = 120.0
BEAT = 60.0 / BPM  
rng = np.random.default_rng(2601)

N = int(SR * DUR)
mix = np.zeros(N)

def add(sig, at):
    i = int(at * SR)
    j = min(N, i + len(sig))
    if i < N:
        mix[i:j] += sig[: j - i]

def env_exp(n, rate):
    return np.exp(-np.arange(n) / SR * rate)

def kick():
    n = int(SR * 0.28)
    t = np.arange(n) / SR
    f = 150.0 * np.exp(-t * 26.0) + 42.0
    ph = 2 * np.pi * np.cumsum(f) / SR
    return 0.85 * env_exp(n, 14.0) * np.sin(ph)

def clap():
    n = int(SR * 0.14)
    noise = rng.standard_normal(n)
    noise = np.diff(noise, prepend=0.0)  
    return 0.30 * env_exp(n, 34.0) * noise

def hat(open_=False):
    n = int(SR * (0.09 if open_ else 0.035))
    noise = rng.standard_normal(n)
    noise = np.diff(np.diff(noise, prepend=0.0), prepend=0.0)  
    return (0.16 if open_ else 0.11) * env_exp(n, 70.0) * noise

def lowpass(sig, k=0.25):
    out = np.empty_like(sig)
    acc = 0.0
    for i, s in enumerate(sig):
        acc += k * (s - acc)
        out[i] = acc
    return out

def bass(freq):
    n = int(SR * 0.23)
    t = np.arange(n) / SR
    s = np.sin(2 * np.pi * freq * t) + 0.35 * np.sin(4 * np.pi * freq * t)
    s = 0.32 * env_exp(n, 12.0) * lowpass(s, 0.3)
    
    s[:80] += 0.05 * np.linspace(1, 0, 80) * rng.standard_normal(80)
    return s

def pluck(freq):
    n = int(SR * 0.45)
    t = np.arange(n) / SR
    s = (np.sin(2 * np.pi * freq * t)
         + 0.4 * np.sin(2 * np.pi * 2 * freq * t)
         + 0.2 * np.sin(2 * np.pi * 3 * freq * t))
    return 0.15 * env_exp(n, 9.0) * s

def pad(freqs, dur, amp=0.06):
    n = int(SR * dur)
    t = np.arange(n) / SR
    s = np.zeros(n)
    for f in freqs:
        s += np.sin(2 * np.pi * f * t + rng.uniform(0, 6.28))
        s += 0.5 * np.sin(2 * np.pi * f * 1.005 * t)
    a = np.minimum(1.0, t / 0.8) * np.exp(-np.maximum(0.0, t - dur + 1.5) * 2.0)
    return amp * a * lowpass(s, 0.15)


BARS = [
    (110.0, [440.0, 523.25, 659.25]),        
    (87.31, [349.23, 523.25, 698.46]),       
    (130.81, [392.0, 523.25, 659.25]),       
    (98.0, [392.0, 493.88, 587.33]),         
]


t_beats = np.arange(0.0, 24.0, BEAT)
for b in t_beats:
    bar = int(b // 4) % 4
    pos = b % 4  
    root, _ = BARS[bar]
    if pos % 2 == 0:  
        add(kick(), b)
        add(bass(root), b)
        if pos == 2:
            add(bass(root), b + BEAT / 2 * 0.0)  
    else:             
        if b >= 5.5:
            add(clap(), b)
        add(bass(root), b + 0.0 if pos == 3 else b)
    
    if b >= 2.0 and b + BEAT / 2 < 24.0:
        add(hat(), b + BEAT / 2)
    if b >= 18.0 and abs(b - 22.5) < 1e-6:
        add(hat(open_=True), b + BEAT / 2)


for b in t_beats:
    if b >= 5.5:
        bar = int(b // 4) % 4
        root, _ = BARS[bar]
        add(bass(root), b + BEAT / 2)


arp_times = np.arange(10.5, 20.0, BEAT / 2)
for i, at in enumerate(arp_times):
    bar = int(at // 4) % 4
    _, notes = BARS[bar]
    f = notes[i % 3] * (2 if (i // 3) % 2 else 1)
    add(pluck(f), at)
    add(pluck(f) * 0.5, at + 0.375)  


add(kick(), 24.0)
add(0.5 * lowpass(np.sin(2 * np.pi * 110.0 * np.arange(int(SR * 1.8)) / SR) * env_exp(int(SR * 1.8), 2.0), 0.2), 24.0)
add(pad([220.0, 261.63, 329.63, 493.88], 2.0), 24.0)


mix = np.tanh(mix * 1.2)
mix *= 10 ** (-6 / 20) / max(1e-9, np.abs(mix).max())
pcm = (mix * 32000).astype("<i2")

with wave.open(str(Path(__file__).resolve().parent.parent / "media" / "beat.wav"), "w") as w:
    w.setnchannels(1)
    w.setsampwidth(2)
    w.setframerate(SR)
    w.writeframes(pcm.tobytes())
print(f"beat.wav written: {DUR}s")
