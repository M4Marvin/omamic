#pragma once

#ifdef _KERNEL_MODE
#include <ntddk.h>
#include <windef.h>
#include <devioctl.h>
#else
#include <windows.h>
#include <winioctl.h>
#endif

// {A8B7C2D1-4E5F-4A9B-8C1D-3E2F5A6B7C8D}
// Device interface exposed by omamic-vad.sys for unprivileged user-mode PCM feed.
DEFINE_GUID(
    GUID_OMAMIC_VAD_INTERFACE,
    0xa8b7c2d1, 0x4e5f, 0x4a9b, 0x8c, 0x1d, 0x3e, 0x2f, 0x5a, 0x6b, 0x7c, 0x8d
);

#define OMAMIC_VAD_HARDWARE_ID_W   L"ROOT\\omamic_vad"
#define OMAMIC_VAD_FRIENDLY_NAME_W L"omamic Microphone"
#define OMAMIC_VAD_SAMPLE_RATE     48000
#define OMAMIC_VAD_BITS_PER_SAMPLE 32

#define FILE_DEVICE_OMAMIC_VAD     0x8471

// Input: array of 48 kHz mono IEEE 754 float (f32) samples.
#define IOCTL_OMAMIC_VAD_WRITE_PCM \
    CTL_CODE(FILE_DEVICE_OMAMIC_VAD, 0x801, METHOD_BUFFERED, FILE_WRITE_DATA)

// Resets the kernel ring buffer cleanly (zeroes queued frames with anti-pop fade).
#define IOCTL_OMAMIC_VAD_RESET \
    CTL_CODE(FILE_DEVICE_OMAMIC_VAD, 0x802, METHOD_NEITHER, FILE_WRITE_DATA)

// Output: OMAMIC_VAD_STATS.
#define IOCTL_OMAMIC_VAD_GET_STATS \
    CTL_CODE(FILE_DEVICE_OMAMIC_VAD, 0x803, METHOD_BUFFERED, FILE_READ_DATA)

typedef struct _OMAMIC_VAD_STATS {
    UINT32 QueuedFrames;
    UINT32 CapacityFrames;
    UINT64 OverrunFrames;
    UINT64 UnderrunFrames;
    UINT32 ActiveStreams;
    UINT32 Reserved;
} OMAMIC_VAD_STATS, *POMAMIC_VAD_STATS;
