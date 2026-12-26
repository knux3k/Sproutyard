# Runs guard.cs: writes -StopFile at the first input from a physical mouse or keyboard.
param([int]$Seconds = 600, [Parameter(Mandatory)][string]$StopFile)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'guard.cs') -ReferencedAssemblies System.Windows.Forms
[StandinGuard]::Run($Seconds, $StopFile)
