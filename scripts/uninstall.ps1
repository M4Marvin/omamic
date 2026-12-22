<#
.SYNOPSIS
    Uninstalls omamic from Windows cleanly, preserving paired keys unless -Purge is passed.

.DESCRIPTION
    Production uninstaller compatible with both Windows PowerShell 5.1 and PowerShell 7+.
    Performs at most ONE UAC elevation prompt (unless -DryRun is specified), stops running
    omamic.exe and omamicw.exe processes cleanly, locates the omamic MSI ProductCode in
    the Windows Uninstall registry, and executes msiexec.exe /x <ProductCode> /qn /norestart
    so binaries, machine PATH, shortcuts, and scoped firewall rules are removed cleanly.

    VB-CABLE is never touched unless -RemoveVBCable is explicitly passed. Paired device
    keys under %APPDATA%\omamic and %LOCALAPPDATA%\omamic are preserved unless -Purge is
    explicitly passed.

.EXAMPLE
    .\scripts\uninstall.ps1

.EXAMPLE
    .\scripts\uninstall.ps1 -Purge -RemoveVBCable
#>
[Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSAvoidUsingWriteHost',
    '',
    Justification = 'Interactive CLI uninstaller renders ANSI console UI directly to the host terminal.'
)]
[CmdletBinding()]
param(
    [switch]$RemoveVBCable,
    [switch]$Purge,
    [switch]$NoReboot,
    [switch]$RebootNow,
    [switch]$NoAnim,
    [switch]$Quiet,
    [switch]$Yes,
    [switch]$DryRun,
    [switch]$ElevatedChild,
    [string]$OriginalUserProfile = '',
    [string]$OriginalLocalAppData = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$script:Cfg = @{
    RemoveVBCable        = $RemoveVBCable.IsPresent
    Purge                = $Purge.IsPresent
    NoReboot             = $NoReboot.IsPresent
    RebootNow            = $RebootNow.IsPresent
    NoAnim               = $NoAnim.IsPresent
    Quiet                = $Quiet.IsPresent
    Yes                  = $Yes.IsPresent
    DryRun               = $DryRun.IsPresent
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

# Constants aligned with packaging/windows/wix/Package.wxs
$script:FirewallRuleAudio = 'omamic Wireless Audio (UDP 47165)'
$script:FirewallRuleMdns = 'omamic Local Discovery (mDNS UDP 5353)'
$script:VbCablePageUrl = 'https://vb-audio.com/Cable/'
$script:VbCableSignerSubjectMarkers = @('BUREL VINCENT', 'Entrepreneur individuel')
$script:VbCableUninstallTimeoutMs = 90000
$script:Esc = [char]27

$script:ColorMode = 'plain'
$script:UseUnicode = $false
$script:TempDir = ''
$script:ElevationScriptDir = ''
$script:RebootRequired = $false
$script:RebootReasons = New-Object System.Collections.Generic.List[string]
$script:ExitCode = 0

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
            'jade'   { return "$($script:Esc)[38;2;80;148;117m" }
            'bright' { return "$($script:Esc)[38;2;128;191;146m" }
            'teal'   { return "$($script:Esc)[38;2;129;184;168m" }
            'fg'     { return "$($script:Esc)[38;2;193;196;151m" }
            'muted'  { return "$($script:Esc)[38;2;109;127;116m" }
            'border' { return "$($script:Esc)[38;2;56;65;52m" }
            'warn'   { return "$($script:Esc)[38;2;229;199;54m" }
            'danger' { return "$($script:Esc)[38;2;220;161;158m" }
            'bold'   { return "$($script:Esc)[1m" }
            'reset'  { return "$($script:Esc)[0m" }
            default  { return '' }
        }
    }
    switch ($Role) {
        'jade'   { return "$($script:Esc)[32m" }
        'bright' { return "$($script:Esc)[92m" }
        'teal'   { return "$($script:Esc)[96m" }
        'fg'     { return "$($script:Esc)[37m" }
        'muted'  { return "$($script:Esc)[90m" }
        'border' { return "$($script:Esc)[90m" }
        'warn'   { return "$($script:Esc)[93m" }
        'danger' { return "$($script:Esc)[91m" }
        'bold'   { return "$($script:Esc)[1m" }
        'reset'  { return "$($script:Esc)[0m" }
        default  { return '' }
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
            H   = [string][char]0x2500
            V   = [string][char]0x2502
            TL  = [string][char]0x256D
            TR  = [string][char]0x256E
            BL  = [string][char]0x2570
            BR  = [string][char]0x256F
            Ok  = [string][char]0x2713
            Err = [string][char]0x2717
        }
    }
    return @{
        H   = '-'
        V   = '|'
        TL  = '+'
        TR  = '+'
        BL  = '+'
        BR  = '+'
        Ok  = '+'
        Err = 'x'
    }
}

function Write-StatusLine {
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
        'PSAvoidUsingWriteHost',
        '',
        Justification = 'Interactive CLI uninstaller renders ANSI console UI directly to the host terminal.'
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
        'ok'    { $badge = Format-Colored -Text "[$($g.Ok)]" -Role 'bright' }
        'skip'  { $badge = Format-Colored -Text '[--]' -Role 'muted' }
        'warn'  { $badge = Format-Colored -Text '[!]' -Role 'warn' }
        'error' { $badge = Format-Colored -Text "[$($g.Err)]" -Role 'danger' }
        default { $badge = Format-Colored -Text '[..]' -Role 'teal' }
    }
    Write-Host "  $badge $Message"
}

function Show-Header {
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
        'PSAvoidUsingWriteHost',
        '',
        Justification = 'Interactive CLI uninstaller renders ANSI console UI directly to the host terminal.'
    )]
    param()
    if ($script:Cfg.Quiet) {
        return
    }
    $g = Get-GlyphSet
    $width = 62
    $rule = $g.H * $width
    $title = '  omamic Windows Uninstaller'
    $pad = $width - $title.Length
    if ($pad -lt 0) { $pad = 0 }
    Write-Host (Format-Colored -Text "$($g.TL)$rule$($g.TR)" -Role 'border')
    Write-Host (
        "$(Format-Colored -Text $g.V -Role 'border')" +
        "$(Format-Colored -Text $title -Role 'bold')" +
        (' ' * $pad) +
        "$(Format-Colored -Text $g.V -Role 'border')"
    )
    Write-Host (Format-Colored -Text "$($g.BL)$rule$($g.BR)" -Role 'border')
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
    param([string]$Prefix = 'omamic-uninstall')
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

function Invoke-SelfElevation {
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
        'PSAvoidUsingWriteHost',
        '',
        Justification = 'Interactive CLI uninstaller renders ANSI console UI directly to the host terminal.'
    )]
    param()
    if ($script:Cfg.ElevatedChild) {
        throw 'Elevated child process is still not running as Administrator. Aborting to prevent repeated UAC prompts.'
    }

    if (-not $script:Cfg.Quiet) {
        Write-Host 'omamic needs ONE Administrator prompt to uninstall cleanly.'
    }

    $scriptPath = $PSCommandPath
    if ([string]::IsNullOrWhiteSpace($scriptPath)) {
        if ([string]::IsNullOrWhiteSpace($script:SelfScriptText)) {
            throw 'Unable to determine script content for elevation. Download uninstall.ps1 and run it directly.'
        }
        $script:ElevationScriptDir = New-SecureTempDirectory -Prefix 'omamic-elevate'
        $scriptPath = Join-Path $script:ElevationScriptDir 'uninstall.ps1'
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

    if (-not [string]::IsNullOrWhiteSpace($resolvedUserProfile)) {
        $argList.Add('-OriginalUserProfile')
        $argList.Add((Format-WindowsArgument -Value $resolvedUserProfile))
    }
    if (-not [string]::IsNullOrWhiteSpace($resolvedLocalAppData)) {
        $argList.Add('-OriginalLocalAppData')
        $argList.Add((Format-WindowsArgument -Value $resolvedLocalAppData))
    }
    if ($script:Cfg.RemoveVBCable) { $argList.Add('-RemoveVBCable') }
    if ($script:Cfg.Purge)         { $argList.Add('-Purge') }
    if ($script:Cfg.NoReboot)      { $argList.Add('-NoReboot') }
    if ($script:Cfg.RebootNow)     { $argList.Add('-RebootNow') }
    if ($script:Cfg.NoAnim)        { $argList.Add('-NoAnim') }
    if ($script:Cfg.Quiet)         { $argList.Add('-Quiet') }
    if ($script:Cfg.Yes)           { $argList.Add('-Yes') }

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

function Stop-OmamicProcess {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param()
    if (-not $PSCmdlet.ShouldProcess('omamic, omamicw', 'Stop running omamic processes')) {
        return
    }
    $omamicExe = Join-Path (Get-InstallDirectory) 'omamic.exe'
    if (Test-Path -LiteralPath $omamicExe) {
        try {
            & $omamicExe 'stop' | Out-Null
        } catch {
            $null = $_
        }
    }

    $stoppedAny = $false
    foreach ($name in @('omamicw', 'omamic')) {
        $procs = @(Get-Process -Name $name -ErrorAction SilentlyContinue)
        foreach ($proc in $procs) {
            $stoppedAny = $true
            try {
                if ($proc.MainWindowHandle -ne [IntPtr]::Zero) {
                    $null = $proc.CloseMainWindow()
                }
                if (-not $proc.WaitForExit(3000)) {
                    Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
                }
            } catch {
                $null = $_
            }
        }
    }
    if ($stoppedAny) {
        Write-StatusLine -Kind 'ok' -Message 'Stopped running omamic processes'
    } else {
        Write-StatusLine -Kind 'skip' -Message 'No running omamic processes found'
    }
}

function Find-OmamicProductCode {
    $roots = @(
        'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
    )
    foreach ($root in $roots) {
        $entries = @(Get-ItemProperty -Path $root -ErrorAction SilentlyContinue)
        foreach ($entry in $entries) {
            $hasDisplayName = $entry.PSObject.Properties['DisplayName'] -and ($entry.DisplayName -eq 'omamic')
            if ($hasDisplayName -and $entry.PSChildName -match '^\{[0-9A-Fa-f\-]{36}\}$') {
                return $entry.PSChildName
            }
        }
    }
    return $null
}

function Get-UserDataDirectoryList {
    $targetProfile = $script:Cfg.OriginalUserProfile
    if ([string]::IsNullOrWhiteSpace($targetProfile)) {
        $targetProfile = $env:USERPROFILE
    }
    $targetLocal = $script:Cfg.OriginalLocalAppData
    if ([string]::IsNullOrWhiteSpace($targetLocal)) {
        $targetLocal = $env:LOCALAPPDATA
    }
    $roamingDir = ''
    if (-not [string]::IsNullOrWhiteSpace($script:Cfg.OriginalUserProfile) -and ($script:Cfg.OriginalUserProfile -ne $env:USERPROFILE)) {
        $roamingDir = Join-Path $script:Cfg.OriginalUserProfile 'AppData\Roaming\omamic'
    } elseif (-not [string]::IsNullOrWhiteSpace($env:APPDATA)) {
        $roamingDir = Join-Path $env:APPDATA 'omamic'
    } elseif (-not [string]::IsNullOrWhiteSpace($targetProfile)) {
        $roamingDir = Join-Path $targetProfile 'AppData\Roaming\omamic'
    }
    $localDir = ''
    if (-not [string]::IsNullOrWhiteSpace($targetLocal)) {
        $localDir = Join-Path $targetLocal 'omamic'
    }
    return @($roamingDir, $localDir) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
}

function Add-RebootReason {
    param([Parameter(Mandatory = $true)][string]$Reason)
    if (-not $script:RebootReasons.Contains($Reason)) {
        $script:RebootReasons.Add($Reason) | Out-Null
    }
    $script:RebootRequired = $true
}

function Test-VbCableUninstallerTrusted {
    param([Parameter(Mandatory = $true)][string]$ExePath)
    $resolved = (Resolve-Path -LiteralPath $ExePath).Path
    if ([IO.Path]::GetExtension($resolved) -ne '.exe') {
        throw "VB-CABLE uninstaller is not an executable file: $resolved"
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $resolved
    if ($signature.Status -ne 'Valid') {
        throw "VB-CABLE uninstaller Authenticode status is '$($signature.Status)' (expected Valid): $resolved"
    }
    $subject = ''
    if ($null -ne $signature.SignerCertificate) {
        $subject = [string]$signature.SignerCertificate.Subject
    }
    foreach ($marker in $script:VbCableSignerSubjectMarkers) {
        if ($subject.IndexOf($marker, [System.StringComparison]::OrdinalIgnoreCase) -lt 0) {
            throw "VB-CABLE uninstaller signer '$subject' is not VB-Audio (expected BUREL VINCENT Entrepreneur individuel): $resolved"
        }
    }
    return $resolved
}

function Uninstall-VbCableIfRequested {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param()
    if (-not $script:Cfg.RemoveVBCable) {
        Write-StatusLine -Kind 'skip' -Message 'Left VB-CABLE untouched (pass -RemoveVBCable to remove it)'
        return
    }
    if (-not $PSCmdlet.ShouldProcess('VB-CABLE', 'Run registered VB-CABLE uninstaller')) {
        return
    }

    $roots = @(
        'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
    )
    $vbEntry = $null
    foreach ($root in $roots) {
        $entries = @(Get-ItemProperty -Path $root -ErrorAction SilentlyContinue)
        foreach ($entry in $entries) {
            if ($entry.PSObject.Properties['DisplayName'] -and
                $entry.DisplayName -match 'VB-?CABLE|VB-Audio Virtual Cable') {
                $vbEntry = $entry
                break
            }
        }
        if ($null -ne $vbEntry) {
            break
        }
    }

    if ($null -eq $vbEntry -or -not $vbEntry.PSObject.Properties['UninstallString'] -or [string]::IsNullOrWhiteSpace($vbEntry.UninstallString)) {
        Write-StatusLine -Kind 'warn' -Message "VB-CABLE uninstaller not registered in Uninstall registry. Remove it via Windows Apps & Features or run VBCABLE_Setup_x64.exe -u -h from $($script:VbCablePageUrl)."
        return
    }

    $uninstallCmd = $vbEntry.UninstallString.Trim()
    $exePath = ''
    $exeArgs = ''
    if ($uninstallCmd.StartsWith('"')) {
        $closeIdx = $uninstallCmd.IndexOf('"', 1)
        if ($closeIdx -gt 1) {
            $exePath = $uninstallCmd.Substring(1, $closeIdx - 1)
            $exeArgs = $uninstallCmd.Substring($closeIdx + 1).Trim()
        }
    } else {
        $spaceIdx = $uninstallCmd.IndexOf(' ')
        if ($spaceIdx -gt 0) {
            $exePath = $uninstallCmd.Substring(0, $spaceIdx)
            $exeArgs = $uninstallCmd.Substring($spaceIdx + 1).Trim()
        } else {
            $exePath = $uninstallCmd
        }
    }

    if ([string]::IsNullOrWhiteSpace($exePath) -or -not (Test-Path -LiteralPath $exePath)) {
        Write-StatusLine -Kind 'warn' -Message "VB-CABLE uninstaller path '$exePath' was not found. Remove it via Windows Apps & Features."
        return
    }
    try {
        $exePath = Test-VbCableUninstallerTrusted -ExePath $exePath
    } catch {
        Write-StatusLine -Kind 'warn' -Message $_.Exception.Message
        return
    }

    $proc = $null
    if ([string]::IsNullOrWhiteSpace($exeArgs)) {
        $proc = Start-Process -FilePath $exePath -PassThru
    } else {
        $proc = Start-Process -FilePath $exePath -ArgumentList $exeArgs -PassThru
    }
    try { $null = $proc.Handle } catch { $null = $_ }
    if (-not $proc.WaitForExit($script:VbCableUninstallTimeoutMs)) {
        try { $proc.Kill() } catch { $null = $_ }
        Write-StatusLine -Kind 'warn' -Message 'VB-CABLE uninstaller timed out after 90 seconds; remove it via Windows Apps & Features.'
        return
    }
    if ($proc.ExitCode -eq 0 -or $proc.ExitCode -eq 3010) {
        Add-RebootReason -Reason "VB-CABLE uninstaller exited with code $($proc.ExitCode); restart completes driver removal"
        Write-StatusLine -Kind 'ok' -Message 'VB-CABLE uninstaller finished (a Windows restart completes driver removal)'
    } else {
        Write-StatusLine -Kind 'warn' -Message "VB-CABLE uninstaller exited with code $($proc.ExitCode)"
    }
}

function Invoke-RebootPrompt {
    if (-not $script:RebootRequired -or $script:Cfg.NoReboot) {
        return
    }
    $reasonText = 'system requested restart'
    if ($script:RebootReasons.Count -gt 0) {
        $reasonText = $script:RebootReasons -join '; '
    }
    Write-StatusLine -Kind 'warn' -Message "A Windows restart is required: $reasonText"
    if ($script:Cfg.RebootNow) {
        & shutdown.exe /r /t 5 /c "omamic: $reasonText"
        return
    }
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
        & shutdown.exe /r /t 5 /c 'omamic: completing VB-CABLE driver removal'
    } else {
        Write-StatusLine -Kind 'info' -Message "Restart deferred: $reasonText"
    }
}

try {
    Initialize-UiMode
    Show-Header

    if ($script:Cfg.DryRun) {
        $productCode = Find-OmamicProductCode
        Write-StatusLine -Kind 'info' -Message 'Dry-run plan (no changes will be made)'
        Write-StatusLine -Kind 'info' -Message 'Would stop omamic.exe and omamicw.exe'
        if ($productCode) {
            Write-StatusLine -Kind 'info' -Message "Would run msiexec.exe /x $productCode /qn /norestart (removes binaries, PATH, shortcuts, firewall rules)"
        } else {
            Write-StatusLine -Kind 'skip' -Message 'omamic MSI ProductCode not currently found in Uninstall registry'
        }
        Write-StatusLine -Kind 'info' -Message "MSI-managed firewall rules: $($script:FirewallRuleAudio), $($script:FirewallRuleMdns)"
        if ($script:Cfg.RemoveVBCable) {
            Write-StatusLine -Kind 'info' -Message 'Would invoke registered VB-CABLE uninstaller (-RemoveVBCable)'
        } else {
            Write-StatusLine -Kind 'skip' -Message 'Would preserve VB-CABLE (pass -RemoveVBCable to remove)'
        }
        $dataDirs = @(Get-UserDataDirectoryList)
        if ($script:Cfg.Purge) {
            Write-StatusLine -Kind 'info' -Message "Would remove paired keys and data (-Purge): $($dataDirs -join ', ')"
        } else {
            Write-StatusLine -Kind 'skip' -Message "Would preserve paired keys and data: $($dataDirs -join ', ')"
        }
        $script:ExitCode = 0
        exit 0
    }

    if (-not (Test-IsAdministrator)) {
        $script:ExitCode = Invoke-SelfElevation
        exit $script:ExitCode
    }

    $script:TempDir = New-SecureTempDirectory -Prefix 'omamic-uninstall'
    $uninstallLog = Join-Path $script:TempDir 'omamic-msi-uninstall.log'

    Stop-OmamicProcess

    $productCode = Find-OmamicProductCode
    if ($null -ne $productCode) {
        $msiArgs = "/x $productCode /qn /norestart /l*v `"$uninstallLog`""
        $msiProc = Start-Process -FilePath 'msiexec.exe' -ArgumentList $msiArgs -PassThru -Wait
        try { $null = $msiProc.Handle } catch { $null = $_ }
        if ($msiProc.ExitCode -ne 0 -and $msiProc.ExitCode -ne 3010 -and $msiProc.ExitCode -ne 1605) {
            $preservedLog = Join-Path ([IO.Path]::GetTempPath()) "omamic-msi-uninstall-failed-$(Get-Date -Format 'yyyyMMdd-HHmmss').log"
            if (Test-Path -LiteralPath $uninstallLog) {
                Copy-Item -LiteralPath $uninstallLog -Destination $preservedLog -Force -ErrorAction SilentlyContinue
            }
            throw "msiexec uninstall failed with exit code $($msiProc.ExitCode). Log saved to: $preservedLog"
        }
        if ($msiProc.ExitCode -eq 3010) {
            Add-RebootReason -Reason 'omamic MSI uninstall returned 3010'
        }
        Write-StatusLine -Kind 'ok' -Message "Removed omamic MSI ($productCode), PATH, shortcuts, and firewall rules"
    } else {
        Write-StatusLine -Kind 'skip' -Message 'omamic MSI installation was not found'
    }

    $dataDirs = @(Get-UserDataDirectoryList)
    if ($script:Cfg.Purge) {
        foreach ($dir in $dataDirs) {
            if (Test-Path -LiteralPath $dir) {
                Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
                Write-StatusLine -Kind 'ok' -Message "Removed $dir"
            } else {
                Write-StatusLine -Kind 'skip' -Message "Data directory not present: $dir"
            }
        }
    } else {
        Write-StatusLine -Kind 'skip' -Message "Preserved paired keys and config ($($dataDirs -join ', ')). Pass -Purge to remove."
    }

    Uninstall-VbCableIfRequested
    Invoke-RebootPrompt

    Write-StatusLine -Kind 'ok' -Message 'omamic uninstall complete'
    $script:ExitCode = 0
} catch {
    $script:ExitCode = 1
    Write-StatusLine -Kind 'error' -Message $_.Exception.Message
} finally {
    if ($script:ColorMode -ne 'plain') {
        [Console]::Write("$($script:Esc)[?25h$($script:Esc)[0m")
    }
    Remove-TempDirectorySafe -Path $script:TempDir
    Remove-TempDirectorySafe -Path $script:ElevationScriptDir
}

exit $script:ExitCode
