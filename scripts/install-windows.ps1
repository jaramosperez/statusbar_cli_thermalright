<#
.SYNOPSIS
  Install (or uninstall) the Rust Statusbar for the current user on Windows.

.DESCRIPTION
  - Builds the release binaries (unless -SkipBuild).
  - Copies statusbar.exe (CLI + hooks) and statusbarw.exe (windowless server) to
    %LOCALAPPDATA%\Programs\statusbar, stopping a running installed copy first.
  - Registers statusbarw.exe to start at logon (HKCU Run key "Statusbar").
  - Backs up the IDE config files with a timestamp, then runs `statusbar install-hooks`
    so Claude Code, Cursor and Antigravity hooks call the installed binary (entries
    written by the Python installer are replaced, not duplicated).
  - Starts the server.
  No administrator rights are needed; nothing outside the user profile is touched.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1
  powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1 -Uninstall
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$NoAutostart,
    [switch]$NoHooks,
    [switch]$NoStart,
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
$Repo = Split-Path -Parent $PSScriptRoot
$Dest = Join-Path $env:LOCALAPPDATA "Programs\statusbar"
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$RunName = "Statusbar"
$HookConfigs = @(
    "$env:USERPROFILE\.claude\settings.json",
    "$env:USERPROFILE\.cursor\hooks.json",
    "$env:USERPROFILE\.gemini\config\hooks.json",
    "$env:USERPROFILE\.gemini\antigravity-cli\settings.json"
)

function Stop-InstalledStatusbar {
    # Only processes running from the install folder; dev builds and Python are left alone.
    Get-Process statusbar, statusbarw -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($Dest, [StringComparison]::OrdinalIgnoreCase) } |
        ForEach-Object {
            Write-Host "Stopping $($_.ProcessName) (PID $($_.Id))"
            Stop-Process -Id $_.Id -Force -Confirm:$false
            $_.WaitForExit(5000) | Out-Null
        }
}

function Backup-HookConfigs {
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    foreach ($f in $HookConfigs) {
        if (Test-Path $f) {
            Copy-Item $f "$f.statusbar-$stamp.bak"
            Write-Host "Backed up $f"
        }
    }
}

if ($Uninstall) {
    Stop-InstalledStatusbar
    $exe = Join-Path $Dest "statusbar.exe"
    if (Test-Path $exe) {
        Backup-HookConfigs
        & $exe uninstall-hooks
    }
    if (Get-ItemProperty -Path $RunKey -Name $RunName -ErrorAction SilentlyContinue) {
        Remove-ItemProperty -Path $RunKey -Name $RunName
        Write-Host "Removed autostart"
    }
    if (Test-Path $Dest) {
        Remove-Item $Dest -Recurse -Force
        Write-Host "Removed $Dest"
    }
    Write-Host "Statusbar uninstalled. profile.json, state cache and logs were kept."
    return
}

if (-not $SkipBuild) {
    Write-Host "Building release binaries..."
    Push-Location $Repo
    try {
        cargo build --release --bins
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    } finally {
        Pop-Location
    }
}

Stop-InstalledStatusbar
New-Item -ItemType Directory -Force $Dest | Out-Null
foreach ($bin in "statusbar.exe", "statusbarw.exe") {
    Copy-Item (Join-Path $Repo "target\release\$bin") (Join-Path $Dest $bin) -Force
}
Write-Host "Installed binaries to $Dest"

$server = Join-Path $Dest "statusbarw.exe"
if (-not $NoAutostart) {
    Set-ItemProperty -Path $RunKey -Name $RunName -Value "`"$server`""
    Write-Host "Autostart at logon: $server"
}

if (-not $NoHooks) {
    Backup-HookConfigs
    & (Join-Path $Dest "statusbar.exe") install-hooks
    if ($LASTEXITCODE -ne 0) { throw "install-hooks failed" }
}

if (-not $NoStart) {
    Start-Process -FilePath $server
    Write-Host "Started. Control Studio: http://127.0.0.1:18480/ (logs: $env:LOCALAPPDATA\statusbar\logs)"
}
