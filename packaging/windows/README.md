# Windows Packaging (`omamic`)

WiX Toolset v5 produces both the enterprise/silent MSI (`omamic-x64.msi`) and the interactive Burn bootstrapper (`omamic-setup-x64.exe`). The legacy Inno Setup script (`omamic.iss`) remains in this directory for reference during migration.

## Locked UpgradeCode GUIDs

> **NEVER change these GUIDs across releases.** Changing either GUID breaks in-place major upgrades and causes duplicate entries in Apps & Features.

| Artifact | File | `UpgradeCode` |
| --- | --- | --- |
| MSI (`omamic-x64.msi`) | `wix/Package.wxs` | `6F7B8F2C-9E3A-4B54-A82E-2D9D61E5F1A3` |
| Burn Bundle (`omamic-setup-x64.exe`) | `wix/Bundle.wxs` | `B2A4E891-3C17-4D62-9F05-8A1C7E4D3B20` |

## VB-CABLE Legal Compliance

**VB-CABLE is VB-Audio Donationware.** Never vendor, commit, mirror, redistribute, or embed any VB-CABLE installer, driver, `.sys`, `.inf`, `.cat`, or archive inside this repository, the MSI, or the Burn bundle.

- `Package.wxs` detects existing drivers via `HKLM\SYSTEM\CurrentControlSet\Services\VBAudioVACMME` and `VBAudioVACWDM`.
- When VB-CABLE is absent and opted in, the deferred elevated custom action executes:
  ```text
  omamic.exe internal setup-vbcable --snapshot-restore
  ```
  which downloads VB-CABLE at install time directly from VB-Audio's official URL.
- **Silent `/qn` behavior:** `INSTALL_VBCABLE` is unset by default so unattended `/qn` installs skip VB-CABLE unless the caller explicitly passes `INSTALL_VBCABLE=1`.
- **Interactive UI / Burn bundle behavior:** The interactive MSI UI defaults `INSTALL_VBCABLE=1`, and `Bundle.wxs` passes `INSTALL_VBCABLE=1` into the chained MSI so users get a single UAC elevation prompt.

## Installed Layout & Model Placement

`audio::voice::suppression::model_file` searches `%OMAMIC_DATA_DIR%`, `<exe_dir>\..\share\omamic`, and `<exe_dir>`. All binaries and assets install into `ProgramFiles64Folder\omamic\`:

- `omamic.exe`, `omamicw.exe`
- `DeepFilterNet3_onnx.tar.gz` (required for release builds; optional via `<?ifdef ModelPath?>` / `-AllowMissingModel` for smoke builds)
- `omamic.ico`, `omamic.png` (toast notification icon when present)
- `LICENSE`, `THIRD_PARTY_NOTICES`, `THIRD_PARTY_LICENSES.txt` (when present)

## Firewall Rules & ICE Validation

- Two declarative `WixToolset.Firewall.wixext` rules scoped to `omamic.exe`, `Profile="private"`, `Scope="localSubnet"`, `Action="allow"`, auto-removed on uninstall:
  - `omamic Wireless Audio (UDP 47165)`
  - `omamic Local Discovery (mDNS UDP 5353)`
- Per-user entries (Start Menu shortcut with `System.AppUserModel.ID = omamic` and optional `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` autostart) live in dedicated components with HKCU `RegistryValue` KeyPaths to pass `ICE38`, `ICE43`, and `ICE57` with zero ICE errors.
- `WixUI_InstallDir` uses WiX v5's built-in default license RTF unless a custom `WixUILicenseRtf` variable is added in the future.
- Running processes (`omamic.exe`, `omamicw.exe`) are closed gracefully via `util:CloseApplication` (Restart Manager).

## Local & CI Builds

Prerequisites on Windows (or `windows-latest` runner): .NET SDK and WiX Toolset v5 CLI (`dotnet tool install --global wix --version 5.0.2`).

```powershell
# Release build (requires DeepFilterNet3_onnx.tar.gz)
pwsh -File packaging\windows\wix\build-msi.ps1 `
  -Version 0.7.0 `
  -BinDir target\x86_64-pc-windows-msvc\dist `
  -ModelPath target\model\DeepFilterNet3_onnx.tar.gz `
  -OutDir dist

# Smoke build without the model archive
pwsh -File packaging\windows\wix\build-msi.ps1 `
  -Version 0.7.0 `
  -BinDir target\x86_64-pc-windows-msvc\dist `
  -OutDir dist `
  -AllowMissingModel
```

### Silent MSI & Bundle Switches

```powershell
# Silent MSI without VB-CABLE (used by WinGet / CI)
msiexec /i omamic-x64.msi /qn INSTALL_VBCABLE=0

# Silent MSI with VB-CABLE download at install time
msiexec /i omamic-x64.msi /qn INSTALL_VBCABLE=1

# Silent MSI without Run-at-Sign-in entry
msiexec /i omamic-x64.msi /qn AUTOSTART=0

# Silent Burn bundle
.\omamic-setup-x64.exe /quiet /norestart
```

## WinGet & Signing

- WinGet 1.6.0 manifests live in `packaging/windows/winget/`. Update `ProductCode` and `InstallerSha256` placeholders with release hashes before submitting a PR to `microsoft/winget-pkgs`.
- See [docs/RELEASE_SIGNING.md](../../docs/RELEASE_SIGNING.md) for Authenticode code signing setup.
