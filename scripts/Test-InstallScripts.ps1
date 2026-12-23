# Tests install.ps1 and uninstall.ps1: how they change the user PATH, and what happens when
# MirrorPilot can't start on this PC.
#
#   powershell -ExecutionPolicy Bypass -File scripts\Test-InstallScripts.ps1
#
# Needs Windows PowerShell 5.1 (it compiles small stand-in programs), not a MirrorPilot build.
# Your own PATH, shortcuts, Settings > Apps entry and MirrorPilot install are not touched:
# files go to target\tmp, and PATH is a value in a throwaway registry key,
# HKCU\Software\MirrorPilotTest-<process id>. Exits with code 1 when a check fails.
[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"
if ($PSVersionTable.PSEdition -eq "Core") { throw "Run this with Windows PowerShell (powershell.exe), not pwsh." }

$Root = Split-Path -Parent $PSScriptRoot
$Base = Join-Path $Root "target\tmp\install-scripts-$PID"
$TestKey = "Software\MirrorPilotTest-$PID"
$Install = Join-Path $Base "inst"
$Raw = [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
$script:Failed = 0

function Assert-Equal($Got, $Want, [string] $What) {
    if ($Got -ceq $Want) {
        Write-Host "ok      $What"
    } else {
        Write-Host "FAILED  $What`n          want: $Want`n          got:  $Got"
        $script:Failed++
    }
}

function Get-TestPath([string] $SubKey = $TestKey) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($SubKey)
    if (-not $key) { return "(no key)" }
    try {
        if ($null -eq $key.GetValue("Path")) { return "(none)" }
        return "$($key.GetValueKind('Path')): $($key.GetValue('Path', '', $Raw))"
    } finally { $key.Close() }
}

function Set-TestPath([string] $Value, [string] $Kind = "ExpandString") {
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($TestKey)
    try { $key.SetValue("Path", $Value, [Microsoft.Win32.RegistryValueKind] $Kind) } finally { $key.Close() }
}

# Runs a script in its own powershell.exe, as users and updates do, while this process keeps
# answering window messages (to see the "environment changed" one).
function Invoke-Script([string] $Script, [string[]] $Arguments) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
    $info.Arguments = (@("-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", $Script) + $Arguments |
        ForEach-Object { '"' + $_ + '"' }) -join ' '
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $Listener.Count = 0
    $p = [Diagnostics.Process]::Start($info)
    $out = $p.StandardOutput.ReadToEndAsync()
    $err = $p.StandardError.ReadToEndAsync()
    while (-not $p.WaitForExit(20)) { [Windows.Forms.Application]::DoEvents() }
    [Windows.Forms.Application]::DoEvents()
    # PowerShell wraps long error messages; undo that to search them.
    return [pscustomobject]@{ Code = $p.ExitCode; Out = $out.Result; Err = ($err.Result -replace '\s+', ' '); Broadcasts = $Listener.Count }
}

$Folders = @("-DesktopDir", "$Base\desktop", "-StartMenuDir", "$Base\start", "-NoUninstallEntry", "-EnvironmentKey", $TestKey)
function Invoke-Install([string] $Release) {
    Invoke-Script (Join-Path $Release "install.ps1") (@("-InstallDir", $Install, "-LegacyDir", "$Base\legacy") + $Folders)
}
function Invoke-Uninstall {
    Invoke-Script (Join-Path $Root "uninstall.ps1") (@("-InstallDir", $Install, "-KeepData", "-DataDir", "$Base\legacy", "-WindowStateDir", "$Base\state") + $Folders)
}

# A release folder whose programs are all a stand-in with this Main body.
function New-TestRelease([string] $Name, [string] $Body) {
    $dir = Join-Path $Base $Name
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $exe = Join-Path $dir "mirrorpilot.exe"
    Add-Type -OutputType ConsoleApplication -OutputAssembly $exe -TypeDefinition "public class StandIn_$Name { public static int Main() { $Body } }"
    foreach ($other in "mirrorpilot-gui.exe", "adb-mirror.exe", "adb-mirror-gui.exe") { Copy-Item $exe (Join-Path $dir $other) }
    Copy-Item (Join-Path $Root "install.ps1"), (Join-Path $Root "uninstall.ps1") $dir
    return $dir
}

Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Windows.Forms -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Windows.Forms;
// Counts WM_SETTINGCHANGE "Environment" messages.
public class EnvironmentListener : Form {
    public int Count;
    protected override void WndProc(ref Message m) {
        if (m.Msg == 0x1A && m.LParam != IntPtr.Zero && Marshal.PtrToStringAuto(m.LParam) == "Environment") Count++;
        base.WndProc(ref m);
    }
}
'@
$Listener = New-Object EnvironmentListener
[void] $Listener.Handle # makes the (never shown) window

$realPath = Get-TestPath "Environment"
try {
    foreach ($d in "desktop", "start", "legacy") { New-Item -ItemType Directory -Force -Path (Join-Path $Base $d) | Out-Null }
    $good = New-TestRelease "good" 'System.Console.WriteLine("mirrorpilot 9.9.9"); return 0;'
    $noDll = New-TestRelease "nodll" 'return -1073741515;'
    $silent = New-TestRelease "silent" 'return 0;'
    $garbage = New-TestRelease "garbage" 'return 0;'
    Set-Content -LiteralPath (Join-Path $garbage "mirrorpilot.exe") -Value "not a program" -Encoding ASCII

    # Entries with variables, an unknown variable, a trailing backslash, an empty entry and
    # mixed case all have to survive.
    $mine = '%USERPROFILE%\bin;C:\Tools\;;%MIRRORPILOT_TEST_NOT_SET%\x;%SystemRoot%\Mixed Case'

    Set-TestPath $mine
    $r = Invoke-Install $good
    Assert-Equal $r.Code 0 "install: exit code $($r.Err)"
    Assert-Equal $r.Out.Contains("Done.") $true "install: says Done"
    Assert-Equal (Get-TestPath) "ExpandString: $mine;$Install" "install: PATH entries and type kept, folder added"
    Assert-Equal ($r.Broadcasts -ge 1) $true "install: tells other programs that PATH changed"
    $r = Invoke-Install $good
    Assert-Equal (Get-TestPath) "ExpandString: $mine;$Install" "install again: PATH unchanged"
    Assert-Equal $r.Broadcasts 0 "install again: nothing to tell other programs"
    $r = Invoke-Uninstall
    Assert-Equal $r.Code 0 "uninstall: exit code $($r.Err)"
    Assert-Equal (Get-TestPath) "ExpandString: $mine" "uninstall: PATH back to what it was"
    Assert-Equal ($r.Broadcasts -ge 1) $true "uninstall: tells other programs that PATH changed"

    Set-TestPath 'C:\Tools' "String"
    [void] (Invoke-Install $good)
    Assert-Equal (Get-TestPath) "String: C:\Tools;$Install" "install: a REG_SZ PATH stays REG_SZ"
    [void] (Invoke-Uninstall)
    Assert-Equal (Get-TestPath) "String: C:\Tools" "uninstall: a REG_SZ PATH stays REG_SZ"

    # MirrorPilot's own folders, written with a variable.
    $env:MIRRORPILOT_TEST_BASE = $Base
    Set-TestPath '%USERPROFILE%\bin;%MIRRORPILOT_TEST_BASE%\inst\;%MIRRORPILOT_TEST_BASE%\legacy'
    [void] (Invoke-Install $good)
    Assert-Equal (Get-TestPath) 'ExpandString: %USERPROFILE%\bin;%MIRRORPILOT_TEST_BASE%\inst\' "install: finds its folder behind a variable, drops the ADB Mirror one"
    [void] (Invoke-Uninstall)
    Assert-Equal (Get-TestPath) 'ExpandString: %USERPROFILE%\bin' "uninstall: finds its folder behind a variable"

    [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($TestKey)
    [void] (Invoke-Install $good)
    Assert-Equal (Get-TestPath) "ExpandString: $Install" "install: no PATH yet"
    [void] (Invoke-Uninstall)
    Assert-Equal (Get-TestPath) "(none)" "uninstall: no empty PATH left behind"

    # Programs that can't start: a clear error, and nothing changed, first install or not.
    Set-TestPath $mine
    $cases = @(
        @($noDll, "0xC0000135", "a DLL is missing"),
        @($silent, "didn't report its version", "no version reported"),
        @($garbage, "can't start on this PC", "not a program")
    )
    foreach ($c in $cases) {
        $r = Invoke-Install $c[0]
        Assert-Equal $r.Code 1 "$($c[2]): exit code"
        Assert-Equal $r.Err.Contains($c[1]) $true "$($c[2]): says why ($($r.Err))"
        Assert-Equal $r.Out.Contains("Done.") $false "$($c[2]): doesn't say Done"
        Assert-Equal (Test-Path $Install) $false "$($c[2]): installs nothing"
        Assert-Equal (Get-TestPath) "ExpandString: $mine" "$($c[2]): PATH unchanged"
    }
    [void] (Invoke-Install $good)
    $before = (Get-FileHash (Join-Path $Install "mirrorpilot.exe")).Hash
    $r = Invoke-Install $noDll
    Assert-Equal $r.Code 1 "over a working install: exit code"
    Assert-Equal (Get-FileHash (Join-Path $Install "mirrorpilot.exe")).Hash $before "over a working install: it stays"
} finally {
    $Listener.Dispose()
    [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($TestKey, $false)
    if (Test-Path -LiteralPath $Base) { Remove-Item -LiteralPath $Base -Recurse -Force }
}
Assert-Equal (Get-TestPath "Environment") $realPath "your own PATH is unchanged"

if ($script:Failed -gt 0) {
    Write-Host "$script:Failed check(s) failed."
    exit 1
}
Write-Host "All checks passed."
