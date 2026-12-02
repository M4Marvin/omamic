#pragma once

#include "public.h"
#include <math.h>

// 16384 mono 48 kHz f32 frames (~341 ms capacity).
#define OMAMIC_VAD_RING_CAPACITY 16384
#define OMAMIC_VAD_FADE_FRAMES   64
// 120 ms without a user-mode write triggers a clean fade to silence.
#define OMAMIC_VAD_STALE_100NS   (120LL * 10000LL)

typedef struct _OMAMIC_VAD_RING {
    KSPIN_LOCK Lock;
    float Samples[OMAMIC_VAD_RING_CAPACITY];
    ULONG ReadPos;
    ULONG WritePos;
    ULONG Count;
    UINT64 Overruns;
    UINT64 Underruns;
    LONG ActiveStreams;
    LONGLONG LastWriteQpc;
    float LastSample;
    BOOLEAN FadingOut;
    ULONG FadeRemaining;
} OMAMIC_VAD_RING, *POMAMIC_VAD_RING;

inline void OmamicRingInit(POMAMIC_VAD_RING Ring) {
    RtlZeroMemory(Ring, sizeof(*Ring));
    KeInitializeSpinLock(&Ring->Lock);
}

inline float OmamicSanitizeSample(float s) {
    // Reject NaN/Inf from malformed input so the WaveRT stream never emits static.
    if (!(s >= -1.0f && s <= 1.0f)) {
        if (s > 1.0f && s < 1e6f) {
            return 1.0f;
        }
        if (s < -1.0f && s > -1e6f) {
            return -1.0f;
        }
        return 0.0f;
    }
    return s;
}

inline void OmamicRingReset(POMAMIC_VAD_RING Ring) {
    KIRQL irql;
    KeAcquireSpinLock(&Ring->Lock, &irql);
    Ring->ReadPos = 0;
    Ring->WritePos = 0;
    Ring->Count = 0;
    if (Ring->LastSample != 0.0f) {
        Ring->FadingOut = TRUE;
        Ring->FadeRemaining = OMAMIC_VAD_FADE_FRAMES;
    }
    KeReleaseSpinLock(&Ring->Lock, irql);
}

inline void OmamicRingWriteMonoF32(POMAMIC_VAD_RING Ring, const float* Input, ULONG Frames) {
    if (Input == NULL || Frames == 0) {
        return;
    }

    KIRQL irql;
    LARGE_INTEGER now = KeQueryPerformanceCounter(NULL);
    KeAcquireSpinLock(&Ring->Lock, &irql);

    for (ULONG i = 0; i < Frames; ++i) {
        if (Ring->Count >= OMAMIC_VAD_RING_CAPACITY) {
            // Advance read cursor on overrun to keep latency bounded.
            Ring->ReadPos = (Ring->ReadPos + 1) % OMAMIC_VAD_RING_CAPACITY;
            Ring->Count--;
            Ring->Overruns++;
        }
        Ring->Samples[Ring->WritePos] = OmamicSanitizeSample(Input[i]);
        Ring->WritePos = (Ring->WritePos + 1) % OMAMIC_VAD_RING_CAPACITY;
        Ring->Count++;
    }
    Ring->LastWriteQpc = now.QuadPart;
    Ring->FadingOut = FALSE;
    Ring->FadeRemaining = 0;

    KeReleaseSpinLock(&Ring->Lock, irql);
}

inline void OmamicRingReadInterleavedF32(
    POMAMIC_VAD_RING Ring,
    float* Output,
    ULONG Frames,
    ULONG Channels
) {
    if (Output == NULL || Frames == 0 || (Channels != 1 && Channels != 2)) {
        return;
    }

    LARGE_INTEGER freq;
    LARGE_INTEGER now = KeQueryPerformanceCounter(&freq);
    LONGLONG staleTicks = (freq.QuadPart > 0) ? ((freq.QuadPart * 120) / 1000) : 0;

    KIRQL irql;
    KeAcquireSpinLock(&Ring->Lock, &irql);

    if (Ring->Count > 0 && staleTicks > 0 && Ring->LastWriteQpc > 0 &&
        (now.QuadPart - Ring->LastWriteQpc) > staleTicks) {
        // Stale residual audio from a dropped/paused phone: drain with anti-pop fade.
        Ring->ReadPos = 0;
        Ring->WritePos = 0;
        Ring->Count = 0;
        if (Ring->LastSample != 0.0f) {
            Ring->FadingOut = TRUE;
            Ring->FadeRemaining = OMAMIC_VAD_FADE_FRAMES;
        }
    }

    for (ULONG i = 0; i < Frames; ++i) {
        float sample = 0.0f;
        if (Ring->Count > 0) {
            sample = Ring->Samples[Ring->ReadPos];
            Ring->ReadPos = (Ring->ReadPos + 1) % OMAMIC_VAD_RING_CAPACITY;
            Ring->Count--;
            Ring->LastSample = sample;
        } else {
            if (Ring->FadingOut && Ring->FadeRemaining > 0) {
                float ratio = (float)Ring->FadeRemaining / (float)OMAMIC_VAD_FADE_FRAMES;
                sample = Ring->LastSample * ratio;
                Ring->FadeRemaining--;
                if (Ring->FadeRemaining == 0) {
                    Ring->FadingOut = FALSE;
                    Ring->LastSample = 0.0f;
                }
            } else if (Ring->LastSample != 0.0f) {
                Ring->FadingOut = TRUE;
                Ring->FadeRemaining = OMAMIC_VAD_FADE_FRAMES - 1;
                sample = Ring->LastSample * ((float)Ring->FadeRemaining / (float)OMAMIC_VAD_FADE_FRAMES);
            } else {
                Ring->Underruns++;
            }
        }

        if (Channels == 1) {
            Output[i] = sample;
        } else {
            Output[i * 2] = sample;
            Output[i * 2 + 1] = sample;
        }
    }

    KeReleaseSpinLock(&Ring->Lock, irql);
}

inline void OmamicRingGetStats(POMAMIC_VAD_RING Ring, POMAMIC_VAD_STATS Stats) {
    KIRQL irql;
    KeAcquireSpinLock(&Ring->Lock, &irql);
    Stats->QueuedFrames = Ring->Count;
    Stats->CapacityFrames = OMAMIC_VAD_RING_CAPACITY;
    Stats->OverrunFrames = Ring->Overruns;
    Stats->UnderrunFrames = Ring->Underruns;
    Stats->ActiveStreams = (UINT32)Ring->ActiveStreams;
    Stats->Reserved = 0;
    KeReleaseSpinLock(&Ring->Lock, irql);
}
