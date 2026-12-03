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
$msbuildOut = & $msbuild $proj "/p:Configuration=$Configuration" "/p:Platform=x64" "/m" 2>&1
$msbuildOk = ($LASTEXITCODE -eq 0)

$binDir = Join-Path $PSScriptRoot "x64\$Configuration\omamic-vad"
if (-not (Test-Path $binDir)) {
    $binDir = Join-Path $PSScriptRoot "x64\$Configuration"
}

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

if (-not $msbuildOk) {
    if ($msbuildOut -match "MSB8020") {
        Write-Host "MSBuild WDK toolset not registered (VS BuildTools); falling back to direct WDK cl/link..."
        $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
        $vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1
        if (-not $vsPath) { throw "MSVC x64 tools not found." }
        $vcVer = Get-ChildItem "$vsPath\VC\Tools\MSVC" | Sort-Object Name -Descending | Select-Object -First 1 -ExpandProperty Name
        $vcBin = "$vsPath\VC\Tools\MSVC\$vcVer\bin\Hostx64\x64"
        $kitVer = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\Include" |
            Where-Object { Test-Path (Join-Path $_.FullName "km\portcls.h") } |
            Sort-Object Name -Descending | Select-Object -First 1 -ExpandProperty Name
        if (-not $kitVer) { throw "WDK km headers not found under Windows Kits\10\Include." }
        $kitInc = "${env:ProgramFiles(x86)}\Windows Kits\10\Include\$kitVer"
        $kitLib = "${env:ProgramFiles(x86)}\Windows Kits\10\Lib\$kitVer"
        $objDir = Join-Path $PSScriptRoot "x64\$Configuration\obj"
        New-Item -ItemType Directory -Force -Path $objDir | Out-Null
        $clFlags = @(
            "/c", "/kernel", "/Gz", "/W4", "/WX-", $(if ($Configuration -eq "Debug") { "/Od" } else { "/O2" }),
            "/Oi", "/GS", "/Zc:wchar_t", "/Zc:inline", "/EHs-c-", "/GR-",
            "/D_WIN64", "/D_AMD64_", "/DAMD64", "/DNTDDI_VERSION=0x0A00000C", "/D_WIN32_WINNT=0x0A00", "/DWINVER=0x0A00",
            "/I$kitInc\km", "/I$kitInc\km\crt", "/I$kitInc\shared", "/I$vsPath\VC\Tools\MSVC\$vcVer\include",
            "/Fo$objDir\"
        )
        & "$vcBin\cl.exe" @clFlags (Join-Path $PSScriptRoot "adapter.cpp") (Join-Path $PSScriptRoot "mintopo.cpp") (Join-Path $PSScriptRoot "minwavert.cpp")
        if ($LASTEXITCODE -ne 0) { throw "cl.exe failed with exit code $LASTEXITCODE" }
        $linkFlags = @(
            "/DRIVER", "/SUBSYSTEM:NATIVE", "/ENTRY:DriverEntry", "/NODEFAULTLIB", "/OPT:REF", "/OPT:ICF", "/DEBUG",
            "/PDB:$(Join-Path $OutputDir 'omamic-vad.pdb')",
            "/OUT:$(Join-Path $OutputDir 'omamic-vad.sys')",
            "/LIBPATH:$kitLib\km\x64",
            "portcls.lib", "stdunk.lib", "ksguid.lib", "ntstrsafe.lib", "ntoskrnl.lib", "hal.lib", "BufferOverflowFastFailK.lib",
            (Join-Path $objDir "adapter.obj"), (Join-Path $objDir "mintopo.obj"), (Join-Path $objDir "minwavert.obj")
        )
        & "$vcBin\link.exe" @linkFlags
        if ($LASTEXITCODE -ne 0) { throw "link.exe failed with exit code $LASTEXITCODE" }
    } else {
        $msbuildOut | Write-Host
        throw "MSBuild failed"
    }
}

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
