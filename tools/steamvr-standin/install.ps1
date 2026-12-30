# Adds or removes the Sproutyard stand-in headset driver in SteamVR (decision 0910).
#
#   .\install.ps1 -Driver <driver folder, or the one above it>   add it
#   .\install.ps1 -Remove                                        take it out again
#   .\install.ps1 -Restore <backup folder>                       put SteamVR's two files back
#
# Uses only SteamVR's own vrpathreg tool. Before any change it copies the two files SteamVR
# keeps its driver list and settings in (openvrpaths.vrpath, steamvr.vrsettings) to
# %LOCALAPPDATA%\Sproutyard\standin-backup\<time>\ and prints that folder. Nothing edits
# steamvr.vrsettings. Refuses while SteamVR is running.
param(
    [string]$Driver,
    [switch]$Remove,
    [string]$Restore
)
$ErrorActionPreference = 'Stop'

$paths = Join-Path $env:LOCALAPPDATA 'openvr\openvrpaths.vrpath'
if (-not (Test-Path $paths)) { throw "SteamVR is not installed for this user ($paths not found)" }
$openvr = Get-Content $paths -Raw | ConvertFrom-Json
$runtime = @($openvr.runtime)[0]
$config = @($openvr.config)[0]
$vrpathreg = Join-Path $runtime 'bin\win64\vrpathreg.exe'
if (-not (Test-Path $vrpathreg)) { throw "vrpathreg not found at $vrpathreg" }
$settings = Join-Path $config 'steamvr.vrsettings'
$home_dir = Join-Path $env:LOCALAPPDATA 'Sproutyard'
$installed = Join-Path $home_dir 'steamvr-standin\sproutyard_standin'

if (Get-Process -Name vrserver, vrmonitor, vrcompositor -ErrorAction SilentlyContinue) {
    throw 'Close SteamVR first: drivers and its files are only changed while it is not running.'
}

if ($Restore) {
    foreach ($f in @(@{ From = 'openvrpaths.vrpath'; To = $paths }, @{ From = 'steamvr.vrsettings'; To = $settings })) {
        $src = Join-Path $Restore $f.From
        if (Test-Path $src) { Copy-Item $src $f.To -Force; Write-Output "restored $($f.To)" }
    }
    exit 0
}

# Back up before any change.
$backup = Join-Path $home_dir ('standin-backup\' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
New-Item -ItemType Directory -Force $backup | Out-Null
Copy-Item $paths $backup
if (Test-Path $settings) { Copy-Item $settings $backup }
Write-Output "backup: $backup (restore with .\install.ps1 -Restore `"$backup`")"

if ($Remove) {
    & $vrpathreg removedriver $installed
    if (Test-Path $installed) { Remove-Item -Recurse -Force $installed }
    Write-Output 'removed the stand-in driver'
    exit 0
}

if (-not $Driver) { throw 'give -Driver <folder>, -Remove or -Restore <backup folder>' }
# CI's artifact holds the driver's files without their folder, under whatever name it was unpacked.
$src = if (Test-Path (Join-Path $Driver 'driver.vrdrivermanifest')) { $Driver } else { Join-Path $Driver 'sproutyard_standin' }
if (-not (Test-Path (Join-Path $src 'driver.vrdrivermanifest'))) { throw "no driver.vrdrivermanifest in $src" }
if (-not (Test-Path (Join-Path $src 'bin\win64\driver_sproutyard_standin.dll'))) { throw "no bin\win64\driver_sproutyard_standin.dll in $src" }
New-Item -ItemType Directory -Force (Split-Path $installed) | Out-Null
if (Test-Path $installed) { Remove-Item -Recurse -Force $installed }
Copy-Item -Recurse $src $installed
& $vrpathreg adddriver $installed
Write-Output "added $installed"
Write-Output 'It stays off until `sproutyard standin <script>` runs. Remove with .\install.ps1 -Remove'
