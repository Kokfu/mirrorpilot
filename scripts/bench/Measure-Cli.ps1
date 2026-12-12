# Latency and adb process count of CLI commands and MCP tool calls with 3 made-up
# phones (fake adb from scripts/demo, throwaway profile; no real phone is touched).
#
#   .\scripts\bench\Measure-Cli.ps1 -CliPath target\release\mirrorpilot.exe
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $CliPath,
    [string] $ToolsDir,
    [int] $Phones = 3,
    [int] $Samples = 9,
    [string] $RealAdb,
    [string] $Serial = 'emulator-5554'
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
$root = Join-Path ([IO.Path]::GetTempPath()) ("mp-cli-" + [Guid]::NewGuid())
[void][IO.Directory]::CreateDirectory($root)
$log = Join-Path $root 'adb.log'
function New-Info([string] $arguments, [switch] $Interactive) {
    $i = New-Object System.Diagnostics.ProcessStartInfo
    $i.FileName = (Resolve-Path $CliPath).Path
    $i.Arguments = $arguments
    $i.UseShellExecute = $false
    $i.CreateNoWindow = $true
    $i.RedirectStandardOutput = $true
    $i.RedirectStandardError = $true
    if ($Interactive) { $i.RedirectStandardInput = $true }
    $i.WorkingDirectory = $root
    foreach ($k in 'LOCALAPPDATA','APPDATA','USERPROFILE') { $i.EnvironmentVariables[$k] = $root }
    $i.EnvironmentVariables['PATH'] = "$ToolsDir;$([Environment]::SystemDirectory)"
    $i.EnvironmentVariables['ADB_PATH'] = $(if ($RealAdb) { $RealAdb } else { Join-Path $ToolsDir 'adb.exe' })
    $i.EnvironmentVariables['SCRCPY_PATH'] = Join-Path $ToolsDir 'scrcpy.exe'
    $i.EnvironmentVariables['MP_DEMO_PHONES'] = "$Phones"
    $i.EnvironmentVariables['MP_ADB_LOG'] = $log
    return $i
}
function Get-Median([double[]] $v) { $s = @($v | Sort-Object); $m = [int][Math]::Floor($s.Count / 2); if ($s.Count % 2) { $s[$m] } else { ($s[$m-1] + $s[$m]) / 2 } }
function Count-Log { if (Test-Path $log) { @(Get-Content $log | Where-Object { $_ -match '^\d{13} ' }).Count } else { 0 } }

$result = [ordered]@{}
try {
    if (-not $RealAdb) {
        foreach ($cmd in '--version', 'list --json', 'status --json', 'broadcast --json tap 0.5 0.5', 'current-app --json') {
            $times = @(); $spawns = @()
            for ($t = 0; $t -le $Samples; $t++) {
                $before = Count-Log
                $sw = [Diagnostics.Stopwatch]::StartNew()
                $p = [Diagnostics.Process]::Start((New-Info $cmd))
                $null = $p.StandardOutput.ReadToEnd(); $null = $p.StandardError.ReadToEnd()
                $p.WaitForExit()
                $ms = $sw.Elapsed.TotalMilliseconds
                if ($t -gt 0) { $times += $ms; $spawns += ((Count-Log) - $before) }
            }
            $result[$cmd] = [ordered]@{ median_ms = [Math]::Round((Get-Median $times), 1); adb_spawns = (Get-Median $spawns) }
        }
    }
    # Agents start paused in a fresh profile: resume them (isolated profile only).
    $u = [Diagnostics.Process]::Start((New-Info 'agent-pause off')); $null = $u.StandardOutput.ReadToEnd(); $u.WaitForExit()
    # MCP: one server, N calls per tool, timing request -> response line.
    $p = [Diagnostics.Process]::Start((New-Info 'mcp' -Interactive))
    $id = 0
    function Invoke-Rpc($method, $params) {
        $script:id++
        $req = @{ jsonrpc = '2.0'; id = $script:id; method = $method; params = $params } | ConvertTo-Json -Depth 6 -Compress
        $sw = [Diagnostics.Stopwatch]::StartNew()
        $p.StandardInput.WriteLine($req); $p.StandardInput.Flush()
        while ($true) { $line = $p.StandardOutput.ReadLine(); if ($null -eq $line) { throw 'mcp closed' }; if ($line -match "`"id`":\s*$($script:id)\b") { break } }
        return @($sw.Elapsed.TotalMilliseconds, $line)
    }
    $null = Invoke-Rpc 'initialize' @{ protocolVersion = '2024-11-05'; capabilities = @{}; clientInfo = @{ name = 'bench'; version = '1' } }
    $p.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized"}')
    $calls = if ($RealAdb) {
        [ordered]@{ "tap_position(serial)" = @{ name = 'tap_position'; arguments = @{ nx = 0.5; ny = 0.95; serials = @($Serial) } } }
    } else {
        [ordered]@{
            'tools/list' = $null
            'list_devices' = @{ name = 'list_devices'; arguments = @{} }
            'get_status' = @{ name = 'get_status'; arguments = @{} }
            'tap_position(serials)' = @{ name = 'tap_position'; arguments = @{ nx = 0.5; ny = 0.5; serials = @('DEMO7F3A21') } }
            'tap_position(all)' = @{ name = 'tap_position'; arguments = @{ nx = 0.5; ny = 0.5 } }
            'current_app(serial)' = @{ name = 'current_app'; arguments = @{ serial = 'DEMO7F3A21' } }
        }
    }
    foreach ($k in $calls.Keys) {
        $times = @(); $spawns = @(); $last = ''; $first = 0; $firstSpawns = 0
        for ($t = 0; $t -le $Samples; $t++) {
            $before = Count-Log
            if ($k -eq 'tools/list') { $r = Invoke-Rpc 'tools/list' @{} } else { $r = Invoke-Rpc 'tools/call' $calls[$k] }
            $last = $r[1]
            if ($t -eq 0) { $first = $r[0]; $firstSpawns = (Count-Log) - $before }
            if ($t -gt 0) { $times += $r[0]; $spawns += ((Count-Log) - $before) }
        }
        $result["mcp $k"] = [ordered]@{ median_ms = [Math]::Round((Get-Median $times), 1); first_ms = [Math]::Round($first, 1); first_adb_spawns = $firstSpawns; adb_spawns = (Get-Median $spawns); sample = $last.Substring(0, [Math]::Min(160, $last.Length)) }
    }
    $p.StandardInput.Close(); if (!$p.WaitForExit(3000)) { $p.Kill() }
    $result | ConvertTo-Json -Depth 4
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
