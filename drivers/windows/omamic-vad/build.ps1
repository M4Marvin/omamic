param(
    [ValidateSet("Release", "Debug")]
    [string]$Configuration = "Release",
    [switch]$TestSign,
    [string]$OutputDir = "$PSScriptRoot\dist"
)

$ErrorActionPreference = "Stop"

function Find-MSBuild {
    $cmd = Get-Command msbuild.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $found = & $vswhere -latest -products * -requires Microsoft.Component.MSBuild -find "MSBuild\**\Bin\MSBuild.exe" | Select-Object -First 1
        if ($found) { return $found }
    }
    throw "MSBuild.exe not found. Install Visual Studio 2022 + Windows Driver Kit (WDK)."
}

$msbuild = Find-MSBuild
$proj = Join-Path $PSScriptRoot "omamic-vad.vcxproj"

Write-Host "Building omamic-vad ($Configuration|x64)..."
& $msbuild $proj "/p:Configuration=$Configuration" "/p:Platform=x64" "/m"
if ($LASTEXITCODE -ne 0) { throw "MSBuild failed with exit code $LASTEXITCODE" }

$binDir = Join-Path $PSScriptRoot "x64\$Configuration\omamic-vad"
if (-not (Test-Path $binDir)) {
    $binDir = Join-Path $PSScriptRoot "x64\$Configuration"
}

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
foreach ($ext in @("sys", "inf", "cat", "pdb")) {
    $src = Join-Path $binDir "omamic-vad.$ext"
    if (Test-Path $src) {
        Copy-Item $src (Join-Path $OutputDir "omamic-vad.$ext") -Force
    }
}
if (-not (Test-Path (Join-Path $OutputDir "omamic-vad.inf"))) {
    Copy-Item (Join-Path $PSScriptRoot "omamic-vad.inf") (Join-Path $OutputDir "omamic-vad.inf") -Force
}

if (-not (Test-Path (Join-Path $OutputDir "omamic-vad.cat"))) {
    $inf2cat = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter "inf2cat.exe" -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty FullName
    if ($inf2cat) {
        & $inf2cat "/driver:$OutputDir" "/os:10_x64"
        if ($LASTEXITCODE -ne 0) { throw "inf2cat failed with exit code $LASTEXITCODE" }
    }
}

if ($TestSign) {
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter "signtool.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } |
        Select-Object -First 1 -ExpandProperty FullName
    if (-not $signtool) { throw "signtool.exe not found in Windows SDK." }

    $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq "CN=omamic Test Driver" } | Select-Object -First 1
    if (-not $cert) {
        $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject "CN=omamic Test Driver" -CertStoreLocation "Cert:\CurrentUser\My"
    }
    foreach ($file in @("omamic-vad.sys", "omamic-vad.cat")) {
        $target = Join-Path $OutputDir $file
        if (Test-Path $target) {
            & $signtool sign /fd SHA256 /s My /sha1 $cert.Thumbprint $target
            if ($LASTEXITCODE -ne 0) { throw "signtool failed for $target" }
        }
    }
}

Push-Location $PSScriptRoot
try {
    makecab.exe /f omamic-vad.ddf | Out-Null
} finally {
    Pop-Location
}

Write-Host "Packaged omamic-vad artifacts in $OutputDir"
