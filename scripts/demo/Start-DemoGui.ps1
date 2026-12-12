# Starts the MirrorPilot desktop app with three made-up phones, for README screenshots.
# Nothing here touches your real phones, settings or app data:
#   - adb/scrcpy are tiny stand-ins (fake_adb.rs / fake_scrcpy.rs) that report demo phones;
#   - LOCALAPPDATA/APPDATA/USERPROFILE point at a throwaway profile under -DemoRoot.
# Close any running MirrorPilot / ADB Mirror window first (only one copy can run).
#
#   .\scripts\demo\Start-DemoGui.ps1                    # 3 phones, 2 on Wi-Fi + 1 USB
#   .\scripts\demo\Start-DemoGui.ps1 -Phones 0 -Fresh   # first-run guide, tools found, no phone yet
#   .\scripts\demo\Start-DemoGui.ps1 -NoTools -Fresh    # first-run guide, step 1 (tools missing)
#   .\scripts\demo\Start-DemoGui.ps1 -Windows           # mirrors open made-up phone windows (for One window)
[CmdletBinding()]
param(
    [string] $DemoRoot = (Join-Path ([IO.Path]::GetTempPath()) 'mirrorpilot-demo'),
    [ValidateRange(0, 3)][int] $Phones = 3,
    [switch] $Unauthorized,
    [switch] $NoTools,
    # Mirrors open a window with a made-up home screen, as real scrcpy would.
    [switch] $Windows,
    [switch] $Fresh
)
$ErrorActionPreference = 'Stop'
$repo = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$release = Join-Path $repo 'target\release'

function Find-Exe([string[]] $names) {
    foreach ($n in $names) { $p = Join-Path $release $n; if (Test-Path $p) { return $p } }
    throw "Build first: cargo build --release (looked for $($names -join ', '))"
}
$gui = Find-Exe @('mirrorpilot-gui.exe', 'adb-mirror-gui.exe')
$cli = Find-Exe @('mirrorpilot.exe', 'adb-mirror.exe')

$app = Join-Path $DemoRoot 'MirrorPilot'
$tools = Join-Path $DemoRoot 'platform-tools'
$userHome = Join-Path $DemoRoot 'Users\demo'
$local = Join-Path $userHome 'AppData\Local'
$roaming = Join-Path $userHome 'AppData\Roaming'
if ($Fresh -and (Test-Path $userHome)) { Remove-Item -Recurse -Force $userHome }
foreach ($d in $app, $tools, $local, $roaming) { [void][IO.Directory]::CreateDirectory($d) }

# The app shows its own folder on the AI Agents page, so run copies from a neutral path.
Copy-Item $gui, $cli $app -Force
foreach ($pair in @(@('fake_adb.rs', 'adb.exe'), @('fake_scrcpy.rs', 'scrcpy.exe'))) {
    $src = Join-Path $PSScriptRoot $pair[0]; $out = Join-Path $tools $pair[1]
    if (!(Test-Path $out) -or (Get-Item $src).LastWriteTime -gt (Get-Item $out).LastWriteTime) {
        & rustc -O $src -o $out
        if ($LASTEXITCODE -ne 0) { throw "rustc failed for $src" }
    }
}

function New-Info([string] $exe, [string] $arguments = '') {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $exe
    $info.Arguments = $arguments
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $app
    $info.EnvironmentVariables['LOCALAPPDATA'] = $local
    $info.EnvironmentVariables['APPDATA'] = $roaming
    $info.EnvironmentVariables['USERPROFILE'] = $userHome
    $info.EnvironmentVariables['PATH'] = "$app;$([Environment]::SystemDirectory)"
    $info.EnvironmentVariables['MP_DEMO_PHONES'] = "$Phones"
    $info.EnvironmentVariables['MP_DEMO_UNAUTHORIZED'] = $(if ($Unauthorized) { '1' } else { '0' })
    $info.EnvironmentVariables['MP_DEMO_SCRCPY_WINDOW'] = $(if ($Windows) { '1' } else { '0' })
    if ($NoTools) {
        $info.EnvironmentVariables.Remove('ADB_PATH'); $info.EnvironmentVariables.Remove('SCRCPY_PATH')
    } else {
        $info.EnvironmentVariables['ADB_PATH'] = Join-Path $tools 'adb.exe'
        $info.EnvironmentVariables['SCRCPY_PATH'] = Join-Path $tools 'scrcpy.exe'
    }
    return $info
}

# Seed nicknames and two automations once per profile.
$cliCopy = Join-Path $app (Split-Path $cli -Leaf)
$dataDirs = Get-ChildItem $local -Directory -ErrorAction SilentlyContinue
if ($Phones -gt 0 -and !$NoTools -and !($dataDirs | Where-Object { Test-Path (Join-Path $_.FullName 'automations.json') })) {
    $names = @{ '192.168.1.41:5555' = 'Test phone A'; '192.168.1.42:5555' = 'Test phone B'; 'DEMO7F3A21' = 'Bench phone' }
    foreach ($serial in $names.Keys) {
        $p = [Diagnostics.Process]::Start((New-Info $cliCopy "rename $serial `"$($names[$serial])`" --json"))
        $p.WaitForExit()
    }
    $dataDir = (Get-ChildItem $local -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'config.json') } | Select-Object -First 1).FullName
    $store = @{ automations = @(
        @{ id = 'demo-morning-check'; name = 'Morning app check'; description = 'Unlock every phone, open the app under test, claim the reward where there is one, and save a screenshot.'
           repeat = 1; schedule_mins = 60; excluded_serials = @()
           steps = @(@{ kind = 'unlock'; pin = '' }, @{ kind = 'launch_app'; package = 'com.android.settings' },
                     @{ kind = 'if_text_tap'; query = 'Not now'; exact = $false },
                     @{ kind = 'if_image'; image = 'claim-reward'; wait_secs = 3 },
                     @{ kind = 'tap_image'; image = 'claim-reward'; timeout_secs = 5; optional = $true; min_score = 0.9 },
                     @{ kind = 'else' }, @{ kind = 'press_key'; keycode = 'BACK' }, @{ kind = 'end_if' },
                     @{ kind = 'wait_image_gone'; image = 'loading-circle'; timeout_secs = 10; optional = $true },
                     @{ kind = 'tap_image'; image = 'start-button'; timeout_secs = 10; optional = $true },
                     @{ kind = 'screenshot' }) },
        @{ id = 'demo-browse'; name = 'Open a website and scroll'; description = 'Opens a page in Chrome on every phone, waits for it to load and scrolls twice.'
           repeat = 1; schedule_mins = 0; excluded_serials = @()
           steps = @(@{ kind = 'unlock'; pin = '' }, @{ kind = 'open_url'; url = 'https://en.m.wikipedia.org/wiki/Android_(operating_system)'; browser = 'chrome' },
                     @{ kind = 'wait_text'; query = 'Android'; timeout_secs = 15 }, @{ kind = 'scroll'; direction = 'up' }, @{ kind = 'scroll'; direction = 'up' }) },
        @{ id = 'demo-home'; name = 'Back to the home screen'; description = 'Closes the app under test and leaves every phone on its home screen.'
           repeat = 1; schedule_mins = 0; excluded_serials = @()
           steps = @(@{ kind = 'press_key'; keycode = 'BACK' }, @{ kind = 'press_key'; keycode = 'HOME' }, @{ kind = 'wait'; ms = 800 },
                     @{ kind = 'wait_text'; query = 'Settings'; timeout_secs = 5 }) }
    ) }
    # A drawn "Start" button for the Tap picture step (made up, no phone screenshot).
    Add-Type -AssemblyName System.Drawing
    $pics = Join-Path $dataDir 'pictures'; [void][IO.Directory]::CreateDirectory($pics)
    $bmp = New-Object Drawing.Bitmap 180, 64; $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.Clear([Drawing.Color]::White)
    $g.FillRectangle((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(40, 40, 40))), 8, 8, 164, 48)
    $g.DrawString('START', (New-Object Drawing.Font('Segoe UI', [single]18, [Drawing.FontStyle]::Bold)), [Drawing.Brushes]::White, 46, 14)
    $bmp.Save((Join-Path $pics 'start-button.png'), [Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()
    # More made-up pictures for the If step and the Pictures window ('old-banner' is used by no automation).
    $font = New-Object Drawing.Font('Segoe UI', [single]14, [Drawing.FontStyle]::Bold)
    foreach ($pic in @(@('claim-reward', 'CLAIM', [Drawing.Color]::FromArgb(46, 160, 67)), @('old-banner', 'SALE', [Drawing.Color]::FromArgb(200, 60, 60)))) {
        $bmp = New-Object Drawing.Bitmap 150, 56; $g = [Drawing.Graphics]::FromImage($bmp)
        $g.SmoothingMode = 'AntiAlias'; $g.Clear([Drawing.Color]::White)
        $g.FillRectangle((New-Object Drawing.SolidBrush $pic[2]), 6, 6, 138, 44)
        $g.DrawString($pic[1], $font, [Drawing.Brushes]::White, 40, 14)
        $bmp.Save((Join-Path $pics "$($pic[0]).png"), [Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()
    }
    $bmp = New-Object Drawing.Bitmap 72, 72; $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.Clear([Drawing.Color]::White)
    $g.DrawArc((New-Object Drawing.Pen ([Drawing.Color]::FromArgb(30, 120, 220)), 8), 12, 12, 48, 48, 0, 270)
    $bmp.Save((Join-Path $pics 'loading-circle.png'), [Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()
    # A small game key set (W/A/S/D movement pad held down, Space taps a button).
    $keys = @{ active = 0; profiles = @(@{ name = 'Racing demo'; binds = @(
        @{ vk = 87; label = 'W'; nx = 0.18; ny = 0.72; hold = $true; landscape = $false },
        @{ vk = 65; label = 'A'; nx = 0.10; ny = 0.80; hold = $true; landscape = $false },
        @{ vk = 68; label = 'D'; nx = 0.26; ny = 0.80; hold = $true; landscape = $false },
        @{ vk = 32; label = 'Space'; nx = 0.82; ny = 0.78; hold = $false; landscape = $false }) }) }
    [IO.File]::WriteAllText((Join-Path $dataDir 'keymaps.json'), ($keys | ConvertTo-Json -Depth 6), (New-Object Text.UTF8Encoding $false))
    # No BOM: the app's JSON reader rejects one.
    [IO.File]::WriteAllText((Join-Path $dataDir 'automations.json'), ($store | ConvertTo-Json -Depth 6), (New-Object Text.UTF8Encoding $false))
}

$guiCopy = Join-Path $app (Split-Path $gui -Leaf)
$proc = [Diagnostics.Process]::Start((New-Info $guiCopy))
"Started demo GUI (pid $($proc.Id)) with $Phones demo phone(s). Profile: $userHome"
