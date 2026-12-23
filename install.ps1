# MirrorPilot installer (per user, no admin rights needed).
#
#   powershell -ExecutionPolicy Bypass -File install.ps1
#
# Installs the programs to %LOCALAPPDATA%\Programs\MirrorPilot, adds Start menu and Desktop
# shortcuts, puts the folder on your user PATH and registers an entry in
# Settings > Apps so you can uninstall it like any other app.
#
# Your data is NOT touched: settings, device names, saved PINs, automations and the agent
# log stay where ADB Mirror kept them (%LOCALAPPDATA%\adb-mirror).
#
# Upgrading from ADB Mirror 0.7 or earlier: the old installer copied adb-mirror.exe and
# adb-mirror-gui.exe into that data folder. Those two program files (and the old icon file,
# "ADB Mirror" shortcuts and PATH entry) are replaced by the new install; nothing else in the
# folder is changed. The `adb-mirror` and `adb-mirror-gui` commands keep working: they are
# installed next to MirrorPilot and start it with the same arguments.
#
# -Update is what MirrorPilot's own "Update now" and update.ps1 use: MirrorPilot may stay
# open (mirrors keep running). Program files in use are moved aside as *.old-<time> and the
# new ones put in their place; a restart starts the new version, and the next update removes
# the old files. A Desktop shortcut is only refreshed, never added back once removed.
[CmdletBinding()]
param(
    [string] $InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\MirrorPilot"),
    [switch] $NoDesktopShortcut,
    # Update an install in place, also while MirrorPilot is running (see above).
    [switch] $Update,
    # Leaves files from an ADB Mirror 0.7 install in place.
    [switch] $KeepLegacyProgramFiles,
    # For testing and packaging: where the old install, shortcuts and Start menu live.
    [string] $LegacyDir = (Join-Path $env:LOCALAPPDATA "adb-mirror"),
    [string] $DesktopDir = [Environment]::GetFolderPath("Desktop"),
    [string] $StartMenuDir = (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"),
    [switch] $NoPathUpdate,
    [switch] $NoUninstallEntry,
    # For testing: the key under HKEY_CURRENT_USER that holds the user PATH.
    [string] $EnvironmentKey = "Environment"
)

$ErrorActionPreference = "Stop"

$Programs = @("mirrorpilot.exe", "mirrorpilot-gui.exe", "adb-mirror.exe", "adb-mirror-gui.exe")
$LegacyProgramFiles = @("adb-mirror.exe", "adb-mirror-gui.exe", "adb-mirror.ico")
$UninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MirrorPilot"

function Get-SourceDir {
    foreach ($dir in @((Join-Path $PSScriptRoot "target\release"), $PSScriptRoot)) {
        if (-not ($Programs | Where-Object { -not (Test-Path (Join-Path $dir $_)) })) { return $dir }
    }
    throw "MirrorPilot programs not found next to install.ps1 or in target\release. Extract the release zip, or run 'cargo build --release' first."
}

# Starts $Exe and returns its version ("0.10.0"). Throws when it can't start, for example
# because a DLL it needs isn't on this PC.
function Get-ProgramVersion([string] $Exe) {
    $name = Split-Path -Leaf $Exe
    $global:LASTEXITCODE = 0
    try {
        $text = (& $Exe --version) -join ' '
    } catch {
        throw "$name can't start on this PC, so nothing was installed: $($_.Exception.Message)"
    }
    if ($LASTEXITCODE -ne 0) {
        $code = '0x{0:X8}' -f $LASTEXITCODE
        $why = if ($code -eq '0xC0000135') { "a DLL it needs is missing, " } else { "" }
        throw "$name can't start on this PC, so nothing was installed (${why}exit code $code)."
    }
    $version = ($text.Trim() -split '\s+')[-1]
    if ($version -notmatch '^\d+\.\d+') {
        throw "$name didn't report its version, so nothing was installed."
    }
    return $version
}

# Returns the user PATH with $Add appended (once) and every entry equal to one of $Remove
# dropped. Other entries stay exactly as they are; %VARIABLES% count when comparing.
function Update-PathString([string] $Path, [string] $Add, [string[]] $Remove) {
    $norm = { param($p) [Environment]::ExpandEnvironmentVariables($p).Trim().TrimEnd('\').ToLowerInvariant() }
    $drop = @($Remove | Where-Object { $_ } | ForEach-Object { & $norm $_ })
    $parts = @(($Path -split ';') | Where-Object { $drop -notcontains (& $norm $_) })
    $new = $parts -join ';'
    if ($Add -and -not ($parts | Where-Object { (& $norm $_) -eq (& $norm $Add) })) {
        $new = if ($new.Trim(' ;')) { $new.TrimEnd(';') + ';' + $Add } else { $Add }
    }
    return $new
}

# The user PATH as stored in the registry (%VARIABLES% not expanded) and its value type.
# [Environment]::GetEnvironmentVariable expands it, which would write the user's own entries
# back changed. (uninstall.ps1 has the same two functions.)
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

function Test-ProgramRunning([string[]] $Dirs) {
    foreach ($p in Get-Process -Name mirrorpilot, mirrorpilot-gui, adb-mirror, adb-mirror-gui -ErrorAction SilentlyContinue) {
        $exe = $null
        try { $exe = $p.Path } catch { }
        if ($exe) {
            foreach ($d in $Dirs) {
                if ($exe.StartsWith($d.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) { return $true }
            }
        }
    }
    return $false
}

function Get-ShortcutTarget([string] $Lnk) {
    $shell = New-Object -ComObject WScript.Shell
    return $shell.CreateShortcut($Lnk).TargetPath
}

$SourceDir = Get-SourceDir
$InstallDir = [IO.Path]::GetFullPath($InstallDir)
$LegacyDir = [IO.Path]::GetFullPath($LegacyDir)
if ($InstallDir.TrimEnd('\') -ieq $LegacyDir.TrimEnd('\')) {
    throw "Install folder must not be the data folder ($LegacyDir)."
}

if (-not $Update -and (Test-ProgramRunning @($InstallDir, $LegacyDir))) {
    throw "MirrorPilot (or ADB Mirror) is running. Close its window, and any 'mirrorpilot mcp' / 'adb-mirror mcp' session in your AI app, then run the installer again."
}
if ([IO.Path]::GetFullPath($SourceDir).TrimEnd('\') -ieq $InstallDir.TrimEnd('\')) {
    throw "Run install.ps1 from the extracted release zip, not from the install folder."
}
# Before anything is changed, so a version that can't run never replaces one that does.
$version = Get-ProgramVersion (Join-Path $SourceDir "mirrorpilot.exe")

# 1. Program files. Old files set aside by an earlier update go first (ones still in use
#    stay until the next time).
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Get-ChildItem -LiteralPath $InstallDir -Filter "*.old-*" -File -ErrorAction SilentlyContinue |
    ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue }
$stamp = Get-Date -Format "yyyyMMddHHmmss"
foreach ($f in $Programs) {
    $dest = Join-Path $InstallDir $f
    $aside = $null
    if ($Update -and (Test-Path -LiteralPath $dest)) {
        # A running program can't be overwritten but can be renamed.
        $aside = "$dest.old-$stamp"
        Move-Item -LiteralPath $dest -Destination $aside -Force
    }
    try {
        Copy-Item (Join-Path $SourceDir $f) $dest -Force
    } catch {
        if ($aside) { Move-Item -LiteralPath $aside -Destination $dest -Force -ErrorAction SilentlyContinue }
        throw
    }
    if ($aside) { Remove-Item -LiteralPath $aside -Force -ErrorAction SilentlyContinue }
}
$uninstallSrc = Join-Path $PSScriptRoot "uninstall.ps1"
if (Test-Path $uninstallSrc) {
    Copy-Item $uninstallSrc (Join-Path $InstallDir "uninstall.ps1") -Force
}
Write-Host "Installed MirrorPilot to: $InstallDir"

# 2. Shortcuts (the icon is built into mirrorpilot-gui.exe).
$Gui = Join-Path $InstallDir "mirrorpilot-gui.exe"
$shell = New-Object -ComObject WScript.Shell
$targets = @($StartMenuDir)
$desktopLnk = Join-Path $DesktopDir "MirrorPilot.lnk"
if (-not $NoDesktopShortcut -and (-not $Update -or (Test-Path $desktopLnk))) { $targets += $DesktopDir }
foreach ($dir in $targets) {
    if (-not (Test-Path $dir)) { continue }
    $lnk = Join-Path $dir "MirrorPilot.lnk"
    $s = $shell.CreateShortcut($lnk)
    $s.TargetPath = $Gui
    $s.WorkingDirectory = $InstallDir
    $s.IconLocation = "$Gui,0"
    $s.Description = "MirrorPilot - Mirror. Control. Automate."
    $s.Save()
    Write-Host "Created shortcut: $lnk"
}

# 3. Retire the ADB Mirror 0.7 program files (never data) and its shortcuts.
$removeFromPath = @()
if (-not $KeepLegacyProgramFiles -and (Test-Path $LegacyDir)) {
    foreach ($f in $LegacyProgramFiles) {
        $p = Join-Path $LegacyDir $f
        if (Test-Path $p -PathType Leaf) {
            Remove-Item $p -Force
            Write-Host "Removed old program file: $p"
        }
    }
    foreach ($dir in @($DesktopDir, $StartMenuDir)) {
        $lnk = Join-Path $dir "ADB Mirror.lnk"
        if ((Test-Path $lnk) -and ((Get-ShortcutTarget $lnk) -like "$LegacyDir\*")) {
            Remove-Item $lnk -Force
            Write-Host "Removed old shortcut: $lnk"
        }
    }
    # The data folder no longer holds programs, so it leaves PATH.
    if (-not (Get-ChildItem $LegacyDir -Filter *.exe -File -ErrorAction SilentlyContinue)) {
        $removeFromPath += $LegacyDir
    }
}

# 4. User PATH: add the program folder, drop the old one.
if (-not $NoPathUpdate) {
    $old = Get-UserPath
    $new = Update-PathString $old.Value $InstallDir $removeFromPath
    if ($new -cne $old.Value) {
        Set-UserPath $new $old.Kind
        Write-Host "Updated your PATH (open a new terminal to use 'mirrorpilot')."
    }
}

# 5. Settings > Apps entry.
if (-not $NoUninstallEntry) {
    $sizeKb = [int](((Get-ChildItem $InstallDir -File | Measure-Object Length -Sum).Sum) / 1KB)
    New-Item -Path $UninstallKey -Force | Out-Null
    $values = @{
        DisplayName     = "MirrorPilot"
        DisplayVersion  = $version
        Publisher       = "Kokfu"
        InstallLocation = $InstallDir
        DisplayIcon     = "$Gui,0"
        UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$InstallDir\uninstall.ps1`""
        URLInfoAbout    = "https://github.com/Kokfu/mirrorpilot"
    }
    foreach ($k in $values.Keys) { Set-ItemProperty -Path $UninstallKey -Name $k -Value $values[$k] }
    foreach ($k in "NoModify", "NoRepair") { Set-ItemProperty -Path $UninstallKey -Name $k -Value 1 -Type DWord }
    Set-ItemProperty -Path $UninstallKey -Name EstimatedSize -Value $sizeKb -Type DWord
}

Write-Host "Done. Start MirrorPilot from the Start menu, or run 'mirrorpilot' in a new terminal."
