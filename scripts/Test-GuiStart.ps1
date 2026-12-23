# Checks that mirrorpilot-gui.exe opens its window on this PC and keeps it open, and says
# whether OpenGL or Direct3D 12 draws it (see src\bin\mirrorpilot-gui\startup.rs). GitHub's
# Windows runners and many Remote Desktop sessions have no OpenGL 2.0, so there this tests
# the Direct3D 12 way.
#
#   powershell -ExecutionPolicy Bypass -File scripts\Test-GuiStart.ps1 [-GuiPath <exe>] [-Shot <png>]
#
# Uses its own empty profile, so it reads and changes no MirrorPilot settings and finds no
# phones. Close MirrorPilot first: only one can run. Exits with code 1 when the check fails.
[CmdletBinding()]
param(
    # Defaults to target\release\mirrorpilot-gui.exe.
    [string] $GuiPath = "",
    # Saves a picture of the window here.
    [string] $Shot = "",
    [ValidateRange(5, 120)][int] $TimeoutSeconds = 40
)

$ErrorActionPreference = "Stop"

if (-not $GuiPath) { $GuiPath = Join-Path (Split-Path -Parent $PSScriptRoot) "target\release\mirrorpilot-gui.exe" }
$GuiPath = (Get-Item -LiteralPath $GuiPath).FullName
if (Get-Process -Name "mirrorpilot-gui", "adb-mirror-gui" -ErrorAction SilentlyContinue) {
    throw "Close MirrorPilot first: only one can run at a time."
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class MpWindow {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr h, int id);
    public static string ClassName(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
    // The text of a message box (its label has the id 0xFFFF).
    public static string BoxText(IntPtr h) { var s = new StringBuilder(4096); GetWindowText(GetDlgItem(h, 0xFFFF), s, 4096); return s.ToString(); }
}
'@

$scratch = Join-Path ([IO.Path]::GetTempPath()) ("mirrorpilot-gui-test-" + [Guid]::NewGuid().ToString("N"))
[void][IO.Directory]::CreateDirectory($scratch)
$failure = ""
$gui = $null
try {
    $info = New-Object System.Diagnostics.ProcessStartInfo $GuiPath
    $info.UseShellExecute = $false
    # Not the scratch folder: a program that just closed can still hold its working folder.
    $info.WorkingDirectory = Split-Path -Parent $GuiPath
    foreach ($name in "LOCALAPPDATA", "APPDATA", "USERPROFILE") { $info.EnvironmentVariables[$name] = $scratch }
    $info.EnvironmentVariables["PATH"] = [Environment]::SystemDirectory
    foreach ($name in "ADB_PATH", "SCRCPY_PATH") { $info.EnvironmentVariables.Remove($name) }

    $clock = [Diagnostics.Stopwatch]::StartNew()
    $gui = [Diagnostics.Process]::Start($info)
    while (-not $failure) {
        $gui.Refresh()
        if ($gui.HasExited) {
            $failure = "it closed with code $($gui.ExitCode) before opening a window"
        } elseif ($gui.MainWindowHandle -ne [IntPtr]::Zero) {
            break
        } elseif ($clock.Elapsed.TotalSeconds -gt $TimeoutSeconds) {
            $failure = "no window after $TimeoutSeconds seconds"
        } else {
            Start-Sleep -Milliseconds 50
        }
    }
    if (-not $failure) {
        $opened = $clock.ElapsedMilliseconds
        # #32770 is the class of message boxes.
        if ([MpWindow]::ClassName($gui.MainWindowHandle) -eq "#32770") {
            $failure = "it shows this message: " + [MpWindow]::BoxText($gui.MainWindowHandle)
        } else {
            Start-Sleep -Seconds 4
            $gui.Refresh()
            if ($gui.HasExited) {
                $failure = "its window closed by itself with code $($gui.ExitCode)"
            } elseif ([MpWindow]::ClassName($gui.MainWindowHandle) -eq "#32770") {
                $failure = "it shows this message: " + [MpWindow]::BoxText($gui.MainWindowHandle)
            } elseif (-not $gui.Responding) {
                $failure = "its window doesn't respond"
            } elseif ($Shot) {
                & (Join-Path $PSScriptRoot "demo\Save-WindowShot.ps1") -Out $Shot -ProcessId $gui.Id -Width 0
            }
        }
    }

    $log = Join-Path $scratch "adb-mirror\logs\app.log"
    $lines = @(if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Encoding UTF8 })
    $lines | ForEach-Object { Write-Host "  app.log: $_" }
    if (-not $failure) {
        $way = if ($lines -match "Drawing the window with Direct3D 12") { "Direct3D 12" } else { "OpenGL" }
        $memory = [Math]::Round($gui.PrivateMemorySize64 / 1MB, 1)
        Write-Host "OK       the window opened after $opened ms with $way ($memory MiB private memory)"
    }
} finally {
    if ($gui) {
        if (-not $gui.HasExited -and (-not $gui.CloseMainWindow() -or -not $gui.WaitForExit(5000))) {
            $gui.Kill()
            $gui.WaitForExit()
        }
        $gui.Dispose()
    }
    # Only the uniquely named folder made above.
    Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failure) {
    Write-Host "FAILED   mirrorpilot-gui.exe: $failure"
    exit 1
}
