# MirrorPilot updater: updates MirrorPilot to the newest release, or installs it.
#
#   irm https://kokfu.github.io/mirrorpilot/update.ps1 | iex
#
# or, from a downloaded copy:
#
#   powershell -ExecutionPolicy Bypass -File update.ps1 [-InstallDir <folder>] [-Force]
#
# It asks GitHub for the latest release, downloads that release's zip from
# github.com/Kokfu/mirrorpilot/releases, checks it against the SHA-256 published with it, and
# runs the install.ps1 inside. Your phones, names, PINs and automations are kept. Nothing about
# you or your phones is sent. Versions after 0.9.0 do the same from Settings > Updates >
# Update now, or `mirrorpilot update`.
#
# Run as a file, -InstallDir picks the folder (default: where MirrorPilot is installed, or
# %LOCALAPPDATA%\Programs\MirrorPilot), and -Force reinstalls the latest even when you have it.
param(
    [string] $InstallDir = "",
    [switch] $Force,
    # For testing: passed on to install.ps1.
    [string] $DesktopDir = "",
    [string] $StartMenuDir = "",
    [string] $LegacyDir = "",
    [switch] $NoPathUpdate,
    [switch] $NoUninstallEntry,
    # For testing: don't ask about or restart a running MirrorPilot.
    [switch] $NoRestart
)

# In a script block so that, run with `| iex`, nothing but the options above is left behind
# in your PowerShell session, and a failure doesn't close the window.
& {
    $ErrorActionPreference = "Stop"
    # Invoke-WebRequest is many times slower with its progress bar on (Windows PowerShell 5.1).
    $ProgressPreference = "SilentlyContinue"

    $Repo = "Kokfu/mirrorpilot"
    $ApiUrl = "https://api.github.com/repos/$Repo/releases/latest"
    $DownloadPrefix = "https://github.com/$Repo/releases/download/"
    $Headers = @{ "User-Agent" = "MirrorPilot-update-check"; "Accept" = "application/vnd.github+json" }
    $UninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MirrorPilot"
    $RunningNames = @("mirrorpilot", "mirrorpilot-gui", "adb-mirror", "adb-mirror-gui")

    function Get-PlainVersion([string] $Text) {
        $t = ($Text.Trim() -replace '^[vV]', '') -replace '[-+].*$', ''
        $v = $null
        if ([version]::TryParse($t, [ref] $v)) { return $v }
        return $null
    }

    function Get-RunningPrograms([string] $Dir) {
        $prefix = $Dir.TrimEnd('\') + '\'
        @(Get-Process -Name $RunningNames -ErrorAction SilentlyContinue | Where-Object {
            $exe = $null
            try { $exe = $_.Path } catch { }
            $exe -and $exe.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)
        })
    }

    $tmp = $null
    try {
        # GitHub needs TLS 1.2; Windows PowerShell 5.1 doesn't always offer it by itself.
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

        # 1. Where MirrorPilot is, and which version.
        $dir = $InstallDir
        if (-not $dir) {
            $loc = (Get-ItemProperty -Path $UninstallKey -Name InstallLocation -ErrorAction SilentlyContinue).InstallLocation
            $dir = if ($loc) { $loc } else { Join-Path $env:LOCALAPPDATA "Programs\MirrorPilot" }
        }
        $dir = [IO.Path]::GetFullPath($dir).TrimEnd('\')
        $cli = Join-Path $dir "mirrorpilot.exe"
        $installed = $null
        if (Test-Path -LiteralPath $cli) {
            $installed = Get-PlainVersion (((& $cli --version) -split ' ')[-1])
        } elseif (-not $InstallDir) {
            $other = Get-Command mirrorpilot -ErrorAction SilentlyContinue
            if ($other -and $other.Source -like "*\WinGet\*") {
                Write-Host "MirrorPilot was installed with WinGet. Update it with:"
                Write-Host "  winget upgrade Kokfu.MirrorPilot"
                return
            }
        }

        # 2. The latest release.
        Write-Host "Checking GitHub for the latest MirrorPilot..."
        $release = Invoke-RestMethod -Uri $ApiUrl -Headers $Headers -UseBasicParsing -TimeoutSec 30
        $tag = [string] $release.tag_name
        $latest = Get-PlainVersion $tag
        if (-not $latest) { throw "GitHub's reply had no version number." }
        if ($installed -and $installed -ge $latest -and -not $Force) {
            Write-Host "MirrorPilot $installed is installed: you're up to date." -ForegroundColor Green
            return
        }
        $zipAsset = $null
        foreach ($name in @("mirrorpilot-$tag-windows-x64.zip", "mirrorpilot-windows-x64.zip")) {
            $zipAsset = @($release.assets | Where-Object { $_.name -eq $name }) | Select-Object -First 1
            if ($zipAsset) { break }
        }
        if (-not $zipAsset) { throw "The $tag release has no Windows zip yet. Try again in a few minutes." }
        $shaAsset = @($release.assets | Where-Object { $_.name -eq ($zipAsset.name + ".sha256") }) | Select-Object -First 1
        if (-not $shaAsset) { throw "The $tag release has no SHA-256 file, so its zip can't be checked." }
        foreach ($u in @($zipAsset.browser_download_url, $shaAsset.browser_download_url)) {
            if (-not ([string] $u).StartsWith($DownloadPrefix) -or $u -match '[^A-Za-z0-9/:._+-]') {
                throw "GitHub's reply had an unexpected download link ($u)."
            }
        }

        # 3. Download and check.
        if ($installed) { Write-Host "Updating MirrorPilot $installed to $latest..." } else { Write-Host "Installing MirrorPilot $latest..." }
        $tmp = Join-Path ([IO.Path]::GetTempPath()) ("mirrorpilot-update-" + [guid]::NewGuid().ToString("N"))
        New-Item -ItemType Directory -Path $tmp | Out-Null
        $zip = Join-Path $tmp $zipAsset.name
        $shaFile = "$zip.sha256"
        Invoke-WebRequest -Uri $zipAsset.browser_download_url -OutFile $zip -Headers @{ "User-Agent" = $Headers["User-Agent"] } -UseBasicParsing -TimeoutSec 300
        Invoke-WebRequest -Uri $shaAsset.browser_download_url -OutFile $shaFile -Headers @{ "User-Agent" = $Headers["User-Agent"] } -UseBasicParsing -TimeoutSec 30
        $want = ((Get-Content -LiteralPath $shaFile -Raw).Trim() -split '\s+')[0]
        $got = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
        if ($want -notmatch '^[0-9A-Fa-f]{64}$' -or $got -ine $want) {
            throw "The download doesn't match its published SHA-256, so it wasn't installed. Try again later."
        }
        $src = Join-Path $tmp "files"
        Expand-Archive -LiteralPath $zip -DestinationPath $src
        $installer = Join-Path $src "install.ps1"
        if (-not (Test-Path -LiteralPath $installer)) { throw "The release zip has no install.ps1." }

        # 4. Install. Releases from 0.10 on update in place while MirrorPilot is open; older
        #    ones need it closed first.
        $inPlace = [bool] (Select-String -LiteralPath $installer -Pattern '\[switch\]\s*\$Update\b' -Quiet)
        $wasRunning = (Get-RunningPrograms $dir | Where-Object { $_.ProcessName -like "*-gui" }).Count -gt 0
        $installArgs = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $installer, "-InstallDir", $dir)
        if ($DesktopDir) { $installArgs += @("-DesktopDir", $DesktopDir) }
        if ($StartMenuDir) { $installArgs += @("-StartMenuDir", $StartMenuDir) }
        if ($LegacyDir) { $installArgs += @("-LegacyDir", $LegacyDir) }
        if ($NoPathUpdate) { $installArgs += "-NoPathUpdate" }
        if ($NoUninstallEntry) { $installArgs += "-NoUninstallEntry" }
        if ($inPlace) {
            $installArgs += "-Update"
        } else {
            while ((Get-RunningPrograms $dir).Count -gt 0) {
                if ($NoRestart) { throw "MirrorPilot is running; close it and try again." }
                Write-Host ""
                Write-Host "MirrorPilot is open. Close its window, and quit any AI app that uses 'mirrorpilot mcp'." -ForegroundColor Yellow
                Read-Host "Press Enter when they're closed, or Ctrl+C to stop" | Out-Null
            }
            $desk = if ($DesktopDir) { $DesktopDir } else { [Environment]::GetFolderPath("Desktop") }
            if ($installed -and -not (Test-Path (Join-Path $desk "MirrorPilot.lnk"))) { $installArgs += "-NoDesktopShortcut" }
        }
        & powershell.exe @installArgs
        if ($LASTEXITCODE -ne 0) { throw "install.ps1 stopped with an error (see above). Your old version is still installed." }

        Write-Host ""
        Write-Host "MirrorPilot $latest is installed. What's new: $($release.html_url)" -ForegroundColor Green
        $gui = Join-Path $dir "mirrorpilot-gui.exe"
        if ($NoRestart) {
        } elseif ($inPlace -and $wasRunning) {
            $answer = Read-Host "Restart MirrorPilot now to start using $latest? Phone windows stay open. [Y/n]"
            if ($answer -notmatch '^[nN]') {
                foreach ($p in Get-RunningPrograms $dir | Where-Object { $_.ProcessName -like "*-gui" }) {
                    [void] $p.CloseMainWindow()
                    [void] $p.WaitForExit(15000)
                }
                Start-Process -FilePath $gui -WorkingDirectory $dir
            } else {
                Write-Host "The new version starts the next time you open MirrorPilot."
            }
        } elseif ($wasRunning) {
            Start-Process -FilePath $gui -WorkingDirectory $dir
        }
    } catch {
        Write-Host ""
        Write-Host "MirrorPilot wasn't updated: $($_.Exception.Message)" -ForegroundColor Red
        Write-Host "You can also download it from https://github.com/Kokfu/mirrorpilot/releases/latest"
    } finally {
        if ($tmp -and (Test-Path -LiteralPath $tmp)) {
            Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}
