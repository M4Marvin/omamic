# `omamic-vad` — Virtual Microphone Kernel Driver

Minimal WaveRT WDM audio driver exposing a single capture endpoint:
- **Endpoint name:** `omamic Microphone`
- **Hardware ID:** `ROOT\omamic_vad`
- **Format:** 48 kHz, 32-bit IEEE float, 1–2 channels
- **Feed interface:** `GUID_OMAMIC_VAD_INTERFACE` (`{A8B7C2D1-4E5F-4A9B-8C1D-3E2F5A6B7C8D}`)

## Prerequisites
- Visual Studio 2022 Build Tools / Desktop C++
- Windows Driver Kit (WDK) 10 (`WindowsKernelModeDriver10.0`)

## Build & Package
```powershell
cd drivers\windows\omamic-vad
.\build.ps1 -Configuration Release -TestSign
```
Outputs in `drivers\windows\omamic-vad\dist\`:
- `omamic-vad.sys`
- `omamic-vad.inf`
- `omamic-vad.cat`
- `omamic-vad.pdb`
- `omamic-vad.cab` (for Microsoft Partner Center attestation signing)
