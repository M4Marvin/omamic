<#
.SYNOPSIS
    Builds omamic-x64.msi and/or omamic-setup-x64.exe using WiX Toolset v5.

.DESCRIPTION
    Reproducible build script for CI and local Windows machines.
    Installs pinned WiX v5 extensions globally, compiles Package.wxs into
    omamic-x64.msi, runs explicit `wix msi validate`, builds Bundle.wxs into
    omamic-setup-x64.exe, and prints SHA-256 hashes.

    Release signing splits the build:
      1. build-msi.ps1 -Version X -BinDir DIR -MsiOnly
      2. sign omamic-x64.msi
      3. build-msi.ps1 -BundleOnly -MsiPath SIGNED_MSI
      4. sign omamic-setup-x64.exe

    VB-CABLE is NEVER bundled. The MSI and Burn bundle only invoke
    `omamic.exe internal setup-vbcable --snapshot-restore` at install time
    when explicitly opted in and VB-CABLE is absent.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $false)]
    [string]$Version = "",

    [Parameter(Mandatory = $false)]
    [string]$BinDir = "",

    [Parameter(Mandatory = $false)]
    [string]$ModelPath = "",

    [Parameter(Mandatory = $false)]
    [string]$OutDir = "dist",

    [Parameter(Mandatory = $false)]
    [string]$WixExtVersion = "5.0.2",

    [Parameter(Mandatory = $false)]
    [switch]$AllowMissingModel,

    [Parameter(Mandatory = $false)]
    [switch]$MsiOnly,

    [Parameter(Mandatory = $false)]
    [switch]$BundleOnly,

    [Parameter(Mandatory = $false)]
    [string]$MsiPath = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

if ($MsiOnly -and $BundleOnly) {
    throw "-MsiOnly and -BundleOnly are mutually exclusive."
}
$BuildMsi = -not $BundleOnly
$BuildBundle = -not $MsiOnly

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..\..\..")).Path
if ([string]::IsNullOrWhiteSpace($Version)) {
    $CargoToml = Join-Path $RepoRoot "Cargo.toml"
    $VersionLine = Select-String -Path $CargoToml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if ($null -eq $VersionLine) {
        throw "Could not derive version from $CargoToml; pass -Version explicitly."
    }
    $Version = $VersionLine.Matches[0].Groups[1].Value
}

# Normalize leading 'v' prefix (e.g. v0.9.0 -> 0.9.0)
$ProductVersion = $Version.TrimStart('v', 'V')
if ($ProductVersion -notmatch '^\d+\.\d+\.\d+(\.\d+)?$') {
    throw "Invalid numeric WiX ProductVersion '$ProductVersion' (expected M.m.p or M.m.p.b)."
}

$IconPath = (Resolve-Path (Join-Path $RepoRoot "packaging\windows\omamic.ico")).Path
$LicenseRtfCandidate = Join-Path $ScriptDir "License.rtf"
if (-not (Test-Path $LicenseRtfCandidate)) {
    throw "Missing License.rtf in script directory: $LicenseRtfCandidate"
}
$LicenseRtfPath = (Resolve-Path $LicenseRtfCandidate).Path

if ($BuildMsi) {
    if ([string]::IsNullOrWhiteSpace($BinDir)) {
        $BinDir = Join-Path $RepoRoot 'target\release'
    }
    $BinDirResolved = (Resolve-Path $BinDir).Path
    foreach ($RootAsset in @("LICENSE", "THIRD_PARTY_NOTICES")) {
        $AssetPath = Join-Path $RepoRoot $RootAsset
        if (-not (Test-Path $AssetPath)) {
            throw "Missing required asset in RepoRoot: $AssetPath"
        }
    }
    if (-not (Test-Path (Join-Path $BinDirResolved "omamic.exe"))) {
        throw "Missing omamic.exe in BinDir: $BinDirResolved"
    }
    if (-not (Test-Path (Join-Path $BinDirResolved "omamicw.exe"))) {
        throw "Missing omamicw.exe in BinDir: $BinDirResolved"
    }

    if ([string]::IsNullOrWhiteSpace($ModelPath)) {
        $DefaultModel = Join-Path $RepoRoot "target\model\DeepFilterNet3_onnx.tar.gz"
        if (Test-Path $DefaultModel) {
            $ModelPath = $DefaultModel
        }
    }
    if ([string]::IsNullOrWhiteSpace($ModelPath)) {
        if (-not $AllowMissingModel) {
            throw "DeepFilterNet3_onnx.tar.gz is required for release MSI builds. Pass -ModelPath or -AllowMissingModel for smoke builds."
        }
        Write-Warning "Building MSI without DeepFilterNet3_onnx.tar.gz (-AllowMissingModel specified)."
    } else {
        $ModelPath = (Resolve-Path $ModelPath).Path
    }
}

if ($BuildBundle -and [string]::IsNullOrWhiteSpace($MsiPath)) {
    throw "-MsiPath is required when building the Burn bundle."
}
if (-not [string]::IsNullOrWhiteSpace($MsiPath)) {
    if (-not (Test-Path $MsiPath)) {
        throw "MSI not found: $MsiPath"
    }
    $MsiPath = (Resolve-Path $MsiPath).Path
}

if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}
$OutDirResolved = (Resolve-Path $OutDir).Path

if ($BuildMsi -and [string]::IsNullOrWhiteSpace($MsiPath)) {
    $MsiPath = Join-Path $OutDirResolved "omamic-x64.msi"
}
$BundlePath = Join-Path $OutDirResolved "omamic-setup-x64.exe"
$PackageWxs = Join-Path $ScriptDir "Package.wxs"
$BundleWxs = Join-Path $ScriptDir "Bundle.wxs"

# Verify WiX CLI is available
$WixVersionOutput = & wix --version
if ($LASTEXITCODE -ne 0) {
    throw "WiX CLI ('wix') failed or is not installed."
}
Write-Host "Using WiX Toolset: $WixVersionOutput"

$Extensions = @(
    "WixToolset.Firewall.wixext/$WixExtVersion",
    "WixToolset.Util.wixext/$WixExtVersion",
    "WixToolset.UI.wixext/$WixExtVersion",
    "WixToolset.BootstrapperApplications.wixext/$WixExtVersion"
)

foreach ($Ext in $Extensions) {
    Write-Host "Ensuring WiX extension: $Ext"
    & wix extension add -g $Ext
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to add WiX extension '$Ext' (exit code $LASTEXITCODE)."
    }
}

$BuiltArtifacts = @()

if ($BuildMsi) {
    $MsiArgs = @(
        "build",
        $PackageWxs,
        "-arch", "x64",
        "-b", $ScriptDir,
        "-ext", "WixToolset.Firewall.wixext",
        "-ext", "WixToolset.Util.wixext",
        "-ext", "WixToolset.UI.wixext",
        "-d", "ProductVersion=$ProductVersion",
        "-d", "BinDir=$BinDirResolved",
        "-d", "IconPath=$IconPath",
        "-d", "LicenseRtfPath=$LicenseRtfPath",
        "-d", "RepoRoot=$RepoRoot",
        "-o", $MsiPath
    )

    $IconPngPath = Join-Path $RepoRoot "fastlane\metadata\android\en-US\images\icon.png"
    if (Test-Path $IconPngPath) {
        $MsiArgs += @("-d", "IconPngPath=$IconPngPath")
    }

    $ThirdPartyLicensesPath = Join-Path $RepoRoot "licenses\desktop.txt"
    if (Test-Path $ThirdPartyLicensesPath) {
        $MsiArgs += @("-d", "ThirdPartyLicensesPath=$ThirdPartyLicensesPath")
    }

    if (-not [string]::IsNullOrWhiteSpace($ModelPath)) {
        $MsiArgs += @("-d", "ModelPath=$ModelPath")
    }

    Write-Host "Building MSI: $MsiPath"
    $MsiBuildOutput = & wix @MsiArgs 2>&1
    $MsiExit = $LASTEXITCODE
    $MsiBuildOutput | ForEach-Object { Write-Host $_ }
    if ($MsiExit -ne 0) {
        throw "WiX MSI build failed with exit code $MsiExit."
    }
    if (($MsiBuildOutput | Out-String) -match '(?im)^\s*error\b') {
        throw "WiX MSI build reported errors."
    }

    Write-Host "Validating MSI: wix msi validate $MsiPath"
    $ValidateOutput = & wix msi validate $MsiPath `
        -ext WixToolset.Firewall.wixext `
        -ext WixToolset.Util.wixext `
        -ext WixToolset.UI.wixext 2>&1
    $ValidateExit = $LASTEXITCODE
    $ValidateOutput | ForEach-Object { Write-Host $_ }
    if ($ValidateExit -ne 0) {
        throw "wix msi validate failed with exit code $ValidateExit."
    }
    if (($ValidateOutput | Out-String) -match '(?im)^\s*error\b' -or ($ValidateOutput | Out-String) -match '\bICE\d+\b.*\berror\b') {
        throw "wix msi validate reported ICE errors."
    }
    $BuiltArtifacts += $MsiPath
}

if ($BuildBundle) {
    $BundleArgs = @(
        "build",
        $BundleWxs,
        "-arch", "x64",
        "-b", $ScriptDir,
        "-ext", "WixToolset.BootstrapperApplications.wixext",
        "-ext", "WixToolset.Util.wixext",
        "-d", "ProductVersion=$ProductVersion",
        "-d", "IconPath=$IconPath",
        "-d", "MsiPath=$MsiPath",
        "-o", $BundlePath
    )

    Write-Host "Building Burn bundle: $BundlePath"
    $BundleBuildOutput = & wix @BundleArgs 2>&1
    $BundleExit = $LASTEXITCODE
    $BundleBuildOutput | ForEach-Object { Write-Host $_ }
    if ($BundleExit -ne 0) {
        throw "WiX Burn bundle build failed with exit code $BundleExit."
    }
    $BuiltArtifacts += $BundlePath
}

Write-Host ""
Write-Host "Artifacts built successfully:"
foreach ($Artifact in $BuiltArtifacts) {
    $Hash = (Get-FileHash -Path $Artifact -Algorithm SHA256).Hash.ToLowerInvariant()
    $Item = Get-Item -Path $Artifact
    Write-Host ("  {0} ({1} bytes)  SHA256: {2}" -f $Item.Name, $Item.Length, $Hash)
}
