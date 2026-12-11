# Idle cost of the desktop app with 0-3 made-up phones: CPU, memory, threads and how
# many adb processes it starts per second. Uses the fake adb/scrcpy from scripts/demo
# (MP_ADB_LOG counts the calls) and a throwaway profile, so no real phone or app data
# is touched. Close any running MirrorPilot window first (only one copy can run).
#
#   .\scripts\bench\Measure-Idle.ps1 -GuiPath target\release\mirrorpilot-gui.exe -Phones 3
#   ... -Minimize    # measure with the window minimized (unfocused)
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $GuiPath,
    [string] $ToolsDir,
    [ValidateRange(0, 3)][int] $Phones = 0,
    [int] $WarmupSeconds = 5,
    [int] $Seconds = 30,
    [switch] $Minimize
)
$ErrorActionPreference = 'Stop'

# The fake adb/scrcpy from scripts/demo, built once into target\bench-tools.
function Get-BenchTools {
    $repo = Resolve-Path (Join-Path $PSScriptRoot '..\..')
    $dir = Join-Path $repo 'target\bench-tools'
    [void][IO.Directory]::CreateDirectory($dir)
    foreach ($pair in @(@('fake_adb.rs', 'adb.exe'), @('fake_scrcpy.rs', 'scrcpy.exe'))) {
        $src = Join-Path $repo "scripts\demo\$($pair[0])"; $out = Join-Path $dir $pair[1]
        if (!(Test-Path $out) -or (Get-Item $src).LastWriteTime -gt (Get-Item $out).LastWriteTime) {
            & rustc -O $src -o $out
            if ($LASTEXITCODE -ne 0) { throw "rustc failed for $src" }
        }
    }
    return $dir
}
if (!$ToolsDir) { $ToolsDir = Get-BenchTools }
if (Get-Process -Name 'adb-mirror-gui','mirrorpilot-gui' -ErrorAction SilentlyContinue) { throw 'A MirrorPilot GUI is already running.' }
$root = Join-Path ([IO.Path]::GetTempPath()) ("mp-idle-" + [Guid]::NewGuid())
[void][IO.Directory]::CreateDirectory($root)
$log = Join-Path $root 'adb.log'
$info = New-Object System.Diagnostics.ProcessStartInfo
$info.FileName = (Resolve-Path $GuiPath).Path
$info.UseShellExecute = $false
$info.WorkingDirectory = $root
foreach ($k in 'LOCALAPPDATA','APPDATA','USERPROFILE') { $info.EnvironmentVariables[$k] = $root }
$info.EnvironmentVariables['PATH'] = "$ToolsDir;$([Environment]::SystemDirectory)"
$info.EnvironmentVariables['ADB_PATH'] = Join-Path $ToolsDir 'adb.exe'
$info.EnvironmentVariables['SCRCPY_PATH'] = Join-Path $ToolsDir 'scrcpy.exe'
$info.EnvironmentVariables['MP_DEMO_PHONES'] = "$Phones"
$info.EnvironmentVariables['MP_ADB_LOG'] = $log
$p = [Diagnostics.Process]::Start($info)
try {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $p.Refresh()
        if ($p.HasExited) { throw 'GUI exited.' }
        if ($p.MainWindowHandle -ne [IntPtr]::Zero -and $p.WaitForInputIdle(5)) { break }
        if ($sw.ElapsedMilliseconds -gt 10000) { throw 'no window' }
        Start-Sleep -Milliseconds 10
    }
    if ($Minimize) {
        Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr h, int c);'
        [void][W.U]::ShowWindow($p.MainWindowHandle, 6)
    }
    Start-Sleep -Seconds $WarmupSeconds
    $p.Refresh()
    $cpu0 = $p.TotalProcessorTime.TotalMilliseconds
    $t0 = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $wall = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $Seconds
    $p.Refresh()
    $cpu1 = $p.TotalProcessorTime.TotalMilliseconds
    $t1 = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $elapsed = $wall.Elapsed.TotalMilliseconds
    $lines = @()
    if (Test-Path $log) { $lines = @(Get-Content $log | Where-Object { $_ -match '^\d{13} ' } | ForEach-Object { $ts, $rest = $_ -split ' ', 2; [pscustomobject]@{ ts = [int64]$ts; cmd = $rest } } | Where-Object { $_.ts -ge $t0 -and $_.ts -le $t1 }) }
    $byCmd = $lines | Group-Object { ($_.cmd -replace '^-s \S+ ', '-s <serial> ') } | Sort-Object Count -Descending | ForEach-Object { [ordered]@{ cmd = $_.Name; count = $_.Count } }
    [ordered]@{
        phones = $Phones
        minimized = [bool]$Minimize
        window_s = [Math]::Round($elapsed / 1000, 1)
        cpu_pct_one_core = [Math]::Round(100 * ($cpu1 - $cpu0) / $elapsed, 2)
        private_mib = [Math]::Round($p.PrivateMemorySize64 / 1MB, 2)
        working_set_mib = [Math]::Round($p.WorkingSet64 / 1MB, 2)
        threads = $p.Threads.Count
        handles = $p.HandleCount
        adb_spawns = $lines.Count
        adb_spawns_per_s = [Math]::Round($lines.Count * 1000 / $elapsed, 3)
        adb_by_cmd = @($byCmd)
    } | ConvertTo-Json -Depth 4
} finally {
    if (!$p.HasExited -and (!$p.CloseMainWindow() -or !$p.WaitForExit(3000))) { $p.Kill(); $p.WaitForExit() }
    Get-Process scrcpy -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$ToolsDir*" } | Stop-Process -Force
    Start-Sleep -Milliseconds 300
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
