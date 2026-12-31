# Checks the setup file on a clean Windows PC: install, start, update while it runs, remove.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'This installs and removes the real app, so it only runs on GitHub.' }
$Setup = Resolve-Path $Setup
$app = "$env:LOCALAPPDATA\Programs\message-island\Message Island.exe"
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MessageIsland'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$link = "$([Environment]::GetFolderPath('Programs'))\Message Island.lnk"
Add-Type 'using System; using System.Runtime.InteropServices; public static class W { [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, IntPtr t); }'
function Check($what, $ok) {
  if ($ok) { return "ok: $what" }
  # The notice shows on the page of the run, with what helps to find the reason
  $files = (Get-ChildItem (Split-Path $app) -ErrorAction SilentlyContinue | ForEach-Object Name) -join ', '
  $keys = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -like 'Message*' } | ForEach-Object { "$($_.PSChildName)=$($_.DisplayName)" }) -join ', '
  $start = (Get-ItemProperty $run -ErrorAction SilentlyContinue).'local.message.island'
  Write-Host "::error::FAILED: $what | files: $files | listed: $keys | start: $start | icon: $(Test-Path $link)"
  throw "FAILED: $what"
}
function Wait-Until($test) { for ($i = 0; $i -lt 60; $i++) { if (& $test) { return $true }; Start-Sleep -Milliseconds 250 }; $false }
function Install { (Start-Process $Setup -ArgumentList '/S' -PassThru -Wait).ExitCode }
function Opens { Start-Process $app -ArgumentList '--demo'; Wait-Until { [W]::FindWindow('MessageIslandWindow', [IntPtr]::Zero) -ne 0 } }

"setup file: {0:N1} MB" -f ((Get-Item $Setup).Length / 1MB)
Check 'setup finishes without an error' ((Install) -eq 0)
Check 'the app is installed' (Test-Path $app)
"installed: {0:N1} MB" -f ((Get-ChildItem (Split-Path $app) | Measure-Object Length -Sum).Sum / 1MB)
Check 'the Start menu has it' (Test-Path $link)
Check 'Windows lists it among the apps' (Test-Path $entry)
Check 'it does not start with Windows by itself' (-not (Get-ItemProperty $run -ErrorAction SilentlyContinue).'local.message.island')
Check 'the island opens' (Opens)
Check 'installing again closes it and works' ((Install) -eq 0 -and -not (Get-Process 'Message Island' -ErrorAction SilentlyContinue))
Check 'the island opens again' (Opens)
Start-Process "$(Split-Path $app)\Uninstall.exe" -ArgumentList '/S' -Wait
Check 'removing it deletes the app, also while it runs' (Wait-Until { -not (Test-Path $app) })
Check 'removing it deletes the icon' (Wait-Until { -not (Test-Path $link) })
Check 'Windows no longer lists it' (Wait-Until { -not (Test-Path $entry) })

Check 'nothing is left in the settings folder' (Wait-Until { -not (Test-Path "$env:APPDATA\message-island") })
Check 'nothing starts with Windows any more' (-not (Get-ItemProperty $run -ErrorAction SilentlyContinue).'local.message.island')
"::notice::Setup, update and removal work"
