# docs/refactor-plan.md §1.3: the per-phase on-device acceptance probe.
# Read-only diagnostics; the mic ON/OFF taps stay operator-driven (coordinates
# are device-specific) — pass them with -Taps x,y when the layout is known.
param(
    [string]$Package = 'audio.omamic',
    [int]$ChurnSeconds = 5,
    # Optional mic-toggle taps, as x,y strings, e.g. -Taps 540,1200 540,1200
    [string[]]$Taps = @()
)

$ErrorActionPreference = 'Stop'

# adb is not always on PATH; the SDK's copy is authoritative.
$sdk = $env:ANDROID_HOME
if (-not $sdk) { $sdk = Join-Path $env:LOCALAPPDATA 'Android\Sdk' }
$adb = Join-Path $sdk 'platform-tools\adb.exe'
if (-not (Test-Path $adb)) { throw "adb not found at $adb" }

Write-Host '== device status =='
android status

Write-Host '== screenshot =='
android shot

foreach ($tap in $Taps) {
    $x, $y = $tap.Split(',')
    Write-Host "== tap $x,$y =="
    android tap $x $y
    Start-Sleep -Milliseconds 800
}

Write-Host '== logcat (omamic + OmamicDebug) =='
& $adb logcat -d -s omamic:D OmamicDebug:V | Select-Object -Last 200

# The churn counter: max concurrent generic Thread-N names over the window.
# Flat across minutes is the Phase 2 acceptance; climbing means the callback
# churn is back.
Write-Host "== thread churn (max Thread-N over $ChurnSeconds s) =="
$appPid = & $adb shell pidof -s $Package
if (-not $appPid) {
    Write-Warning "no process for $Package - start the app first"
    exit 1
}
$max = 0
$deadline = (Get-Date).AddSeconds($ChurnSeconds)
while ((Get-Date) -lt $deadline) {
    $threads = (& $adb shell ps -T -p $appPid | Select-String -Pattern 'Thread-\d+').Count
    if ($threads -gt $max) { $max = $threads }
    Start-Sleep -Milliseconds 500
}
Write-Host "churn: $max"

Write-Host '== services =='
& $adb shell dumpsys activity services -p $Package