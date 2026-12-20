<#
.SYNOPSIS
    Builds omamic-x64.msi and omamic-setup-x64.exe using WiX Toolset v5.

.DESCRIPTION
    Reproducible build script for CI and local Windows machines.
    Installs pinned WiX v5 extensions globally, compiles Package.wxs into
    omamic-x64.msi, validates zero ICE errors, builds Bundle.wxs into
    omamic-setup-x64.exe, and prints SHA-256 hashes.

    VB-CABLE is NEVER bundled. The MSI and Burn bundle only invoke
    `omamic.exe internal setup-vbcable --snapshot-restore` at install time
    when opted in and VB-CABLE is absent.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,

    [Parameter(Mandatory = $true)]
    [string]$BinDir,

    [Parameter(Mandatory = $false)]
    [string]$ModelPath = "",

    [Parameter(Mandatory = $false)]
    [string]$OutDir = "dist",

    [Parameter(Mandatory = $false)]
    [string]$WixExtVersion = "5.0.2",

    [Parameter(Mandatory = $false)]
    [switch]$AllowMissingModel
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

# Normalize leading 'v' prefix (e.g. v0.7.0 -> 0.7.0)
$ProductVersion = $Version.TrimStart('v', 'V')
if ($ProductVersion -notmatch '^\d+\.\d+\.\d+(\.\d+)?$') {
    throw "Invalid numeric WiX ProductVersion '$ProductVersion' (expected M.m.p or M.m.p.b)."
}

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..\..\..")).Path
$BinDirResolved = (Resolve-Path $BinDir).Path
$IconPath = (Resolve-Path (Join-Path $RepoRoot "packaging\windows\omamic.ico")).Path
$LicenseRtfCandidate = Join-Path $ScriptDir "License.rtf"
if (-not (Test-Path $LicenseRtfCandidate)) {
    throw "Missing License.rtf in script directory: $LicenseRtfCandidate"
}
$LicenseRtfPath = (Resolve-Path $LicenseRtfCandidate).Path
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

if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}
$OutDirResolved = (Resolve-Path $OutDir).Path

# Verify WiX CLI is available
$WixVersionOutput = & wix --version
if ($LASTEXITCODE -ne 0) {
    throw "WiX CLI ('wix') failed or is not installed."
}
Write-Host "Using WiX Toolset: $WixVersionOutput"

# Match extension version to caller override or installed WiX major.minor.patch when available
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

$MsiPath = Join-Path $OutDirResolved "omamic-x64.msi"
$BundlePath = Join-Path $OutDirResolved "omamic-setup-x64.exe"
$PackageWxs = Join-Path $ScriptDir "Package.wxs"
$BundleWxs = Join-Path $ScriptDir "Bundle.wxs"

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
if ($MsiBuildOutput -match '\berror\s+ICE\d+') {
    throw "MSI ICE validation reported errors."
}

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

Write-Host ""
Write-Host "Artifacts built successfully:"
foreach ($Artifact in @($MsiPath, $BundlePath)) {
    $Hash = (Get-FileHash -Path $Artifact -Algorithm SHA256).Hash.ToLowerInvariant()
    $Item = Get-Item -Path $Artifact
    Write-Host ("  {0} ({1} bytes)  SHA256: {2}" -f $Item.Name, $Item.Length, $Hash)
}
