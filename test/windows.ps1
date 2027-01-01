# Runs the real program on a clean Windows PC, sends it real (made-up) toasts, and checks what can be checked without a
# person. GitHub runs this with Windows PowerShell 5.1, which can send toasts itself.
# Usage: test/windows.ps1 <program.exe> <folder for pictures>
param([Parameter(Mandatory)][string]$App, [Parameter(Mandatory)][string]$Pictures)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'This moves the pointer and changes settings, so it only runs on GitHub.' }
$App = Resolve-Path $App
New-Item -ItemType Directory -Force $Pictures | Out-Null
$env:ISLAND_PROFILE = Join-Path ([IO.Path]::GetTempPath()) "island-$PID"
New-Item -ItemType Directory -Force $env:ISLAND_PROFILE | Out-Null
'ready = on' | Set-Content -Encoding ascii "$env:ISLAND_PROFILE\settings.txt"
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, IntPtr t);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h, int i);
  [DllImport("user32.dll")] public static extern bool GetWindowDisplayAffinity(IntPtr h, out uint a);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, IntPtr e);
}
'@
[W]::SetProcessDPIAware() | Out-Null

$failed = 0
# The notices also show on the page of the run, so nobody has to look through the log.
function Check($what, $ok) { if ($ok) { Write-Host "ok: $what" } else { $script:failed++; Write-Host "::error::FAILED: $what (width $(Width), height $(Height))" } }
function Tell($what) { Write-Host "::notice::$what" }
function Wait-Until($test, $tries = 60) { for ($i = 0; $i -lt $tries; $i++) { if (& $test) { return $true }; Start-Sleep -Milliseconds 100 }; $false }
function Island { [W]::FindWindow('MessageIslandWindow', [IntPtr]::Zero) }
function Place { $r = New-Object W+RECT; [W]::GetWindowRect((Island), [ref]$r) | Out-Null; $r }
# 0 when it isn't on the screen. A card is 416 wide with its shadow, the list 436, a pill about 100.
function Width { if ([W]::IsWindowVisible((Island))) { $r = Place; $r.R - $r.L } else { 0 } }
function Height { if ([W]::IsWindowVisible((Island))) { $r = Place; $r.B - $r.T } else { 0 } }
function Menu-Open { [W]::IsWindowVisible([W]::FindWindow('#32768', [IntPtr]::Zero)) }
function Keys($keys) { foreach ($k in $keys) { [W]::keybd_event($k, 0, 0, [IntPtr]::Zero) }; [array]::Reverse($keys); foreach ($k in $keys) { [W]::keybd_event($k, 0, 2, [IntPtr]::Zero) } }
function Point($x, $y) { [W]::SetCursorPos($x, $y) | Out-Null; [W]::mouse_event(1, 1, 0, 0, [IntPtr]::Zero) }
# The island is left out of screenshots, so it saves its own picture.
function Picture($name) {
  $file = Join-Path $env:ISLAND_PROFILE 'window.png'
  Remove-Item $file -ErrorAction SilentlyContinue
  [W]::PostMessage((Island), 0x8006, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
  if (Wait-Until { Test-Path $file } 20) { Start-Sleep -Milliseconds 200; Copy-Item $file (Join-Path $Pictures "$name.png") -Force }
}

# Two made-up apps with the ids that Teams and another app would have
$teams = 'MSTeams_8wekyb3d8bbwe!MSTeams'
foreach ($a in @($teams, 'Microsoft Teams'), @('Example.Mail', 'Mail')) {
  New-Item -Force "HKCU:\Software\Classes\AppUserModelId\$($a[0])" | Out-Null
  Set-ItemProperty "HKCU:\Software\Classes\AppUserModelId\$($a[0])" DisplayName $a[1]
}
$consent = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\userNotificationListener'
if (-not (Test-Path $consent)) { New-Item -Force $consent | Out-Null }
[void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
[void][Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom, ContentType = WindowsRuntime]
function Toast($app, $texts) {
  $xml = New-Object Windows.Data.Xml.Dom.XmlDocument
  $xml.LoadXml("<toast><visual><binding template='ToastGeneric'>$(($texts | ForEach-Object { "<text>$_</text>" }) -join '')</binding></visual></toast>")
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($app).Show((New-Object Windows.UI.Notifications.ToastNotification $xml))
}

$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$middle = [int]($screen.Width / 2)
Write-Host "screen: $($screen.Width) x $($screen.Height)"
Point 20 ($screen.Height - 60)

# Nothing old from an earlier test
[Windows.UI.Notifications.ToastNotificationManager]::History.Clear($teams)
[Windows.UI.Notifications.ToastNotificationManager]::History.Clear('MSEdge._crx_ompifgpmddkgmclendfeacglnodjjndh')

# First without access to notifications
Set-ItemProperty $consent Value 'Deny'
$clock = [Diagnostics.Stopwatch]::StartNew()
$p = Start-Process $App -PassThru
Check 'the island starts' (Wait-Until { (Island) -ne 0 })
$denied = Wait-Until { (Width) -eq 436 } 40
if ($denied) {
  Write-Host "ok: without access it says so"; Start-Sleep -Milliseconds 600; Picture 'permission'
} else { Write-Host '::warning::Windows gave access all the same, so the view without access could not be tried' }
Set-ItemProperty $consent Value 'Allow'
$rest = Wait-Until { (Width) -eq 0 }
if (-not $rest) { Picture 'at-start' }
Check 'with access, nothing is on the screen until a message comes' $rest
Start-Sleep -Seconds 1

$style = [W]::GetWindowLong((Island), -20)
Check 'it stays on top' (($style -band 0x8) -ne 0)
Check 'it is not in the taskbar and never active' (($style -band 0x80) -ne 0 -and ($style -band 0x8000000) -ne 0)
$affinity = 0; [W]::GetWindowDisplayAffinity((Island), [ref]$affinity) | Out-Null
Check 'it is left out of screenshots and shared screens' ($affinity -eq 0x11)

$times = @(); $sending = @()
foreach ($i in 1..10) {
  $clock.Restart()
  Toast $teams 'Asha Rao', "Lunch at one? $i"
  $sending += $clock.ElapsedMilliseconds; $shown = $false
  while ($clock.ElapsedMilliseconds -lt 5000) { if ((Width) -eq 416) { $shown = $true; break }; Start-Sleep -Milliseconds 5 }
  if ($shown) { $times += $clock.ElapsedMilliseconds }
  if ($i -eq 1) { Check 'a message brings a card' $shown; Start-Sleep -Milliseconds 600; Picture 'card'; $r = Place
    Check 'it is in the middle at the top' ([Math]::Abs(($r.L + $r.R) / 2 - $middle) -le 2 -and $r.T -lt 0)
    Check 'it did not take the keyboard' ([W]::GetForegroundWindow() -ne (Island)) }
  # Opening and closing the list marks it as read, so the next one starts from an empty screen
  Keys 0x11, 0x12, 0x4D; Wait-Until { (Width) -eq 436 } 20 | Out-Null
  Keys 0x11, 0x12, 0x4D; Wait-Until { (Width) -eq 0 } 30 | Out-Null
}
$times = $times | Sort-Object
Check 'all ten messages came' ($times.Count -eq 10)
Tell "From sending a toast to the card on the screen: median $($times[[int]($times.Count / 2)]) ms, slowest $($times[-1]) ms, of $($times.Count). Handing over the toast took $(($sending | Measure-Object -Average).Average) ms of that"
Check 'the slowest took less than a second' ($times[-1] -lt 1000)

Toast 'Example.Mail' 'Shop', 'Not for the island'; Start-Sleep -Milliseconds 900
Check 'other apps change nothing' ((Width) -eq 0)
Toast $teams 'Ben Ito', 'Launch plan', 'Can you look at page 3?'
Check 'a second message comes too' (Wait-Until { (Width) -eq 416 })
Start-Sleep -Milliseconds 500; Picture 'group'
Check 'it shrinks to a pill' (Wait-Until { $w = Width; $w -gt 0 -and $w -lt 160 } 100)
Picture 'pill'
$p.Refresh()
Tell ("While the pill is shown: {0:N1} MB of RAM, of which {1:N1} MB its own" -f ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB))
Point $middle 22
Check 'pointing at it opens the list' (Wait-Until { (Width) -eq 436 })
Start-Sleep -Milliseconds 700; Picture 'list'
[W]::mouse_event(8, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 60; [W]::mouse_event(0x10, 0, 0, 0, [IntPtr]::Zero)
Check 'a right click opens the menu' (Wait-Until { Menu-Open })
Start-Sleep -Milliseconds 300; Keys @(0x1B)
Check 'Escape closes it' (Wait-Until { -not (Menu-Open) })
Point 20 ($screen.Height - 60)
Check 'whoever saw the list has read it, so everything goes' (Wait-Until { (Width) -eq 0 })

# A full-screen app
$f = New-Object System.Windows.Forms.Form
$f.FormBorderStyle = 'None'; $f.StartPosition = 'Manual'; $f.Bounds = $screen; $f.BackColor = 'DarkSlateBlue'; $f.TopMost = $true
$f.Show(); $f.Activate(); [System.Windows.Forms.Application]::DoEvents(); [W]::SetForegroundWindow($f.Handle) | Out-Null
Start-Sleep -Milliseconds 700; [System.Windows.Forms.Application]::DoEvents()
if ([W]::GetForegroundWindow() -eq $f.Handle) {
  Toast $teams 'Asha Rao', 'During a presentation'; Start-Sleep -Milliseconds 1500
  Check 'nothing covers a full-screen app' ((Width) -eq 0)
  $f.Close(); $f.Dispose(); [System.Windows.Forms.Application]::DoEvents()
  $shell = New-Object System.Windows.Forms.Form; $shell.ShowInTaskbar = $false; $shell.Show(); $shell.Activate(); [W]::SetForegroundWindow($shell.Handle) | Out-Null
  [System.Windows.Forms.Application]::DoEvents()
  Check 'afterwards the pill tells what was missed' (Wait-Until { [System.Windows.Forms.Application]::DoEvents(); $w = Width; $w -gt 0 -and $w -lt 160 })
  $shell.Close(); $shell.Dispose(); [System.Windows.Forms.Application]::DoEvents()
} else { Write-Host '::warning::The full-screen window could not come to the front here'; $f.Close(); $f.Dispose() }

$again = Start-Process $App -PassThru
Check 'a second copy quits' ($again.WaitForExit(8000))
Check 'and the first one shows its list' (Wait-Until { (Width) -eq 436 })
Keys 0x11, 0x12, 0x4D
Check 'Ctrl+Alt+M closes it' (Wait-Until { (Width) -eq 0 })

Start-Sleep -Seconds 2
$p.Refresh(); $cpu = $p.TotalProcessorTime.TotalMilliseconds
Start-Sleep -Seconds 20
$p.Refresh(); $used = $p.TotalProcessorTime.TotalMilliseconds - $cpu
Tell ("At rest: {0:N1} MB of RAM, of which {1:N1} MB its own; {2:N3}% of one processor core" -f ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB), ($used / 200))
Check 'it uses less than 40 MB' ($p.WorkingSet64 -lt 40MB)
Check 'it does next to nothing while nothing happens' ($used -lt 100)

[W]::PostMessage((Island), 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
Check 'it quits when asked' ($p.WaitForExit(8000))
Check 'it ended without an error' ($p.HasExited -and $p.ExitCode -eq 0)
$leaks = Get-ChildItem -Recurse -File $env:ISLAND_PROFILE -Exclude *.png | Select-String -Pattern 'Asha|Lunch' -List
Check 'no message is on the disk' (-not $leaks)
if (-not $p.HasExited) { $p.Kill() }

# Only chosen people and groups. The names come from a file as Notepad can save it, in UTF-16.
'ready = on', 'only-chosen = on' | Set-Content -Encoding ascii "$env:ISLAND_PROFILE\settings.txt"
'# my people', 'Mara' | Set-Content -Encoding unicode "$env:ISLAND_PROFILE\chosen.txt"
$p = Start-Process $App -PassThru
Check 'it starts again' (Wait-Until { (Island) -ne 0 })
Start-Sleep -Seconds 2
Check 'old messages from others are not counted' ((Width) -eq 0)
Toast $teams 'Asha Rao', 'Not now'; Toast $teams 'Ben Ito', 'Lunch', 'Not now'; Start-Sleep -Milliseconds 1500
Check 'others bring nothing: no card and no pill' ((Width) -eq 0)
Toast $teams 'Mara Lindqvist', 'But this'
Check 'a chosen person brings a card' (Wait-Until { (Width) -eq 416 })
Start-Sleep -Milliseconds 600; Picture 'chosen'
Keys 0x11, 0x12, 0x4D; Wait-Until { (Width) -eq 436 } 20 | Out-Null; Start-Sleep -Milliseconds 600; Picture 'list-chosen'
Keys 0x11, 0x12, 0x4D; Wait-Until { (Width) -eq 0 } 30 | Out-Null
'# my people', 'Launch plan' | Set-Content -Encoding unicode "$env:ISLAND_PROFILE\chosen.txt"
Toast $teams 'Mara Lindqvist', 'No longer'; Start-Sleep -Milliseconds 1500
Check 'a changed file counts at once' ((Width) -eq 0)
Toast $teams 'Ben Ito', 'Launch plan', 'For the group'
Check 'a chosen group brings a card' (Wait-Until { (Width) -eq 416 })
[W]::PostMessage((Island), 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
Check 'it quits when asked, with chosen names too' ($p.WaitForExit(8000))
if (-not $p.HasExited) { $p.Kill() }
Remove-Item -Recurse -Force $env:ISLAND_PROFILE -ErrorAction SilentlyContinue
if ($failed) { throw "$failed checks failed" }
