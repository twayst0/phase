<#
.SYNOPSIS
    Installs phase for the current user, or removes it.

.DESCRIPTION
    Install:    downloads the latest release of twayst0/phase from GitHub, checks its SHA256,
                unpacks it to %LOCALAPPDATA%\Programs\phase, makes a Start menu shortcut and offers
                to connect the MCP clients it finds. Running it again updates phase.
    Uninstall:  removes these files, the shortcut and the "start with Windows" entry, and tells
                which data folders are still there.

    No administrator rights. Nothing is deleted outside %LOCALAPPDATA%\Programs\phase except the
    shortcut and the registry value that belong to it, and the script's own temporary folder.

.EXAMPLE
    powershell -File install.ps1
    powershell -File install.ps1 -NoConnect
    powershell -File install.ps1 -Tag phase-1
    powershell -File install.ps1 -Uninstall
#>
[CmdletBinding()]
param(
    [switch]$Uninstall,
    [switch]$NoConnect,
    # a certain release instead of the latest one, e.g. phase-1
    [string]$Tag = ''
)

# Windows PowerShell 5.1 and later. ASCII only, so that every code page reads it the same way.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$Repo = 'twayst0/phase'
$ZipName = 'phase-windows-x64.zip'
$Files = @('phase.exe', 'phase-cli.exe', 'WebView2Loader.dll')   # what phase needs to run
$Extra = @('LICENSE')
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

if (-not $env:LOCALAPPDATA) { throw 'LOCALAPPDATA is not set. Please run this as a normal Windows user.' }
$InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\phase'
$Exe = Join-Path $InstallDir 'phase.exe'
$Cli = Join-Path $InstallDir 'phase-cli.exe'
$Shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'phase.lnk'

function Say([string]$Text) { Write-Host "  $Text" }

function Ask([string]$Question) {
    $a = Read-Host "  $Question [y/N]"
    return ($a -match '^\s*(y|yes)\s*$')
}

# phase processes started from our own folder, never another program of that name
function Get-OurPhase {
    Get-Process -Name 'phase', 'phase-cli' -ErrorAction SilentlyContinue | Where-Object {
        $p = $null
        try { $p = $_.Path } catch { $p = $null }
        $p -and ((Split-Path -Parent $p) -eq $InstallDir)
    }
}

function Stop-OurPhase {
    $running = @(Get-OurPhase)
    if ($running.Count -eq 0) { return }
    Say 'phase is running. It has to be closed first.'
    if (-not (Ask 'Close it now?')) { throw 'phase is still running. Quit it from its tray icon and run this again.' }
    $running | Stop-Process -Force
    Start-Sleep -Milliseconds 800
    if (@(Get-OurPhase).Count -gt 0) { throw 'phase could not be closed. An MCP client may start it again: close the client, then try once more.' }
}

function Install-Phase {
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'phase needs 64-bit Windows.' }
    if ([Environment]::OSVersion.Version.Major -lt 10) { throw 'phase needs Windows 10 or 11.' }
    # GitHub needs TLS 1.2; old Windows PowerShell does not offer it by itself
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $api = "https://api.github.com/repos/$Repo/releases/latest"
    if ($Tag) {
        if ($Tag -notmatch '^[A-Za-z0-9._-]+$') { throw "This is not a release tag: $Tag" }
        $api = "https://api.github.com/repos/$Repo/releases/tags/$Tag"
    }
    Say "Looking for the release of $Repo ..."
    $release = Invoke-RestMethod -Uri $api -Headers @{ 'User-Agent' = 'phase-install'; 'Accept' = 'application/vnd.github+json' }
    $zipAsset = $release.assets | Where-Object { $_.name -eq $ZipName } | Select-Object -First 1
    $sumAsset = $release.assets | Where-Object { $_.name -eq 'SHA256SUMS' } | Select-Object -First 1
    if (-not $zipAsset -or -not $sumAsset) { throw "Release $($release.tag_name) has no $ZipName or no SHA256SUMS." }

    $temp = Join-Path ([IO.Path]::GetTempPath()) ('phase-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $temp | Out-Null
    try {
        $zip = Join-Path $temp $ZipName
        $sums = Join-Path $temp 'SHA256SUMS'
        Say "Downloading $($release.tag_name) ..."
        Invoke-WebRequest -Uri $zipAsset.browser_download_url -OutFile $zip -UseBasicParsing
        Invoke-WebRequest -Uri $sumAsset.browser_download_url -OutFile $sums -UseBasicParsing

        $want = $null
        foreach ($line in (Get-Content -Path $sums)) {
            if ($line -match '^([0-9A-Fa-f]{64})\s+\*?(\S+)\s*$' -and $Matches[2] -eq $ZipName) { $want = $Matches[1] }
        }
        if (-not $want) { throw "SHA256SUMS has no line for $ZipName. Nothing was installed." }
        $have = (Get-FileHash -Path $zip -Algorithm SHA256).Hash
        if ($have -ne $want) { throw "The checksum is wrong (expected $want, got $have). Nothing was installed." }
        Say 'Checksum is right.'

        $new = Join-Path $temp 'new'
        Expand-Archive -Path $zip -DestinationPath $new
        foreach ($f in $Files) {
            if (-not (Test-Path (Join-Path $new $f) -PathType Leaf)) { throw "$f is missing in the download. Nothing was installed." }
        }

        Stop-OurPhase
        New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
        foreach ($f in ($Files + $Extra)) {
            $src = Join-Path $new $f
            if (Test-Path $src -PathType Leaf) { Copy-Item -Path $src -Destination (Join-Path $InstallDir $f) -Force }
        }
    }
    finally {
        Remove-Item -Path $temp -Recurse -Force -ErrorAction SilentlyContinue
    }

    $shell = New-Object -ComObject WScript.Shell
    $link = $shell.CreateShortcut($Shortcut)
    $link.TargetPath = $Exe
    $link.WorkingDirectory = $InstallDir
    $link.IconLocation = "$Exe,0"
    $link.Description = 'phase'
    $link.Save()
    Say "phase is in $InstallDir and in the Start menu."

    if (-not $NoConnect) { Connect-Clients }

    Write-Host ''
    if (Ask 'Start phase now?') { Start-Process -FilePath $Exe -WorkingDirectory $InstallDir }
    Say 'Ctrl+Shift+Space shows and hides the bar. Hold Alt+Shift+Space to speak. Esc stops everything.'
}

# Only clients that are there are offered, one by one. phase-cli makes a backup of the config file
# and leaves every other server in it alone.
function Connect-Clients {
    $profileDir = $env:USERPROFILE
    $codexHome = $env:CODEX_HOME
    if (-not $codexHome) { $codexHome = Join-Path $profileDir '.codex' }
    $clients = @(
        @{ Id = 'antigravity';    Name = 'Antigravity';         Path = (Join-Path $profileDir '.gemini\config') },
        @{ Id = 'claude-code';    Name = 'Claude Code';         Path = (Join-Path $profileDir '.claude.json') },
        @{ Id = 'claude-desktop'; Name = 'Claude Desktop';      Path = (Join-Path $env:APPDATA 'Claude') },
        @{ Id = 'codex';          Name = 'Codex';               Path = $codexHome },
        @{ Id = 'cursor';         Name = 'Cursor / Grok Build'; Path = (Join-Path $profileDir '.cursor') },
        @{ Id = 'vscode';         Name = 'VS Code';             Path = (Join-Path $env:APPDATA 'Code\User') },
        @{ Id = 'gemini-cli';     Name = 'Gemini CLI';          Path = (Join-Path $profileDir '.gemini\settings.json') }
    )
    $found = @($clients | Where-Object { Test-Path $_.Path })
    Write-Host ''
    if ($found.Count -eq 0) {
        Say 'No MCP client was found. Later: phase-cli connect <client> --write'
        return
    }
    Say 'These programs can use phase as an MCP server. Connected ones can see and control this PC.'
    foreach ($c in $found) {
        if (Ask "Connect $($c.Name)?") {
            & $Cli connect $c.Id --write
            if ($LASTEXITCODE -ne 0) { Say "$($c.Name) was not connected. See docs/CONNECT.md for the manual way." }
        }
    }
}

function Uninstall-Phase {
    Stop-OurPhase

    # "start with Windows": only the value that starts this copy of phase
    $value = $null
    $run = Get-ItemProperty -Path $RunKey -Name 'phase' -ErrorAction SilentlyContinue
    if ($run) { $value = [string]$run.phase }
    if ($value) {
        if ($value.StartsWith('"' + $Exe + '"', [StringComparison]::OrdinalIgnoreCase)) {
            Remove-ItemProperty -Path $RunKey -Name 'phase'
            Say 'phase no longer starts with Windows.'
        }
        else {
            Say "The startup entry 'phase' starts another program and was left alone: $value"
        }
    }

    if (Test-Path $Shortcut -PathType Leaf) {
        $target = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut).TargetPath
        if ($target -eq $Exe) { Remove-Item -Path $Shortcut -Force; Say 'The Start menu shortcut is gone.' }
        else { Say "The shortcut $Shortcut points to another program and was left alone." }
    }

    if (Test-Path $InstallDir -PathType Container) {
        foreach ($f in ($Files + $Extra)) {
            $p = Join-Path $InstallDir $f
            if (Test-Path $p -PathType Leaf) { Remove-Item -Path $p -Force }
        }
        if (@(Get-ChildItem -Path $InstallDir -Force).Count -eq 0) {
            Remove-Item -Path $InstallDir -Force
            Say "$InstallDir is gone."
        }
        else {
            Say "$InstallDir holds files that are not from phase's installer; they were left there."
        }
    }
    else {
        Say "phase is not installed in $InstallDir."
    }

    Write-Host ''
    Say 'Still there, because it is yours. Delete it by hand if you do not need it any more:'
    foreach ($d in @(
            @{ Path = (Join-Path $env:APPDATA 'phase');      What = 'settings, your skills, reminders, remembered routes' },
            @{ Path = (Join-Path $env:LOCALAPPDATA 'phase'); What = 'logs, browser profiles for speech, the offline speech model' })) {
        if (Test-Path $d.Path) { Say "  $($d.Path)  ($($d.What))" }
    }
    Say '  Screenshots you asked for are in Pictures\Screenshots.'
    Say 'MCP clients may still have an entry "phase". docs/CONNECT.md says how to remove it from each.'
}

Write-Host ''
if ($Uninstall) { Uninstall-Phase } else { Install-Phase }
Write-Host ''
