# Saves a pixel-exact PNG of the MirrorPilot window (no desktop around it).
#   .\scripts\demo\Save-WindowShot.ps1 -Out docs\assets\screens\devices-dark.png
# The README screens are 1280x721: a 1294x760 window on a 100%-scale monitor, title bar
# cropped (-CropTitle 721). Use -X/-Y to put the window on such a monitor (e.g. -X -1900).
# The window is drawn with PrintWindow, so windows in front of it never end up in the picture.
# The shots in docs\assets\screens are then saved as 256-colour PNGs (Pillow: quantize(256), dithered)
# to keep them small.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Out,
    [string[]] $ProcessName = @('mirrorpilot-gui', 'adb-mirror-gui'),
    # Pick the window by process id (the demo GUI's), when more than one copy could match.
    [int] $ProcessId = 0,
    # Another window of the app instead of its main one, by title (wildcards), e.g. '*All phones*'.
    [string] $WindowTitle = '',
    # Physical pixels. 0 = keep the current size.
    [int] $Width = 1440,
    [int] $Height = 900,
    # Top-left corner of the window, in physical pixels of the virtual screen.
    [int] $X = 40,
    [int] $Y = 30,
    # Keep only the bottom N rows (drops the title bar). 0 = keep everything.
    [int] $CropTitle = 0
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class MpShot {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int ht, uint flags);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);
}
'@
# Physical pixels everywhere. powershell.exe is already system-DPI aware from its manifest, where
# SetProcessDPIAware does nothing and a window on a monitor at another scale gets scaled sizes, so
# switch this thread to per-monitor awareness (-4 = PER_MONITOR_AWARE_V2; Windows 10 1703+).
[void][MpShot]::SetProcessDPIAware()
[void][MpShot]::SetThreadDpiAwarenessContext([IntPtr]-4)
$proc = if ($ProcessId) { Get-Process -Id $ProcessId -ErrorAction SilentlyContinue } else { Get-Process -Name $ProcessName -ErrorAction SilentlyContinue }
$proc = $proc | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
if (!$proc) { throw 'MirrorPilot window not found.' }
$h = $proc.MainWindowHandle
if ($WindowTitle) {
    $found = New-Object System.Collections.ArrayList
    $each = [MpShot+EnumProc] {
        param($w, $l)
        $p = 0; [void][MpShot]::GetWindowThreadProcessId($w, [ref]$p)
        if ($p -eq $proc.Id -and [MpShot]::IsWindowVisible($w)) {
            $sb = New-Object Text.StringBuilder 256; [void][MpShot]::GetWindowText($w, $sb, 256)
            if ($sb.ToString() -like $WindowTitle) { [void]$found.Add($w) }
        }
        $true
    }
    [void][MpShot]::EnumWindows($each, [IntPtr]::Zero)
    if ($found.Count -eq 0) { throw "No MirrorPilot window titled '$WindowTitle'." }
    $h = $found[0]
}
if ([MpShot]::IsIconic($h)) { [void][MpShot]::ShowWindow($h, 9) }   # SW_RESTORE
[void][MpShot]::SetForegroundWindow($h)
if ($Width -gt 0 -and $Height -gt 0) {
    # Same size every time, so screenshots line up; SWP_NOZORDER = 0x4.
    [void][MpShot]::SetWindowPos($h, [IntPtr]::Zero, $X, $Y, $Width, $Height, 0x4)
    Start-Sleep -Milliseconds 600
}
Start-Sleep -Milliseconds 400
$win = New-Object MpShot+RECT
[void][MpShot]::GetWindowRect($h, [ref]$win)
$r = New-Object MpShot+RECT
# DWMWA_EXTENDED_FRAME_BOUNDS = 9: the visible frame, without the invisible resize border.
[void][MpShot]::DwmGetWindowAttribute($h, 9, [ref]$r, [Runtime.InteropServices.Marshal]::SizeOf($r))
# The whole window as the window draws it (PW_RENDERFULLCONTENT = 2), then the visible frame cut out.
$full = New-Object Drawing.Bitmap ($win.R - $win.L), ($win.B - $win.T)
$fg = [Drawing.Graphics]::FromImage($full)
$dc = $fg.GetHdc()
$ok = [MpShot]::PrintWindow($h, $dc, 2)
$fg.ReleaseHdc($dc); $fg.Dispose()
if (!$ok) { $full.Dispose(); throw 'PrintWindow failed.' }
$w = $r.R - $r.L; $ht = $r.B - $r.T
$top = $r.T
if ($CropTitle -gt 0 -and $CropTitle -lt $ht) { $top = $r.B - $CropTitle; $ht = $CropTitle }
$bmp = $full.Clone((New-Object Drawing.Rectangle ($r.L - $win.L), ($top - $win.T), $w, $ht), $full.PixelFormat)
$full.Dispose()
$dir = Split-Path -Parent $Out
if ($dir) { [void][IO.Directory]::CreateDirectory($dir) }
$bmp.Save($Out, [Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
"Saved $Out ($w x $ht)"
