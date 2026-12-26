# Runs watch.cs for -Seconds against the running SteamVR. Installs nothing: the OpenVR C#
# binding is fetched beside this script, pinned by tag and SHA-256, and compiled in memory.
param([int]$Seconds = 240)
$ErrorActionPreference = 'Stop'
$api = Join-Path $PSScriptRoot 'openvr_api.cs'
$sum = '290aeeebcbd501553a8288b1c0ee734def251b9a8e51991dd2f8c0d424e50310'
if (-not (Test-Path $api)) {
    [Net.ServicePointManager]::SecurityProtocol = 'Tls12'
    Invoke-WebRequest -UseBasicParsing 'https://raw.githubusercontent.com/ValveSoftware/openvr/v2.18.4/headers/openvr_api.cs' -OutFile $api
}
if ((Get-FileHash $api -Algorithm SHA256).Hash -ne $sum) { throw "$api does not match the pinned sum" }
$paths = Get-Content (Join-Path $env:LOCALAPPDATA 'openvr\openvrpaths.vrpath') -Raw | ConvertFrom-Json
$env:PATH = (Join-Path @($paths.runtime)[0] 'bin\win64') + ';' + $env:PATH
Add-Type -Path (Join-Path $PSScriptRoot 'watch.cs'), $api -IgnoreWarnings
[StandinWatch]::Run($Seconds)
