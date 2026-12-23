# Checks that the built programs don't need the Visual C++ Redistributable: none of them may
# import a C runtime DLL (VCRUNTIME140.dll, MSVCP140.dll, ucrtbase.dll, api-ms-win-crt-*.dll).
# Reads the import tables of the .exe files itself, so it needs no Visual Studio tools and
# never starts the programs.
#
#   powershell -ExecutionPolicy Bypass -File scripts\Test-ExeImports.ps1 [-Dir <folder>]
#
# Exits with code 1 when a program is missing or imports one of those DLLs.
[CmdletBinding()]
param(
    # Defaults to target\release.
    [string] $Dir = ""
)

$ErrorActionPreference = "Stop"

if (-not $Dir) { $Dir = Join-Path (Split-Path -Parent $PSScriptRoot) "target\release" }
$Programs = @("mirrorpilot.exe", "mirrorpilot-gui.exe", "adb-mirror.exe", "adb-mirror-gui.exe")
$RuntimeDlls = '^(vcruntime|msvcp|msvcr|concrt|vcomp|ucrtbase|api-ms-win-crt-)'

# The DLL names in a PE file's import and delay-import tables.
function Get-ImportedDll([string] $Path) {
    $b = [IO.File]::ReadAllBytes($Path)
    $pe = [BitConverter]::ToInt32($b, 0x3C)
    if ([BitConverter]::ToUInt32($b, $pe) -ne 0x4550) { throw "Not a Windows program: $Path" }
    $sectionCount = [BitConverter]::ToUInt16($b, $pe + 6)
    $opt = $pe + 24
    $sections = $opt + [BitConverter]::ToUInt16($b, $pe + 20)
    # Data directories start after the optional header's fixed part (longer in 64-bit files).
    $dirs = if ([BitConverter]::ToUInt16($b, $opt) -eq 0x20B) { $opt + 112 } else { $opt + 96 }

    $toOffset = {
        param([long] $Rva)
        for ($i = 0; $i -lt $sectionCount; $i++) {
            $s = $sections + 40 * $i
            $va = [BitConverter]::ToUInt32($b, $s + 12)
            $size = [BitConverter]::ToUInt32($b, $s + 16)
            if ($Rva -ge $va -and $Rva -lt ($va + $size)) {
                return [int] ($Rva - $va + [BitConverter]::ToUInt32($b, $s + 20))
            }
        }
        throw "Damaged import table: $Path"
    }

    # Directory number, size of one entry, where the entry keeps the DLL name's address.
    foreach ($table in @(@(1, 20, 12), @(13, 32, 4))) {
        $rva = [BitConverter]::ToUInt32($b, $dirs + 8 * $table[0])
        if ($rva -eq 0) { continue }
        $at = & $toOffset $rva
        while ($true) {
            $nameRva = [BitConverter]::ToUInt32($b, $at + $table[2])
            if ($nameRva -eq 0) { break }
            $start = & $toOffset $nameRva
            $end = [Array]::IndexOf($b, [byte] 0, $start)
            [Text.Encoding]::ASCII.GetString($b, $start, $end - $start)
            $at += $table[1]
        }
    }
}

$bad = 0
foreach ($name in $Programs) {
    $path = Join-Path $Dir $name
    if (-not (Test-Path -LiteralPath $path)) {
        Write-Host "MISSING  $path"
        $bad++
        continue
    }
    $dlls = @(Get-ImportedDll $path)
    if ($dlls.Count -eq 0) { throw "No imports found in $path, so it can't be checked." }
    $runtime = @($dlls | Where-Object { $_ -match $RuntimeDlls })
    if ($runtime.Count -gt 0) {
        Write-Host "FAILED   $name needs $($runtime -join ', ')"
        $bad++
    } else {
        Write-Host "OK       $name ($($dlls.Count) DLLs, no C runtime)"
    }
}
if ($bad -gt 0) {
    Write-Host "Build with the C runtime inside: see .cargo\config.toml."
    exit 1
}
