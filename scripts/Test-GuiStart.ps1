# Checks that mirrorpilot-gui.exe opens its window on this PC, draws it again after it was
# minimized and closes normally, and says whether OpenGL or Direct3D 12 draws it (see
# src\bin\mirrorpilot-gui\startup.rs). GitHub's Windows runners and many Remote Desktop
# sessions have no OpenGL 2.0, so there this tests the Direct3D 12 way.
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

Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Text;
public static class MpWindow {
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr h, int id);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr n, StringBuilder s);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);

    // The program's visible window with this title. Process.MainWindowHandle can't be used:
    // it can give the tiny helper window of winit, which is there even without a real one.
    public static IntPtr Find(int pid, string title) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint owner; GetWindowThreadProcessId(h, out owner);
            if (owner != pid || !IsWindowVisible(h)) return true;
            var s = new StringBuilder(256); GetWindowText(h, s, 256);
            if (s.ToString() != title) return true;
            found = h; return false;
        }, IntPtr.Zero);
        return found;
    }
    public static bool IsMessageBox(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString() == "#32770"; }
    // The text of a message box (its label has the id 0xFFFF; WM_GETTEXT works across programs).
    public static string BoxText(IntPtr h) { var s = new StringBuilder(4096); SendMessage(GetDlgItem(h, 0xFFFF), 0x000D, (IntPtr)4096, s); return s.ToString(); }
    public static void Close(IntPtr h) { PostMessage(h, 0x0010, IntPtr.Zero, IntPtr.Zero); }
    // Percentage of the window (sampled, without its edges and title bar) that isn't black.
    public static int Painted(IntPtr h) {
        RECT r; GetWindowRect(h, out r);
        int width = r.R - r.L, height = r.B - r.T, all = 0, lit = 0;
        if (width < 200 || height < 200) return 0;
        using (var b = new Bitmap(width, height)) {
            using (var g = Graphics.FromImage(b)) { var dc = g.GetHdc(); PrintWindow(h, dc, 2); g.ReleaseHdc(dc); }
            for (int y = 60; y < height - 20; y += 9)
                for (int x = 20; x < width - 20; x += 9) { all++; var c = b.GetPixel(x, y); if (c.R + c.G + c.B > 0) lit++; }
        }
        return 100 * lit / all;
    }
}
'@

$scratch = Join-Path ([IO.Path]::GetTempPath()) ("mirrorpilot-gui-test-" + [Guid]::NewGuid().ToString("N"))
[void][IO.Directory]::CreateDirectory($scratch)
$gui = $null

# Throws when the window isn't there, shows an error or isn't drawn.
function Assert-Window([string] $When) {
    if ($gui.HasExited) { throw "it closed by itself with code $($gui.ExitCode) $When" }
    $w = [MpWindow]::Find($gui.Id, "MirrorPilot")
    if ($w -eq [IntPtr]::Zero) { throw "its window is gone $When" }
    if ([MpWindow]::IsMessageBox($w)) { throw "it shows this message ${When}: " + [MpWindow]::BoxText($w) }
    $gui.Refresh()
    if (-not $gui.Responding) { throw "its window doesn't respond $When" }
    $painted = [MpWindow]::Painted($w)
    if ($painted -lt 50) { throw "its window is black $When ($painted% drawn)" }
}

$failure = ""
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
    while (($window = [MpWindow]::Find($gui.Id, "MirrorPilot")) -eq [IntPtr]::Zero) {
        if ($gui.HasExited) { throw "it closed with code $($gui.ExitCode) before opening a window" }
        if ($clock.Elapsed.TotalSeconds -gt $TimeoutSeconds) { throw "no window after $TimeoutSeconds seconds" }
        Start-Sleep -Milliseconds 20
    }
    $opened = $clock.ElapsedMilliseconds
    Start-Sleep -Seconds 3
    Assert-Window "after opening"
    $memory = [Math]::Round($gui.PrivateMemorySize64 / 1MB, 1)
    if ($Shot) {
        & (Join-Path $PSScriptRoot "demo\Save-WindowShot.ps1") -Out $Shot -ProcessId $gui.Id -WindowTitle "MirrorPilot" -Width 0
    }

    [void][MpWindow]::ShowWindow($window, 6)   # SW_MINIMIZE
    Start-Sleep -Seconds 2
    if (-not [MpWindow]::IsIconic($window)) { throw "its window can't be minimized" }
    [void][MpWindow]::ShowWindow($window, 9)   # SW_RESTORE
    Start-Sleep -Seconds 1
    Assert-Window "after it was minimized and restored"

    [MpWindow]::Close($window)
    if (-not $gui.WaitForExit(10000)) { throw "it still runs 10 seconds after its window was closed" }
    if ($gui.ExitCode -ne 0) { throw "it closed with code $($gui.ExitCode)" }
} catch {
    $failure = $_.Exception.Message
} finally {
    if ($gui) {
        if (-not $gui.HasExited) {
            $gui.Kill()
            $gui.WaitForExit()
        }
        $gui.Dispose()
    }
    $log = Join-Path $scratch "adb-mirror\logs\app.log"
    $lines = @(if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Encoding UTF8 })
    # Only the uniquely named folder made above.
    Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
$lines | ForEach-Object { Write-Host "  app.log: $_" }
if ($failure) {
    Write-Host "FAILED   mirrorpilot-gui.exe: $failure"
    exit 1
}
$way = if ($lines -match "Drawing the window with Direct3D 12") { "Direct3D 12" } else { "OpenGL" }
Write-Host "OK       opened after $opened ms with $way ($memory MiB private memory), minimized, restored and closed"
