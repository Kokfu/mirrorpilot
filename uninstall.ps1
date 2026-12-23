# MirrorPilot uninstaller (also run by Settings > Apps > MirrorPilot > Uninstall).
#
#   powershell -ExecutionPolicy Bypass -File uninstall.ps1             # programs only; asks about data
#   powershell -ExecutionPolicy Bypass -File uninstall.ps1 -KeepData   # programs only, no question
#   powershell -ExecutionPolicy Bypass -File uninstall.ps1 -RemoveData # programs and your data
#
# By default it removes only what install.ps1 added: the program files, the MirrorPilot
# shortcuts, the PATH entry and the Settings > Apps entry. Your data (settings, device names,
# saved PINs, automations, agent pause state and activity log in %LOCALAPPDATA%\adb-mirror,
# plus window size and theme in %APPDATA%\ADB Mirror) is deleted only if you say so.
# Screenshots in Pictures\ADB Mirror are always kept.
[CmdletBinding()]
param(
    [switch] $RemoveData,
    [switch] $KeepData,
    # Defaults to the folder this script is in.
    [string] $InstallDir = "",
    # For testing: where shortcuts and data live.
    [string] $DesktopDir = [Environment]::GetFolderPath("Desktop"),
    [string] $StartMenuDir = (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"),
    [string] $DataDir = (Join-Path $env:LOCALAPPDATA "adb-mirror"),
    [string] $WindowStateDir = (Join-Path $env:APPDATA "ADB Mirror"),
    [switch] $NoPathUpdate,
    [switch] $NoUninstallEntry,
    # For testing: the key under HKEY_CURRENT_USER that holds the user PATH.
    [string] $EnvironmentKey = "Environment"
)

$ErrorActionPreference = "Stop"

if ($RemoveData -and $KeepData) { throw "Use -RemoveData or -KeepData, not both." }

$Programs = @("mirrorpilot.exe", "mirrorpilot-gui.exe", "adb-mirror.exe", "adb-mirror-gui.exe", "uninstall.ps1")
$UninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MirrorPilot"
# ($PSScriptRoot is empty in param() defaults under Windows PowerShell 5.1 -File.)
if (-not $InstallDir) { $InstallDir = Split-Path -Parent $MyInvocation.MyCommand.Path }
$InstallDir = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')

if (-not (Test-Path (Join-Path $InstallDir "mirrorpilot.exe")) -and -not (Test-Path (Join-Path $InstallDir "mirrorpilot-gui.exe"))) {
    throw "No MirrorPilot install found in $InstallDir."
}

foreach ($p in Get-Process -Name mirrorpilot, mirrorpilot-gui, adb-mirror, adb-mirror-gui -ErrorAction SilentlyContinue) {
    $exe = $null
    try { $exe = $p.Path } catch { }
    if ($exe -and $exe.StartsWith($InstallDir + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw "MirrorPilot is running. Close its window, and any 'mirrorpilot mcp' session in your AI app, then try again."
    }
}

# Ask before touching data, unless the choice was given on the command line.
$deleteData = [bool]$RemoveData
if (-not $RemoveData -and -not $KeepData -and (Test-Path $DataDir)) {
    Write-Host ""
    Write-Host "Also delete your MirrorPilot data? This removes settings, device names, saved PINs,"
    Write-Host "automations and the AI agent log in:"
    Write-Host "  $DataDir"
    Write-Host "Screenshots in Pictures are kept. This cannot be undone."
    $answer = Read-Host "Type YES to delete your data, or press Enter to keep it"
    $deleteData = ($answer -ceq "YES")
}

# Folder names MirrorPilot keeps data in (src/brand.rs): the data folder, its planned new
# name, and the window size and theme folder under %APPDATA%.
$OwnDataFolderNames = @("adb-mirror", "MirrorPilot", "ADB Mirror")

# True when $Dir may be deleted as MirrorPilot data: it has one of MirrorPilot's own folder
# names, it's inside %LOCALAPPDATA% or %APPDATA%, and it's a real folder, not a link to
# somewhere else.
function Test-OwnDataFolder([string] $Dir) {
    $full = [IO.Path]::GetFullPath($Dir).TrimEnd('\')
    if ($OwnDataFolderNames -notcontains (Split-Path -Leaf $full)) { return $false }
    $inside = $false
    foreach ($root in @($env:LOCALAPPDATA, $env:APPDATA)) {
        if (-not $root) { continue }
        $r = [IO.Path]::GetFullPath($root).TrimEnd('\')
        if ($full.StartsWith($r + '\', [StringComparison]::OrdinalIgnoreCase)) { $inside = $true }
    }
    if (-not $inside) { return $false }
    $item = Get-Item -LiteralPath $full -Force
    return -not ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)
}

# Refuse before changing anything if a data folder to delete isn't MirrorPilot's own.
if ($deleteData) {
    foreach ($d in @($DataDir, $WindowStateDir)) {
        if ((Test-Path -LiteralPath $d) -and -not (Test-OwnDataFolder $d)) {
            throw ("Refusing to delete '$d': it isn't one of MirrorPilot's data folders " +
                "(a folder named adb-mirror, MirrorPilot or ADB Mirror inside %LOCALAPPDATA% or %APPDATA%). " +
                "Nothing was changed. Check -DataDir and -WindowStateDir, or delete that folder yourself.")
        }
    }
}

# 1. Shortcuts that point into this install.
$shell = New-Object -ComObject WScript.Shell
foreach ($dir in @($DesktopDir, $StartMenuDir)) {
    $lnk = Join-Path $dir "MirrorPilot.lnk"
    if ((Test-Path $lnk) -and ($shell.CreateShortcut($lnk).TargetPath -like "$InstallDir\*")) {
        Remove-Item $lnk -Force
        Write-Host "Removed shortcut: $lnk"
    }
}

# The user PATH as stored in the registry (%VARIABLES% not expanded) and its value type.
# [Environment]::GetEnvironmentVariable expands it, which would write the user's own entries
# back changed. (install.ps1 has the same two functions.)
function Get-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($EnvironmentKey)
    $value = ""
    $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
    if ($key) {
        try {
            if ($null -ne $key.GetValue("Path")) {
                $kind = $key.GetValueKind("Path")
                if ($kind -ne "ExpandString" -and $kind -ne "String") { throw "Your PATH in the registry isn't text, so it wasn't changed." }
                $value = $key.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            }
        } finally { $key.Close() }
    }
    return [pscustomobject]@{ Value = [string] $value; Kind = $kind }
}

function Set-UserPath([string] $Value, [Microsoft.Win32.RegistryValueKind] $Kind) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($EnvironmentKey)
    try {
        if ($Value) { $key.SetValue("Path", $Value, $Kind) } else { $key.DeleteValue("Path", $false) }
    } finally { $key.Close() }
    # Tell Explorer and other programs that the environment changed. Windows does that when a
    # user variable is set; removing one that doesn't exist changes nothing else.
    [Environment]::SetEnvironmentVariable("MIRRORPILOT_PATH_CHANGED", $null, "User")
}

# 2. PATH entry and Settings > Apps entry.
if (-not $NoPathUpdate) {
    $old = Get-UserPath
    $new = @(($old.Value -split ';') | Where-Object {
        [Environment]::ExpandEnvironmentVariables($_).Trim().TrimEnd('\') -ine $InstallDir
    }) -join ';'
    if ($new -cne $old.Value) {
        Set-UserPath $new $old.Kind
        Write-Host "Removed $InstallDir from your PATH."
    }
}
if (-not $NoUninstallEntry -and (Test-Path $UninstallKey)) {
    Remove-Item $UninstallKey -Recurse -Force
}

# 3. Program files: only the ones the installer put there.
foreach ($f in $Programs) {
    $p = Join-Path $InstallDir $f
    if (Test-Path $p -PathType Leaf) { Remove-Item $p -Force }
}
# Old program files an in-place update set aside (*.old-<time>).
Get-ChildItem -LiteralPath $InstallDir -Filter "*.old-*" -File -ErrorAction SilentlyContinue |
    ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue }
if (-not (Get-ChildItem $InstallDir -Force -ErrorAction SilentlyContinue)) {
    Remove-Item $InstallDir -Force
}
Write-Host "Removed MirrorPilot from $InstallDir."

# 4. Data, only when asked for.
if ($deleteData) {
    foreach ($d in @($DataDir, $WindowStateDir)) {
        if (Test-Path -LiteralPath $d) {
            if (-not (Test-OwnDataFolder $d)) {
                Write-Warning "Not deleting '$d': it isn't one of MirrorPilot's data folders."
                continue
            }
            Remove-Item -LiteralPath $d -Recurse -Force
            Write-Host "Deleted data folder: $d"
        }
    }
} elseif (Test-Path $DataDir) {
    Write-Host "Kept your data in $DataDir (delete that folder yourself if you no longer need it)."
}
