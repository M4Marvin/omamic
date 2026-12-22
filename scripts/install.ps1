<#
.SYNOPSIS
    Installs omamic on Windows via the signed/verified MSI with optional VB-CABLE setup.

.DESCRIPTION
    Production installer compatible with both Windows PowerShell 5.1 and PowerShell 7+.
    Performs at most ONE UAC elevation prompt (including when invoked via irm ... | iex),
    downloads omamic-x64.msi and SHA256SUMS (or uses -LocalMsi / -Sha256Sums), strictly
    verifies SHA-256 BEFORE invoking msiexec.exe, installs silently with INSTALL_VBCABLE=0,
    and then checks VB-CABLE separately.

    Legal notice: VB-CABLE is VB-Audio Donationware (https://vb-audio.com/Cable/) and is
    NEVER bundled, mirrored, or embedded by omamic. When VB-CABLE is missing and not
    skipped, this script downloads the official unmodified driver package directly from
    VB-Audio at install time, snapshots your default audio devices beforehand, and
    restores them immediately afterward so your speakers are never hijacked.

.EXAMPLE
    .\scripts\install.ps1

.EXAMPLE
    .\scripts\install.ps1 -LocalMsi .\dist\omamic-x64.msi -Sha256Sums .\dist\SHA256SUMS -Yes

.EXAMPLE
    .\scripts\install.ps1 -Uninstall
#>
[Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSAvoidUsingWriteHost',
    '',
    Justification = 'Interactive CLI installer renders ANSI console UI directly to the host terminal.'
)]
[CmdletBinding()]
param(
    [string]$Version = 'latest',
    [switch]$SkipVBCable,
    [switch]$NoReboot,
    [switch]$RebootNow,
    [switch]$NoAnim,
    [switch]$Quiet,
    [switch]$Yes,
    [switch]$DryRun,
    [string]$LocalMsi = '',
    [string]$Sha256Sums = '',
    [switch]$Uninstall,
    [switch]$RemoveVBCable,
    [switch]$Purge,
    [switch]$ElevatedChild,
    [string]$OriginalUserProfile = '',
    [string]$OriginalLocalAppData = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$script:Cfg = @{
    Version              = $Version
    SkipVBCable          = $SkipVBCable.IsPresent
    NoReboot             = $NoReboot.IsPresent
    RebootNow            = $RebootNow.IsPresent
    NoAnim               = $NoAnim.IsPresent
    Quiet                = $Quiet.IsPresent
    Yes                  = $Yes.IsPresent
    DryRun               = $DryRun.IsPresent
    LocalMsi             = $LocalMsi
    Sha256Sums           = $Sha256Sums
    Uninstall            = $Uninstall.IsPresent
    RemoveVBCable        = $RemoveVBCable.IsPresent
    Purge                = $Purge.IsPresent
    ElevatedChild        = $ElevatedChild.IsPresent
    OriginalUserProfile  = $OriginalUserProfile
    OriginalLocalAppData = $OriginalLocalAppData
}

# Capture script text at top-level so self-elevation works even when invoked via irm ... | iex.
$script:SelfScriptText = $null
try {
    if ($MyInvocation.MyCommand -and $MyInvocation.MyCommand.PSObject.Properties['ScriptBlock'] -and $MyInvocation.MyCommand.ScriptBlock) {
        $script:SelfScriptText = $MyInvocation.MyCommand.ScriptBlock.ToString()
    }
} catch {
    $script:SelfScriptText = $null
}

# Constants locked to packaging/windows/wix/Package.wxs and packaging/windows/README.md
$script:GitHubRepo = 'M4Marvin/omamic'
$script:MsiFileName = 'omamic-x64.msi'
$script:UpgradeCode = '{6F7B8F2C-9E3A-4B54-A82E-2D9D61E5F1A3}'
$script:FirewallRuleAudio = 'omamic Wireless Audio (UDP 47165)'
$script:FirewallRuleMdns = 'omamic Local Discovery (mDNS UDP 5353)'
$script:VbCablePageUrl = 'https://vb-audio.com/Cable/'
$script:VbCableDefaultZipUrl = 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip'
$script:VbCablePackSha256 = 'bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90'
$script:VbCableSignerSubjectMarkers = @('BUREL VINCENT', 'Entrepreneur individuel')
$script:VbCableSetupTimeoutMs = 90000
$script:Esc = [char]27

# Runtime UI and cleanup state
$script:ColorMode = 'plain'
$script:UseAnim = $false
$script:UseUnicode = $false
$script:CursorHidden = $false
$script:HeaderLines = 0
$script:TempDir = ''
$script:ElevationScriptDir = ''
$script:RebootRequired = $false
$script:ExitCode = 0

function Initialize-TlsProtocol {
    try {
        $protocols = [Net.SecurityProtocolType]::Tls12
        if ([Enum]::GetNames([Net.SecurityProtocolType]) -contains 'Tls13') {
            $protocols = $protocols -bor [Net.SecurityProtocolType]::Tls13
        }
        [Net.ServicePointManager]::SecurityProtocol = $protocols
    } catch {
        # Runtime enforces TLS defaults via OS SChannel policy
        $null = $_
    }
}

function Initialize-UiMode {
    $forcePlain = $false
    if ($script:Cfg.NoAnim -or $script:Cfg.Quiet -or $script:Cfg.Yes) {
        $forcePlain = $true
    }
    if (-not [string]::IsNullOrEmpty($env:NO_COLOR)) {
        $forcePlain = $true
    }
    if ($env:CI -eq 'true') {
        $forcePlain = $true
    }
    if ($env:TERM -eq 'dumb') {
        $forcePlain = $true
    }
    try {
        if ([Console]::IsOutputRedirected) {
            $forcePlain = $true
        }
    } catch {
        $forcePlain = $true
    }

    if ($forcePlain) {
        $script:ColorMode = 'plain'
        $script:UseAnim = $false
        $script:UseUnicode = $false
        return
    }

    $hasTrueColor = $false
    if (-not [string]::IsNullOrEmpty($env:WT_SESSION)) {
        $hasTrueColor = $true
    } elseif ($env:COLORTERM -eq 'truecolor' -or $env:COLORTERM -eq '24bit') {
        $hasTrueColor = $true
    }

    if ($hasTrueColor) {
        $script:ColorMode = 'truecolor'
    } else {
        $script:ColorMode = 'ansi16'
    }
    $script:UseAnim = $true

    try {
        if ([Console]::OutputEncoding.CodePage -eq 65001 -or -not [string]::IsNullOrEmpty($env:WT_SESSION)) {
            $script:UseUnicode = $true
        }
    } catch {
        $script:UseUnicode = $false
    }
}

function Get-ColorCode {
    param([string]$Role)
    if ($script:ColorMode -eq 'plain') {
        return ''
    }
    if ($script:ColorMode -eq 'truecolor') {
        switch ($Role) {
            'jade'    { return "$($script:Esc)[38;2;80;148;117m" }
            'bright'  { return "$($script:Esc)[38;2;128;191;146m" }
            'teal'    { return "$($script:Esc)[38;2;129;184;168m" }
            'fg'      { return "$($script:Esc)[38;2;193;196;151m" }
            'muted'   { return "$($script:Esc)[38;2;109;127;116m" }
            'border'  { return "$($script:Esc)[38;2;56;65;52m" }
            'warn'    { return "$($script:Esc)[38;2;229;199;54m" }
            'danger'  { return "$($script:Esc)[38;2;220;161;158m" }
            'bold'    { return "$($script:Esc)[1m" }
            'reset'   { return "$($script:Esc)[0m" }
            default   { return '' }
        }
    }
    switch ($Role) {
        'jade'    { return "$($script:Esc)[32m" }
        'bright'  { return "$($script:Esc)[92m" }
        'teal'    { return "$($script:Esc)[96m" }
        'fg'      { return "$($script:Esc)[37m" }
        'muted'   { return "$($script:Esc)[90m" }
        'border'  { return "$($script:Esc)[90m" }
        'warn'    { return "$($script:Esc)[93m" }
        'danger'  { return "$($script:Esc)[91m" }
        'bold'    { return "$($script:Esc)[1m" }
        'reset'   { return "$($script:Esc)[0m" }
        default   { return '' }
    }
}

function Format-Colored {
    param(
        [string]$Text,
        [string]$Role
    )
    if ($script:ColorMode -eq 'plain') {
        return $Text
    }
    return "$(Get-ColorCode -Role $Role)$Text$(Get-ColorCode -Role 'reset')"
}

function Get-GlyphSet {
    if ($script:UseUnicode) {
        return @{
            H    = [string][char]0x2500
            V    = [string][char]0x2502
            TL   = [string][char]0x256D
            TR   = [string][char]0x256E
            BL   = [string][char]0x2570
            BR   = [string][char]0x256F
            Flow = [string][char]0x2501
            R    = [string][char]0x25B8
            Dot  = [string][char]0x25CF
            Ring = [string][char]0x25CB
            Ok   = [string][char]0x2713
            Err  = [string][char]0x2717
        }
    }
    return @{
        H    = '-'
        V    = '|'
        TL   = '+'
        TR   = '+'
        BL   = '+'
        BR   = '+'
        Flow = '='
        R    = '>'
        Dot  = '*'
        Ring = 'o'
        Ok   = '+'
        Err  = 'x'
    }
}

function Show-BridgeHeader {
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
        'PSAvoidUsingWriteHost',
        '',
        Justification = 'Interactive CLI installer renders ANSI console UI directly to the host terminal.'
    )]
    param(
        [string]$PhaseText,
        [string]$MicState = 'IDLE',
        [string]$SpkState = 'IDLE',
        [int]$Frame = 0
    )
    if ($script:Cfg.Quiet) {
        return
    }
    $g = Get-GlyphSet
    $pulse = $g.Dot
    if (($Frame % 2) -eq 1) {
        $pulse = $g.Ring
    }
    $lineWidth = 62
    $rule = $g.H * $lineWidth

    $micColor = 'muted'
    if ($MicState -eq 'ACTIVE') { $micColor = 'bright' }
    elseif ($MicState -eq 'WARN') { $micColor = 'warn' }

    $spkColor = 'muted'
    if ($SpkState -eq 'ACTIVE') { $spkColor = 'teal' }
    elseif ($SpkState -eq 'WARN') { $spkColor = 'warn' }

    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add((Format-Colored -Text "$($g.TL)$rule$($g.TR)" -Role 'border'))
    $titleInner = "  omamic Windows Installer  $pulse  osaka-jade"
    $padTitle = $lineWidth - $titleInner.Length
    if ($padTitle -lt 0) { $padTitle = 0 }
    $lines.Add(
        "$(Format-Colored -Text $g.V -Role 'border')" +
        "$(Format-Colored -Text '  omamic Windows Installer  ' -Role 'bold')" +
        "$(Format-Colored -Text $pulse -Role 'bright')" +
        "$(Format-Colored -Text '  osaka-jade' -Role 'muted')" +
        (' ' * $padTitle) +
        "$(Format-Colored -Text $g.V -Role 'border')"
    )
    $bridgeRaw = "  [PHONE] $($g.Flow)$($g.Flow) MIC $($g.Flow)$($g.R) [omamic] $($g.Flow)$($g.Flow) SPK $($g.Flow)$($g.R) [WINDOWS]"
    $padBridge = $lineWidth - $bridgeRaw.Length
    if ($padBridge -lt 0) { $padBridge = 0 }
    $lines.Add(
        "$(Format-Colored -Text $g.V -Role 'border')" +
        "$(Format-Colored -Text '  [PHONE] ' -Role 'fg')" +
        "$(Format-Colored -Text "$($g.Flow)$($g.Flow) MIC $($g.Flow)$($g.R)" -Role $micColor)" +
        "$(Format-Colored -Text ' [omamic] ' -Role 'jade')" +
        "$(Format-Colored -Text "$($g.Flow)$($g.Flow) SPK $($g.Flow)$($g.R)" -Role $spkColor)" +
        "$(Format-Colored -Text ' [WINDOWS]' -Role 'fg')" +
        (' ' * $padBridge) +
        "$(Format-Colored -Text $g.V -Role 'border')"
    )
    $phaseClean = $PhaseText
    if ($phaseClean.Length -gt ($lineWidth - 4)) {
        $phaseClean = $phaseClean.Substring(0, $lineWidth - 7) + '...'
    }
    $padPhase = $lineWidth - 2 - $phaseClean.Length
    if ($padPhase -lt 0) { $padPhase = 0 }
    $lines.Add(
        "$(Format-Colored -Text $g.V -Role 'border')" +
        "  $(Format-Colored -Text $phaseClean -Role 'teal')" +
        (' ' * $padPhase) +
        "$(Format-Colored -Text $g.V -Role 'border')"
    )
    $lines.Add((Format-Colored -Text "$($g.BL)$rule$($g.BR)" -Role 'border'))

    if ($script:UseAnim) {
        if (-not $script:CursorHidden) {
            [Console]::Write("$($script:Esc)[?25l")
            $script:CursorHidden = $true
        }
        if ($script:HeaderLines -gt 0) {
            [Console]::Write("$($script:Esc)[$($script:HeaderLines)A$($script:Esc)[0G")
        }
        foreach ($line in $lines) {
            [Console]::Write("$($script:Esc)[2K$line`n")
        }
        $script:HeaderLines = $lines.Count
    } else {
        foreach ($line in $lines) {
            Write-Host $line
        }
    }
}

function Write-StatusLine {
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
        'PSAvoidUsingWriteHost',
        '',
        Justification = 'Interactive CLI installer renders ANSI console UI directly to the host terminal.'
    )]
    param(
        [string]$Kind,
        [string]$Message
    )
    if ($script:Cfg.Quiet -and $Kind -ne 'error' -and $Kind -ne 'warn') {
        return
    }
    $g = Get-GlyphSet
    switch ($Kind) {
        'ok'   { $badge = Format-Colored -Text "[$($g.Ok)]" -Role 'bright' }
        'skip' { $badge = Format-Colored -Text "[--]" -Role 'muted' }
        'warn' { $badge = Format-Colored -Text "[!]" -Role 'warn' }
        'error' { $badge = Format-Colored -Text "[$($g.Err)]" -Role 'danger' }
        default { $badge = Format-Colored -Text "[..]" -Role 'teal' }
    }
    if ($script:UseAnim) {
        # Persist status lines cleanly below the header without erasing prior output.
        $script:HeaderLines = 0
    }
    Write-Host "  $badge $Message"
}

function Show-BorderedNotice {
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
        'PSAvoidUsingWriteHost',
        '',
        Justification = 'Interactive CLI installer renders ANSI console UI directly to the host terminal.'
    )]
    param(
        [string]$Title,
        [string[]]$BodyLines,
        [string]$BorderRole = 'warn'
    )
    $g = Get-GlyphSet
    $width = 66
    $rule = $g.H * $width
    Write-Host ''
    Write-Host (Format-Colored -Text "$($g.TL)$rule$($g.TR)" -Role $BorderRole)
    $titlePad = $width - 2 - $Title.Length
    if ($titlePad -lt 0) { $titlePad = 0 }
    Write-Host (
        "$(Format-Colored -Text $g.V -Role $BorderRole) " +
        "$(Format-Colored -Text $Title -Role 'bold')" +
        (' ' * $titlePad) +
        " $(Format-Colored -Text $g.V -Role $BorderRole)"
    )
    Write-Host (Format-Colored -Text "$($g.V)$(' ' * $width)$($g.V)" -Role $BorderRole)
    foreach ($line in $BodyLines) {
        $text = $line
        if ($text.Length -gt ($width - 2)) {
            $text = $text.Substring(0, $width - 5) + '...'
        }
        $pad = $width - 2 - $text.Length
        if ($pad -lt 0) { $pad = 0 }
        Write-Host (
            "$(Format-Colored -Text $g.V -Role $BorderRole) " +
            "$(Format-Colored -Text $text -Role 'fg')" +
            (' ' * $pad) +
            " $(Format-Colored -Text $g.V -Role $BorderRole)"
        )
    }
    Write-Host (Format-Colored -Text "$($g.BL)$rule$($g.BR)" -Role $BorderRole)
}

function Test-IsAdministrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Format-WindowsArgument {
    param([string]$Value)
    if ($Value.Length -eq 0) {
        return '""'
    }
    if ($Value -notmatch '[\s"]') {
        return $Value
    }
    $sb = New-Object System.Text.StringBuilder
    $null = $sb.Append('"')
    $backslashes = 0
    for ($i = 0; $i -lt $Value.Length; $i++) {
        $ch = $Value[$i]
        if ($ch -eq '\') {
            $backslashes++
        } elseif ($ch -eq '"') {
            $null = $sb.Append('\', ($backslashes * 2) + 1)
            $null = $sb.Append('"')
            $backslashes = 0
        } else {
            if ($backslashes -gt 0) {
                $null = $sb.Append('\', $backslashes)
                $backslashes = 0
            }
            $null = $sb.Append($ch)
        }
    }
    if ($backslashes -gt 0) {
        $null = $sb.Append('\', $backslashes * 2)
    }
    $null = $sb.Append('"')
    return $sb.ToString()
}

function New-SecureTempDirectory {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param([string]$Prefix = 'omamic-install')
    $root = [IO.Path]::GetTempPath()
    $name = "$Prefix-$([Guid]::NewGuid().ToString('N'))"
    $dir = Join-Path $root $name
    if (-not $PSCmdlet.ShouldProcess($dir, 'Create secure temporary directory')) {
        return $dir
    }
    $null = New-Item -ItemType Directory -Path $dir -Force
    try {
        $currentUser = [Security.Principal.WindowsIdentity]::GetCurrent().User
        if ($currentUser) {
            $acl = New-Object System.Security.AccessControl.DirectorySecurity
            $acl.SetAccessRuleProtection($true, $false)
            $inherit = [System.Security.AccessControl.InheritanceFlags]'ContainerInherit,ObjectInherit'
            $prop = [System.Security.AccessControl.PropagationFlags]::None
            $rights = [System.Security.AccessControl.FileSystemRights]::FullControl
            $allow = [System.Security.AccessControl.AccessControlType]::Allow

            $acl.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($currentUser, $rights, $inherit, $prop, $allow)))
            $systemSid = New-Object System.Security.Principal.SecurityIdentifier([System.Security.Principal.WellKnownSidType]::LocalSystemSid, $null)
            $adminSid = New-Object System.Security.Principal.SecurityIdentifier([System.Security.Principal.WellKnownSidType]::BuiltinAdministratorsSid, $null)
            $acl.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($systemSid, $rights, $inherit, $prop, $allow)))
            $acl.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($adminSid, $rights, $inherit, $prop, $allow)))
            Set-Acl -LiteralPath $dir -AclObject $acl
        }
    } catch {
        # Best-effort ACL tightening; continue if filesystem does not support NTFS ACLs
        $null = $_
    }
    return $dir
}

function Remove-TempDirectorySafe {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param([string]$Path)
    if ([string]::IsNullOrWhiteSpace($Path)) {
        return
    }
    if (-not $PSCmdlet.ShouldProcess($Path, 'Remove temporary directory')) {
        return
    }
    try {
        if (Test-Path -LiteralPath $Path) {
            Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction SilentlyContinue
        }
    } catch {
        $null = $_
    }
}

function Get-HostPowerShellPath {
    try {
        $procPath = (Get-Process -Id $PID).Path
        if (-not [string]::IsNullOrWhiteSpace($procPath) -and (Test-Path -LiteralPath $procPath)) {
            return $procPath
        }
    } catch {
        $null = $_
    }
    if ($PSVersionTable.PSVersion.Major -ge 7) {
        $pwshCmd = Get-Command -Name 'pwsh.exe' -ErrorAction SilentlyContinue
        if ($pwshCmd) {
            return $pwshCmd.Source
        }
    }
    return (Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe')
}

function Invoke-BridgePulse {
    param(
        [string]$PhaseText,
        [string]$MicState = 'IDLE',
        [string]$SpkState = 'IDLE',
        [int]$StartFrame = 0
    )
    if ($script:UseAnim) {
        for ($step = 0; $step -lt 3; $step++) {
            Show-BridgeHeader -PhaseText $PhaseText -MicState $MicState -SpkState $SpkState -Frame ($StartFrame + $step)
            Start-Sleep -Milliseconds 60
        }
    } else {
        Show-BridgeHeader -PhaseText $PhaseText -MicState $MicState -SpkState $SpkState -Frame $StartFrame
    }
}

function Invoke-SelfElevation {
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
        'PSAvoidUsingWriteHost',
        '',
        Justification = 'Interactive CLI installer renders ANSI console UI directly to the host terminal.'
    )]
    param([string]$ActionLabel = 'install omamic and set up VB-CABLE')

    if ($script:Cfg.ElevatedChild) {
        throw 'Elevated child process is still not running as Administrator. Aborting to prevent repeated UAC prompts.'
    }

    if (-not $script:Cfg.Quiet) {
        Write-Host "omamic needs ONE Administrator prompt to $ActionLabel."
    }

    $scriptPath = $PSCommandPath
    if ([string]::IsNullOrWhiteSpace($scriptPath)) {
        if ([string]::IsNullOrWhiteSpace($script:SelfScriptText)) {
            throw 'Unable to determine script content for elevation. Download install.ps1 and run it directly.'
        }
        $script:ElevationScriptDir = New-SecureTempDirectory -Prefix 'omamic-elevate'
        $scriptPath = Join-Path $script:ElevationScriptDir 'install.ps1'
        Set-Content -LiteralPath $scriptPath -Value $script:SelfScriptText -Encoding UTF8
    }

    $resolvedUserProfile = $script:Cfg.OriginalUserProfile
    if ([string]::IsNullOrWhiteSpace($resolvedUserProfile)) {
        $resolvedUserProfile = $env:USERPROFILE
    }
    $resolvedLocalAppData = $script:Cfg.OriginalLocalAppData
    if ([string]::IsNullOrWhiteSpace($resolvedLocalAppData)) {
        $resolvedLocalAppData = $env:LOCALAPPDATA
    }

    $argList = New-Object System.Collections.Generic.List[string]
    $argList.Add('-NoProfile')
    $argList.Add('-ExecutionPolicy')
    $argList.Add('Bypass')
    $argList.Add('-File')
    $argList.Add((Format-WindowsArgument -Value $scriptPath))
    $argList.Add('-ElevatedChild')
    $argList.Add('-Version')
    $argList.Add((Format-WindowsArgument -Value $script:Cfg.Version))

    if (-not [string]::IsNullOrWhiteSpace($resolvedUserProfile)) {
        $argList.Add('-OriginalUserProfile')
        $argList.Add((Format-WindowsArgument -Value $resolvedUserProfile))
    }
    if (-not [string]::IsNullOrWhiteSpace($resolvedLocalAppData)) {
        $argList.Add('-OriginalLocalAppData')
        $argList.Add((Format-WindowsArgument -Value $resolvedLocalAppData))
    }
    if (-not [string]::IsNullOrWhiteSpace($script:Cfg.LocalMsi)) {
        $msiFull = $script:Cfg.LocalMsi
        try { $msiFull = (Resolve-Path -LiteralPath $script:Cfg.LocalMsi).Path } catch { $null = $_ }
        $argList.Add('-LocalMsi')
        $argList.Add((Format-WindowsArgument -Value $msiFull))
    }
    if (-not [string]::IsNullOrWhiteSpace($script:Cfg.Sha256Sums)) {
        $sumsFull = $script:Cfg.Sha256Sums
        try { $sumsFull = (Resolve-Path -LiteralPath $script:Cfg.Sha256Sums).Path } catch { $null = $_ }
        $argList.Add('-Sha256Sums')
        $argList.Add((Format-WindowsArgument -Value $sumsFull))
    }
    if ($script:Cfg.SkipVBCable)   { $argList.Add('-SkipVBCable') }
    if ($script:Cfg.NoReboot)      { $argList.Add('-NoReboot') }
    if ($script:Cfg.RebootNow)     { $argList.Add('-RebootNow') }
    if ($script:Cfg.NoAnim)        { $argList.Add('-NoAnim') }
    if ($script:Cfg.Quiet)         { $argList.Add('-Quiet') }
    if ($script:Cfg.Yes)           { $argList.Add('-Yes') }
    if ($script:Cfg.Uninstall)     { $argList.Add('-Uninstall') }
    if ($script:Cfg.RemoveVBCable) { $argList.Add('-RemoveVBCable') }
    if ($script:Cfg.Purge)         { $argList.Add('-Purge') }

    $exePath = Get-HostPowerShellPath
    $argString = $argList.ToArray() -join ' '

    try {
        $child = Start-Process -FilePath $exePath -ArgumentList $argString -Verb RunAs -PassThru -Wait
        if ($null -eq $child) {
            return 1
        }
        try { $null = $child.Handle } catch { $null = $_ }
        return $child.ExitCode
    } catch [System.ComponentModel.Win32Exception] {
        if ($_.Exception.NativeErrorCode -eq 1223) {
            Write-StatusLine -Kind 'error' -Message 'Administrator prompt was canceled. No changes were made.'
            return 1
        }
        throw
    }
}

function Get-InstallDirectory {
    $progFiles = [Environment]::GetEnvironmentVariable('ProgramW6432')
    if ([string]::IsNullOrWhiteSpace($progFiles)) {
        $progFiles = $env:ProgramFiles
    }
    if ([string]::IsNullOrWhiteSpace($progFiles)) {
        $progFiles = 'C:\Program Files'
    }
    return (Join-Path $progFiles 'omamic')
}

function Update-ProcessPath {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param()
    if (-not $PSCmdlet.ShouldProcess('Env:Path', 'Refresh process PATH from Machine and User environment')) {
        return
    }
    $machinePath = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $parts = New-Object System.Collections.Generic.List[string]
    if (-not [string]::IsNullOrWhiteSpace($machinePath)) { $parts.Add($machinePath) }
    if (-not [string]::IsNullOrWhiteSpace($userPath)) { $parts.Add($userPath) }
    if ($parts.Count -gt 0) {
        $env:Path = ($parts.ToArray() -join ';')
    }
}

function Resolve-ReleaseTag {
    param([string]$RequestedVersion)
    if ($RequestedVersion -ne 'latest' -and -not [string]::IsNullOrWhiteSpace($RequestedVersion)) {
        $normalized = $RequestedVersion.Trim()
        if ($normalized -notmatch '^v?\d+\.\d+\.\d+(-[0-9A-Za-z.\-]+)?$') {
            throw "Invalid -Version value '$RequestedVersion'. Expected 'latest' or semantic version such as '0.9.0' or 'v0.9.0'."
        }
        if ($normalized -notlike 'v*') {
            $normalized = "v$normalized"
        }
        return $normalized
    }

    $latestUrl = "https://github.com/$($script:GitHubRepo)/releases/latest"
    try {
        $req = [Net.HttpWebRequest]::Create($latestUrl)
        $req.Method = 'HEAD'
        $req.AllowAutoRedirect = $false
        $req.UserAgent = 'omamic-installer'
        $req.Timeout = 15000
        $resp = $req.GetResponse()
        try {
            $location = $resp.Headers['Location']
            if (-not [string]::IsNullOrWhiteSpace($location) -and $location -match '/releases/tag/([^/?#]+)$') {
                return $Matches[1]
            }
        } finally {
            $resp.Close()
        }
    } catch [Net.WebException] {
        $webResp = $_.Exception.Response
        if ($null -ne $webResp) {
            try {
                $location = $webResp.Headers['Location']
                if (-not [string]::IsNullOrWhiteSpace($location) -and $location -match '/releases/tag/([^/?#]+)$') {
                    return $Matches[1]
                }
            } finally {
                $webResp.Close()
            }
        }
    }

    $apiUrl = "https://api.github.com/repos/$($script:GitHubRepo)/releases/latest"
    $release = Invoke-RestMethod -Uri $apiUrl -Headers @{ 'User-Agent' = 'omamic-installer' } -TimeoutSec 15
    if ($release -and $release.PSObject.Properties['tag_name'] -and -not [string]::IsNullOrWhiteSpace($release.tag_name)) {
        return $release.tag_name
    }
    throw "Could not resolve the latest release tag for $($script:GitHubRepo)."
}

function Test-Sha256FromSumsFile {
    param(
        [string]$FilePath,
        [string]$SumsPath,
        [string]$ExpectedFileName
    )
    if (-not (Test-Path -LiteralPath $FilePath)) {
        throw "Installer artifact not found: $FilePath"
    }
    if (-not (Test-Path -LiteralPath $SumsPath)) {
        throw "SHA256SUMS file not found: $SumsPath"
    }

    $expectedHash = $null
    $lines = Get-Content -LiteralPath $SumsPath
    foreach ($rawLine in $lines) {
        $line = $rawLine.Trim()
        if ([string]::IsNullOrWhiteSpace($line) -or $line.StartsWith('#')) {
            continue
        }
        if ($line -match '^([0-9a-fA-F]{64})\s+\*?(.+)$') {
            $hashCandidate = $Matches[1].ToLowerInvariant()
            $nameCandidate = $Matches[2].Trim()
            $leafCandidate = Split-Path -Path $nameCandidate -Leaf
            if ($leafCandidate -ieq $ExpectedFileName) {
                $expectedHash = $hashCandidate
                break
            }
        }
    }

    if ([string]::IsNullOrWhiteSpace($expectedHash)) {
        throw "No SHA-256 entry for '$ExpectedFileName' found in '$SumsPath'. Aborting before installation."
    }

    $actualHash = (Get-FileHash -LiteralPath $FilePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "SHA-256 checksum mismatch for '$ExpectedFileName'! Expected: $expectedHash  Actual: $actualHash. Aborting before msiexec."
    }
    return $actualHash
}

function Get-VerifiedMsiPayload {
    param([Parameter(Mandatory = $true)][string]$WorkDir)
    $msiPath = ''
    $sumsPath = ''
    $expectedAssetName = $script:MsiFileName
    if (-not [string]::IsNullOrWhiteSpace($script:Cfg.LocalMsi)) {
        $msiPath = (Resolve-Path -LiteralPath $script:Cfg.LocalMsi).Path
        $expectedAssetName = Split-Path -Path $msiPath -Leaf
        if (-not [string]::IsNullOrWhiteSpace($script:Cfg.Sha256Sums)) {
            $sumsPath = (Resolve-Path -LiteralPath $script:Cfg.Sha256Sums).Path
        } else {
            $adjacentSums = Join-Path (Split-Path -Parent $msiPath) 'SHA256SUMS'
            if (Test-Path -LiteralPath $adjacentSums) {
                $sumsPath = $adjacentSums
            } else {
                throw 'Passing -LocalMsi requires -Sha256Sums (or an adjacent SHA256SUMS file) for strict SHA-256 verification.'
            }
        }
        Write-StatusLine -Kind 'info' -Message "Using local MSI: $msiPath"
    } else {
        $tag = Resolve-ReleaseTag -RequestedVersion $script:Cfg.Version
        $baseUrl = "https://github.com/$($script:GitHubRepo)/releases/download/$tag"
        $msiPath = Join-Path $WorkDir $script:MsiFileName
        $sumsPath = Join-Path $WorkDir 'SHA256SUMS'
        Write-StatusLine -Kind 'info' -Message "Downloading omamic $tag from GitHub Releases..."
        Invoke-WebRequest -Uri "$baseUrl/$($script:MsiFileName)" -OutFile $msiPath -UseBasicParsing -TimeoutSec 120
        Invoke-WebRequest -Uri "$baseUrl/SHA256SUMS" -OutFile $sumsPath -UseBasicParsing -TimeoutSec 30
    }
    $verifiedHash = Test-Sha256FromSumsFile -FilePath $msiPath -SumsPath $sumsPath -ExpectedFileName $expectedAssetName
    Write-StatusLine -Kind 'ok' -Message "SHA-256 verified ($($verifiedHash.Substring(0, 12))...)"
    return @{
        MsiPath   = $msiPath
        SumsPath  = $sumsPath
        Hash      = $verifiedHash
    }
}

function Test-VBCableInstalled {
    $services = @(
        'HKLM:\SYSTEM\CurrentControlSet\Services\VBAudioVACMME',
        'HKLM:\SYSTEM\CurrentControlSet\Services\VBAudioVACWDM'
    )
    foreach ($svc in $services) {
        if (Test-Path -LiteralPath $svc) {
            return $true
        }
    }
    try {
        $pnpMatches = Get-CimInstance -ClassName Win32_PnPEntity -Filter "Name LIKE '%VB-Audio Virtual Cable%'" -ErrorAction SilentlyContinue
        if ($pnpMatches) {
            return $true
        }
    } catch {
        $null = $_
    }
    return $false
}

function Get-OfficialVbCableZipUrl {
    param([string]$Html)
    if ([string]::IsNullOrWhiteSpace($Html)) {
        return $null
    }
    $pattern = 'href\s*=\s*(?:"([^"]+)"|''([^'']+)''|([^\s>]+))'
    $regexMatches = [regex]::Matches($Html, $pattern, [System.Text.RegularExpressions.RegexOptions]::IgnoreCase)
    foreach ($m in $regexMatches) {
        $raw = ''
        if ($m.Groups[1].Success) { $raw = $m.Groups[1].Value }
        elseif ($m.Groups[2].Success) { $raw = $m.Groups[2].Value }
        elseif ($m.Groups[3].Success) { $raw = $m.Groups[3].Value }
        $candidate = $raw.Trim()
        $normalized = $null
        if ($candidate.StartsWith('https://download.vb-audio.com/', [System.StringComparison]::OrdinalIgnoreCase)) {
            $normalized = $candidate
        } elseif ($candidate.StartsWith('/Download_CABLE/', [System.StringComparison]::OrdinalIgnoreCase)) {
            $normalized = "https://download.vb-audio.com$candidate"
        } elseif ($candidate.StartsWith('Download_CABLE/', [System.StringComparison]::OrdinalIgnoreCase)) {
            $normalized = "https://download.vb-audio.com/$candidate"
        } else {
            continue
        }
        $lower = $normalized.ToLowerInvariant()
        if ($lower.StartsWith('https://download.vb-audio.com/download_cable/') -and
            $lower.Contains('vbcable_driver_pack') -and
            $lower.EndsWith('.zip') -and
            (-not $normalized.Contains('..'))) {
            return $normalized
        }
    }
    return $null
}

function Test-ZipArchiveIntegrity {
    param([string]$ZipPath)
    if (-not (Test-Path -LiteralPath $ZipPath)) {
        return $false
    }
    $item = Get-Item -LiteralPath $ZipPath
    if ($item.Length -lt 22) {
        return $false
    }
    $stream = [IO.File]::OpenRead($ZipPath)
    try {
        $magic = New-Object byte[] 4
        $read = $stream.Read($magic, 0, 4)
        if ($read -ne 4 -or $magic[0] -ne 0x50 -or $magic[1] -ne 0x4B -or $magic[2] -ne 0x03 -or $magic[3] -ne 0x04) {
            return $false
        }
    } finally {
        $stream.Close()
    }

    try {
        Add-Type -AssemblyName System.IO.Compression.FileSystem -ErrorAction Stop
        $archive = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
        try {
            if ($archive.Entries.Count -eq 0) {
                return $false
            }
            foreach ($entry in $archive.Entries) {
                $entryPath = $entry.FullName.Replace('\', '/')
                if ($entryPath.StartsWith('/') -or $entryPath -match '^[A-Za-z]:' -or $entryPath.Contains('../') -or $entryPath -eq '..') {
                    return $false
                }
            }
        } finally {
            $archive.Dispose()
        }
    } catch {
        return $false
    }
    return $true
}

function Confirm-VbCableTrusted {
    param(
        [Parameter(Mandatory = $true)][string]$ZipPath,
        [Parameter(Mandatory = $true)][string]$SetupExe
    )
    $actualHash = (Get-FileHash -LiteralPath $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $script:VbCablePackSha256) {
        throw "Downloaded VB-CABLE archive SHA-256 mismatch (got $actualHash, expected $($script:VbCablePackSha256)); refusing to extract or execute. Download manually from $($script:VbCablePageUrl)"
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $SetupExe
    if ($signature.Status -ne 'Valid') {
        throw "VBCABLE_Setup_x64.exe Authenticode status is '$($signature.Status)' (expected Valid); refusing to execute. Download manually from $($script:VbCablePageUrl)"
    }
    $subject = ''
    if ($null -ne $signature.SignerCertificate) {
        $subject = [string]$signature.SignerCertificate.Subject
    }
    foreach ($marker in $script:VbCableSignerSubjectMarkers) {
        if ($subject.IndexOf($marker, [System.StringComparison]::OrdinalIgnoreCase) -lt 0) {
            throw "VBCABLE_Setup_x64.exe signer '$subject' is not VB-Audio (expected BUREL VINCENT Entrepreneur individuel); refusing to execute. Download manually from $($script:VbCablePageUrl)"
        }
    }
    Write-StatusLine -Kind 'ok' -Message "Verified VB-CABLE archive SHA-256 and Authenticode signer ($subject)"
}

function Find-VbCableSetupExe {
    param([string]$ExtractDir)
    $direct = Join-Path $ExtractDir 'VBCABLE_Setup_x64.exe'
    if (Test-Path -LiteralPath $direct) {
        return $direct
    }
    $children = Get-ChildItem -LiteralPath $ExtractDir -Directory -ErrorAction SilentlyContinue
    foreach ($dir in $children) {
        $nested = Join-Path $dir.FullName 'VBCABLE_Setup_x64.exe'
        if (Test-Path -LiteralPath $nested) {
            return $nested
        }
    }
    return $null
}

function Show-VbCableManualGuidance {
    Show-BorderedNotice -Title 'Manual VB-CABLE setup recommended' -BorderRole 'warn' -BodyLines @(
        'Could not reach VB-Audio to download VB-CABLE automatically.',
        'omamic itself is installed and ready to pair.',
        "Download VB-CABLE (Donationware): $($script:VbCablePageUrl)",
        'Extract the zip, run VBCABLE_Setup_x64.exe as Administrator,',
        'restart Windows once, then run: omamic doctor'
    )
}

function Install-VbCableSmart {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param(
        [string]$OmamicExe,
        [string]$WorkDir
    )
    if (Test-VBCableInstalled) {
        Write-StatusLine -Kind 'skip' -Message 'VB-CABLE already installed (skipped download & reboot)'
        return
    }
    if ($script:Cfg.SkipVBCable) {
        Write-StatusLine -Kind 'skip' -Message 'VB-CABLE installation skipped (-SkipVBCable)'
        return
    }
    if (-not $PSCmdlet.ShouldProcess('VB-CABLE', 'Download and install VB-CABLE virtual audio driver')) {
        return
    }

    Write-StatusLine -Kind 'info' -Message "Downloading VB-CABLE Virtual Audio Device (Donationware by VB-Audio Software - $($script:VbCablePageUrl))"

    $snapshotPath = Join-Path $WorkDir 'audio-before.json'
    $snapshotCreated = $false
    if (-not [string]::IsNullOrWhiteSpace($OmamicExe) -and (Test-Path -LiteralPath $OmamicExe)) {
        try {
            & $OmamicExe 'internal' 'audio-snapshot' '--out' $snapshotPath | Out-Null
            if ($LASTEXITCODE -eq 0 -and (Test-Path -LiteralPath $snapshotPath)) {
                $snapshotCreated = $true
                Write-StatusLine -Kind 'ok' -Message 'Snapshotted default Windows audio devices'
            } else {
                Write-StatusLine -Kind 'warn' -Message 'Could not snapshot audio defaults; continuing carefully'
            }
        } catch {
            Write-StatusLine -Kind 'warn' -Message 'Could not snapshot audio defaults; continuing carefully'
        }
    }

    $zipPath = Join-Path $WorkDir 'VBCABLE_Driver_Pack.zip'
    $downloaded = $false
    try {
        Invoke-WebRequest -Uri $script:VbCableDefaultZipUrl -OutFile $zipPath -UseBasicParsing -TimeoutSec 45
        $downloaded = $true
    } catch {
        Write-StatusLine -Kind 'warn' -Message "Default VB-CABLE URL unavailable; checking $($script:VbCablePageUrl) for an updated pack..."
        try {
            $pageResp = Invoke-WebRequest -Uri $script:VbCablePageUrl -UseBasicParsing -TimeoutSec 20
            $fallbackUrl = Get-OfficialVbCableZipUrl -Html $pageResp.Content
            if (-not [string]::IsNullOrWhiteSpace($fallbackUrl)) {
                Invoke-WebRequest -Uri $fallbackUrl -OutFile $zipPath -UseBasicParsing -TimeoutSec 45
                $downloaded = $true
            }
        } catch {
            $downloaded = $false
        }
    }

    if (-not $downloaded) {
        Write-StatusLine -Kind 'warn' -Message 'VB-CABLE download failed (unreachable or updated URL)'
        Show-VbCableManualGuidance
        return
    }

    $downloadedHash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($downloadedHash -ne $script:VbCablePackSha256) {
        throw "VB-CABLE archive SHA-256 mismatch (got $downloadedHash, expected $($script:VbCablePackSha256)); refusing to extract or execute. Download manually from $($script:VbCablePageUrl)"
    }

    if (-not (Test-ZipArchiveIntegrity -ZipPath $zipPath)) {
        throw "Downloaded VB-CABLE archive failed integrity verification; refusing to extract or execute. Download manually from $($script:VbCablePageUrl)"
    }

    $extractDir = Join-Path $WorkDir 'vbcable'
    $null = New-Item -ItemType Directory -Path $extractDir -Force
    try {
        Expand-Archive -LiteralPath $zipPath -DestinationPath $extractDir -Force
    } catch {
        Write-StatusLine -Kind 'warn' -Message 'Failed to extract VB-CABLE archive'
        Show-VbCableManualGuidance
        return
    }

    $setupExe = Find-VbCableSetupExe -ExtractDir $extractDir
    if ([string]::IsNullOrWhiteSpace($setupExe)) {
        Write-StatusLine -Kind 'warn' -Message 'VBCABLE_Setup_x64.exe not found inside extracted archive'
        Show-VbCableManualGuidance
        return
    }

    Confirm-VbCableTrusted -ZipPath $zipPath -SetupExe $setupExe

    $setupExit = $null
    $timedOut = $false
    try {
        $setupDir = Split-Path -Parent $setupExe
        $proc = Start-Process -FilePath $setupExe -ArgumentList '-i -h' -WorkingDirectory $setupDir -PassThru
        # Touch Handle immediately so ExitCode is populated on Windows PowerShell 5.1.
        try { $null = $proc.Handle } catch { $null = $_ }
        if (-not $proc.WaitForExit($script:VbCableSetupTimeoutMs)) {
            $timedOut = $true
            try { $proc.Kill() } catch { $null = $_ }
        } else {
            $setupExit = $proc.ExitCode
        }
    } finally {
        # Always restore prior default audio endpoints so user speakers are never hijacked.
        if ($snapshotCreated) {
            try {
                & $OmamicExe 'internal' 'audio-restore' '--in' $snapshotPath | Out-Null
                if ($LASTEXITCODE -eq 0) {
                    Write-StatusLine -Kind 'ok' -Message 'Restored default Windows speakers/headphones'
                } else {
                    Write-StatusLine -Kind 'warn' -Message 'audio-restore reported a warning; run omamic doctor to verify default speakers'
                }
            } catch {
                Write-StatusLine -Kind 'warn' -Message 'audio-restore failed; run omamic doctor to verify default speakers'
            }
        }
    }

    if ($timedOut) {
        Write-StatusLine -Kind 'warn' -Message 'VBCABLE_Setup_x64.exe timed out after 90 seconds'
        Show-VbCableManualGuidance
        return
    }

    if ($setupExit -eq 0 -or $setupExit -eq 3010) {
        $script:RebootRequired = $true
        Write-StatusLine -Kind 'ok' -Message 'VB-CABLE installed (one Windows restart activates the virtual microphone)'
    } else {
        Write-StatusLine -Kind 'warn' -Message "VBCABLE_Setup_x64.exe exited with code $setupExit"
        Show-VbCableManualGuidance
    }
}

function Invoke-EmbeddedUninstall {
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
        'PSAvoidUsingWriteHost',
        '',
        Justification = 'Interactive CLI installer renders ANSI console UI directly to the host terminal.'
    )]
    param()
    # Fallback when install.ps1 -Uninstall is invoked standalone (e.g. via irm ... | iex)
    if (-not [string]::IsNullOrWhiteSpace($PSCommandPath)) {
        $sibling = Join-Path (Split-Path -Parent $PSCommandPath) 'uninstall.ps1'
        if (Test-Path -LiteralPath $sibling) {
            $uninstallArgs = @{}
            if ($script:Cfg.RemoveVBCable) { $uninstallArgs['RemoveVBCable'] = $true }
            if ($script:Cfg.Purge)         { $uninstallArgs['Purge'] = $true }
            if ($script:Cfg.NoReboot)      { $uninstallArgs['NoReboot'] = $true }
            if ($script:Cfg.RebootNow)     { $uninstallArgs['RebootNow'] = $true }
            if ($script:Cfg.NoAnim)        { $uninstallArgs['NoAnim'] = $true }
            if ($script:Cfg.Quiet)         { $uninstallArgs['Quiet'] = $true }
            if ($script:Cfg.Yes)           { $uninstallArgs['Yes'] = $true }
            if ($script:Cfg.DryRun)        { $uninstallArgs['DryRun'] = $true }
            if ($script:Cfg.ElevatedChild) { $uninstallArgs['ElevatedChild'] = $true }
            if (-not [string]::IsNullOrWhiteSpace($script:Cfg.OriginalUserProfile)) {
                $uninstallArgs['OriginalUserProfile'] = $script:Cfg.OriginalUserProfile
            }
            if (-not [string]::IsNullOrWhiteSpace($script:Cfg.OriginalLocalAppData)) {
                $uninstallArgs['OriginalLocalAppData'] = $script:Cfg.OriginalLocalAppData
            }
            $global:LASTEXITCODE = 0
            & $sibling @uninstallArgs
            if ($global:LASTEXITCODE -is [int]) {
                return $global:LASTEXITCODE
            }
            return 0
        }
    }

    if (-not $script:Cfg.DryRun -and -not (Test-IsAdministrator)) {
        return (Invoke-SelfElevation -ActionLabel 'uninstall omamic')
    }

    if ($script:Cfg.DryRun) {
        Write-Host '[DryRun] Would stop omamic.exe and omamicw.exe'
        Write-Host '[DryRun] Would locate omamic MSI ProductCode and run msiexec.exe /x <ProductCode> /qn /norestart'
        if ($script:Cfg.RemoveVBCable) { Write-Host '[DryRun] Would look up VB-CABLE uninstaller (-RemoveVBCable)' }
        if ($script:Cfg.Purge) { Write-Host '[DryRun] Would delete omamic data under APPDATA/LOCALAPPDATA (-Purge)' }
        return 0
    }

    foreach ($procName in @('omamicw', 'omamic')) {
        Get-Process -Name $procName -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    }
    $uninstallRoots = @(
        'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
    )
    $productCode = $null
    foreach ($root in $uninstallRoots) {
        $entry = Get-ItemProperty -Path $root -ErrorAction SilentlyContinue | Where-Object {
            $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'omamic'
        } | Select-Object -First 1
        if ($entry -and $entry.PSChildName -match '^\{[0-9A-Fa-f\-]{36}\}$') {
            $productCode = $entry.PSChildName
            break
        }
    }
    if ($productCode) {
        $proc = Start-Process -FilePath 'msiexec.exe' -ArgumentList "/x $productCode /qn /norestart" -PassThru -Wait
        try { $null = $proc.Handle } catch { $null = $_ }
        if ($proc.ExitCode -ne 0 -and $proc.ExitCode -ne 3010 -and $proc.ExitCode -ne 1605) {
            throw "msiexec uninstall failed with exit code $($proc.ExitCode)."
        }
        Write-StatusLine -Kind 'ok' -Message "Removed omamic ($productCode)"
    } else {
        Write-StatusLine -Kind 'skip' -Message 'omamic MSI installation not found'
    }

    if ($script:Cfg.Purge) {
        $targetProfile = $script:Cfg.OriginalUserProfile
        if ([string]::IsNullOrWhiteSpace($targetProfile)) { $targetProfile = $env:USERPROFILE }
        $targetLocal = $script:Cfg.OriginalLocalAppData
        if ([string]::IsNullOrWhiteSpace($targetLocal)) { $targetLocal = $env:LOCALAPPDATA }
        $pathsToRemove = @()
        if (-not [string]::IsNullOrWhiteSpace($targetProfile)) {
            $pathsToRemove += (Join-Path $targetProfile 'AppData\Roaming\omamic')
        }
        if (-not [string]::IsNullOrWhiteSpace($targetLocal)) {
            $pathsToRemove += (Join-Path $targetLocal 'omamic')
        }
        foreach ($p in $pathsToRemove) {
            if (Test-Path -LiteralPath $p) {
                Remove-Item -LiteralPath $p -Recurse -Force -ErrorAction SilentlyContinue
                Write-StatusLine -Kind 'ok' -Message "Removed $p"
            }
        }
    } else {
        Write-StatusLine -Kind 'skip' -Message 'Preserved paired keys and config (pass -Purge to delete)'
    }

    if ($script:Cfg.RemoveVBCable) {
        Write-StatusLine -Kind 'warn' -Message "For standalone VB-CABLE removal, use Windows Apps & Features or download uninstall.ps1 ($($script:VbCablePageUrl))."
    }
    return 0
}

function Invoke-DryRunPlan {
    Show-BridgeHeader -PhaseText 'Dry-run plan (no changes will be made)' -MicState 'IDLE' -SpkState 'IDLE' -Frame 0
    $vbInstalled = Test-VBCableInstalled
    $installDir = Get-InstallDirectory
    Write-StatusLine -Kind 'info' -Message "Target directory: $installDir"
    Write-StatusLine -Kind 'info' -Message "UpgradeCode: $($script:UpgradeCode)"
    if (-not [string]::IsNullOrWhiteSpace($script:Cfg.LocalMsi)) {
        $sumsLabel = $script:Cfg.Sha256Sums
        if ([string]::IsNullOrWhiteSpace($sumsLabel)) {
            $sumsLabel = 'adjacent SHA256SUMS (required)'
        }
        Write-StatusLine -Kind 'info' -Message "Step 1: Verify local MSI '$($script:Cfg.LocalMsi)' with SHA256SUMS '$sumsLabel'"
    } else {
        Write-StatusLine -Kind 'info' -Message "Step 1: Download $($script:MsiFileName) and SHA256SUMS for version '$($script:Cfg.Version)' and verify SHA-256"
    }
    Write-StatusLine -Kind 'info' -Message "Step 2: Run msiexec.exe /i `"<msi>`" /qn /norestart /l*v `"<log>`" INSTALL_VBCABLE=0"
    Write-StatusLine -Kind 'info' -Message "Firewall rules (managed by MSI): $($script:FirewallRuleAudio), $($script:FirewallRuleMdns)"
    if ($vbInstalled) {
        Write-StatusLine -Kind 'skip' -Message 'Step 3: VB-CABLE already installed (would skip download & reboot)'
    } elseif ($script:Cfg.SkipVBCable) {
        Write-StatusLine -Kind 'skip' -Message 'Step 3: Would skip VB-CABLE (-SkipVBCable)'
    } else {
        Write-StatusLine -Kind 'info' -Message "Step 3: Would snapshot defaults, download VB-CABLE from $($script:VbCablePageUrl), install with 90s timeout, and restore defaults"
    }
    Write-StatusLine -Kind 'info' -Message 'Step 4: Refresh PATH, run omamic.exe doctor, launch omamicw.exe if no reboot required'
    if ($script:Cfg.NoReboot) {
        Write-StatusLine -Kind 'skip' -Message 'Step 5: Reboot prompt disabled (-NoReboot)'
    } elseif ($script:Cfg.RebootNow) {
        Write-StatusLine -Kind 'warn' -Message 'Step 5: Would reboot if VB-CABLE was newly installed (-RebootNow)'
    } else {
        Write-StatusLine -Kind 'info' -Message 'Step 5: Would prompt Restart Windows now? [y/N] if VB-CABLE was newly installed'
    }
}

function Invoke-RebootPrompt {
    if (-not $script:RebootRequired -or $script:Cfg.NoReboot) {
        return
    }

    Show-BorderedNotice -Title 'One restart activates VB-CABLE' -BorderRole 'warn' -BodyLines @(
        'Your default speakers/headphones were preserved unchanged.',
        'Restart Windows once so apps can see the VB-CABLE virtual mic.',
        'After signing back in, run: omamic pair'
    )

    if ($script:Cfg.RebootNow) {
        Write-StatusLine -Kind 'warn' -Message 'Restarting Windows in 5 seconds (-RebootNow specified)...'
        & shutdown.exe /r /t 5 /c 'omamic: completing VB-CABLE virtual microphone installation'
        return
    }

    # Even with -Yes, NEVER auto-reboot unless -RebootNow is explicitly passed.
    if ($script:Cfg.Yes -or $script:Cfg.Quiet) {
        Write-StatusLine -Kind 'info' -Message 'Restart skipped (default N). Pass -RebootNow to reboot automatically.'
        return
    }

    $isRedirected = $false
    try {
        $isRedirected = [Console]::IsInputRedirected -or [Console]::IsOutputRedirected
    } catch {
        $isRedirected = $true
    }
    if ($isRedirected) {
        Write-StatusLine -Kind 'info' -Message 'Restart skipped (non-interactive shell). Please restart Windows when convenient.'
        return
    }

    $answer = Read-Host '  Restart Windows now? [y/N]'
    if ($answer -match '^[yY](es)?$') {
        & shutdown.exe /r /t 5 /c 'omamic: completing VB-CABLE virtual microphone installation'
    } else {
        Write-StatusLine -Kind 'info' -Message 'Restart deferred. Please restart Windows before using the virtual microphone.'
    }
}

try {
    Initialize-TlsProtocol
    Initialize-UiMode

    if ($script:Cfg.Uninstall) {
        $script:ExitCode = Invoke-EmbeddedUninstall
        exit $script:ExitCode
    }

    if ($script:Cfg.DryRun) {
        Invoke-DryRunPlan
        $script:ExitCode = 0
        exit 0
    }

    if (-not (Test-IsAdministrator)) {
        # Download and SHA-256 verify the MSI in the unelevated parent BEFORE UAC.
        $script:TempDir = New-SecureTempDirectory -Prefix 'omamic-msi-prefetch'
        $prefetched = Get-VerifiedMsiPayload -WorkDir $script:TempDir
        $script:Cfg.LocalMsi = $prefetched.MsiPath
        $script:Cfg.Sha256Sums = $prefetched.SumsPath
        $script:ExitCode = Invoke-SelfElevation -ActionLabel 'install omamic and set up VB-CABLE'
        exit $script:ExitCode
    }

    $script:TempDir = New-SecureTempDirectory -Prefix 'omamic-install'
    $installLog = Join-Path $script:TempDir 'omamic-msi-install.log'

    # Step 1: Re-verify the MSI (or prefetched local copy) BEFORE running msiexec
    Invoke-BridgePulse -PhaseText 'Step 1/4: Fetching & verifying omamic-x64.msi' -MicState 'IDLE' -SpkState 'IDLE' -StartFrame 0
    $payload = Get-VerifiedMsiPayload -WorkDir $script:TempDir
    $msiPath = $payload.MsiPath

    # Step 2: Install omamic-x64.msi silently (inherits single elevated token)
    Invoke-BridgePulse -PhaseText 'Step 2/4: Installing omamic-x64.msi' -MicState 'ACTIVE' -SpkState 'IDLE' -StartFrame 1
    $msiArgs = "/i `"$msiPath`" /qn /norestart /l*v `"$installLog`" INSTALL_VBCABLE=0"
    $msiProc = Start-Process -FilePath 'msiexec.exe' -ArgumentList $msiArgs -PassThru -Wait
    try { $null = $msiProc.Handle } catch { $null = $_ }
    if ($msiProc.ExitCode -ne 0 -and $msiProc.ExitCode -ne 3010) {
        $preservedLog = Join-Path ([IO.Path]::GetTempPath()) "omamic-msi-failed-$(Get-Date -Format 'yyyyMMdd-HHmmss').log"
        if (Test-Path -LiteralPath $installLog) {
            Copy-Item -LiteralPath $installLog -Destination $preservedLog -Force -ErrorAction SilentlyContinue
        }
        throw "msiexec failed with exit code $($msiProc.ExitCode). Detailed log saved to: $preservedLog"
    }
    if ($msiProc.ExitCode -eq 3010) {
        $script:RebootRequired = $true
    }
    Write-StatusLine -Kind 'ok' -Message 'Installed omamic binaries, PATH, Start Menu shortcut, and firewall rules'

    # Step 3: Smart VB-CABLE check, official download, snapshot-safe install
    Invoke-BridgePulse -PhaseText 'Step 3/4: Checking VB-CABLE virtual audio device' -MicState 'ACTIVE' -SpkState 'ACTIVE' -StartFrame 2
    $installDir = Get-InstallDirectory
    $omamicExe = Join-Path $installDir 'omamic.exe'
    $omamicWExe = Join-Path $installDir 'omamicw.exe'
    Install-VbCableSmart -OmamicExe $omamicExe -WorkDir $script:TempDir

    # Step 4: Refresh PATH, run doctor, launch omamicw.exe if no reboot required
    Invoke-BridgePulse -PhaseText 'Step 4/4: Verifying setup & finishing' -MicState 'ACTIVE' -SpkState 'ACTIVE' -StartFrame 3
    Update-ProcessPath
    if (-not (Test-Path -LiteralPath $omamicExe)) {
        $cmd = Get-Command -Name 'omamic.exe' -ErrorAction SilentlyContinue
        if ($cmd) { $omamicExe = $cmd.Source }
    }
    if (Test-Path -LiteralPath $omamicExe) {
        try {
            & $omamicExe 'doctor'
            if ($LASTEXITCODE -eq 0) {
                Write-StatusLine -Kind 'ok' -Message 'omamic doctor reported healthy setup'
            } else {
                Write-StatusLine -Kind 'warn' -Message "omamic doctor exited with code $LASTEXITCODE (see checks above)"
            }
        } catch {
            Write-StatusLine -Kind 'warn' -Message "Could not run omamic doctor: $($_.Exception.Message)"
        }
    }

    if (-not $script:RebootRequired -and (Test-Path -LiteralPath $omamicWExe)) {
        try {
            Start-Process -FilePath $omamicWExe | Out-Null
            Write-StatusLine -Kind 'ok' -Message 'Launched omamic tray app'
        } catch {
            Write-StatusLine -Kind 'warn' -Message "Could not launch omamicw.exe: $($_.Exception.Message)"
        }
    } elseif ($script:RebootRequired) {
        Write-StatusLine -Kind 'info' -Message 'Deferred launching omamic tray app until after Windows restart'
    }

    Write-Host ''
    Write-Host (Format-Colored -Text "  Run 'omamic pair' to connect your phone" -Role 'bright')

    # Step 5: Conditional safe reboot prompt
    Invoke-RebootPrompt
    $script:ExitCode = 0
} catch {
    $script:ExitCode = 1
    Write-StatusLine -Kind 'error' -Message $_.Exception.Message
} finally {
    if ($script:CursorHidden) {
        [Console]::Write("$($script:Esc)[?25h$($script:Esc)[0m")
        $script:CursorHidden = $false
    } elseif ($script:ColorMode -ne 'plain') {
        [Console]::Write("$($script:Esc)[?25h$($script:Esc)[0m")
    }
    Remove-TempDirectorySafe -Path $script:TempDir
    Remove-TempDirectorySafe -Path $script:ElevationScriptDir
}

exit $script:ExitCode
