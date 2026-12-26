# Drives the real app on made-up leftovers: review, move, look, restore, delete.
# The app only gets a report with the planted items, so nothing else can be touched.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System;
using System.Runtime.InteropServices;
public struct RECT { public int L, T, R, B; }
public static class W {
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int s);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint f);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
}
"@
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop } catch { "resolution: $_" }
(New-Object -ComObject Shell.Application).MinimizeAll()
New-Item -ItemType Directory -Force shots | Out-Null

$gone = 'C:\ResidueUiGone'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$entry = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\HarborUiTest'
$data = "$env:LOCALAPPDATA\ZqPlumeUi"
$shared = "$env:ProgramData\ZqPlumeUiShared"
if (!(Test-Path $run)) { New-Item $run | Out-Null }
Set-ItemProperty $run 'HarborUiTest' "`"$gone\tray.exe`" /min"
New-Item $entry -Force | Out-Null
Set-ItemProperty $entry DisplayName 'Harbor UI Test'
Set-ItemProperty $entry UninstallString "$gone\unins000.exe"
Set-ItemProperty $entry InstallLocation $gone
foreach ($d in $data, $shared) { New-Item -ItemType Directory -Force "$d\saves" | Out-Null; Set-Content "$d\saves\slot1.sav" 'level 7' }

$t = Get-Date
./target/release/residue.exe scan --out all.json | Out-Null
"scan took $(((Get-Date) - $t).TotalSeconds) s"
$r = Get-Content all.json -Raw | ConvertFrom-Json -Depth 20
$r.findings = @($r.findings | Where-Object { ($_.target | ConvertTo-Json) -match 'HarborUiTest|ZqPlumeUi' })
"planted items found: $($r.findings.Count)"
$r | ConvertTo-Json -Depth 20 | Set-Content mine.json
$env:RESIDUE_PREVIEW_REPORT = "$PWD\mine.json"

$env:SLINT_DEBUG_PERFORMANCE = 'refresh_lazy,console'
$p = Start-Process target\release\residue-app.exe -PassThru -RedirectStandardError err.txt -RedirectStandardOutput out.txt
Remove-Item Env:SLINT_DEBUG_PERFORMANCE
Start-Sleep 6
Get-Content err.txt, out.txt | Select-Object -First 12 | ForEach-Object { "app says: $_" }
$p.Refresh(); $h = $p.MainWindowHandle
[W]::SetWindowPos($h, [IntPtr]::Zero, 40, 40, 1120, 800, 0x0040) | Out-Null
[W]::SetForegroundWindow($h) | Out-Null
Start-Sleep 2
$win = [System.Windows.Automation.AutomationElement]::FromHandle($h)

function Shot($name) {
  $q = New-Object RECT
  [W]::DwmGetWindowAttribute($h, 9, [ref]$q, 16) | Out-Null
  $b = New-Object System.Drawing.Bitmap ($q.R - $q.L), ($q.B - $q.T)
  [System.Drawing.Graphics]::FromImage($b).CopyFromScreen($q.L, $q.T, 0, 0, $b.Size)
  $b.Save("$PWD\shots\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
  $b64 = [Convert]::ToBase64String([IO.File]::ReadAllBytes("$PWD\shots\$name.png"))
  Write-Host "SHOT-BEGIN $name"
  for ($i = 0; $i -lt $b64.Length; $i += 3000) { Write-Host ("SHOT " + $b64.Substring($i, [Math]::Min(3000, $b64.Length - $i))) }
  Write-Host "SHOT-END $name"
}
function Find($name) {
  for ($i = 0; $i -lt 60; $i++) {
    $c = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty), $name
    $e = $win.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $c)
    if ($e) { return $e }
    Start-Sleep -Milliseconds 250
  }
  Shot "missing-$($name -replace '\W','-')"
  $all = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }
  throw "no '$name' in the window; there is: $($all -join ' | ')"
}
function Wheel($n) {
  [W]::SetCursorPos(700, 600) | Out-Null
  for ($i = 0; $i -lt [Math]::Abs($n); $i++) { [W]::mouse_event(0x0800, 0, 0, [uint32]([int64](120 * [Math]::Sign($n)) -band 0xffffffffL), [IntPtr]::Zero); Start-Sleep -Milliseconds 80 }
  Start-Sleep -Milliseconds 700
}
function Press($name, $hold = 60, [switch]$last) {
  $e = Find $name
  if ($last) {
    $c = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty), $name
    $all = $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $c)
    $e = $all[$all.Count - 1]
  }
  $b = $e.Current.BoundingRectangle
  [W]::SetCursorPos([int]($b.X + $b.Width / 2), [int]($b.Y + $b.Height / 2)) | Out-Null
  Start-Sleep -Milliseconds 200
  [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero)
  Start-Sleep -Milliseconds $hold
  [W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
  Start-Sleep -Milliseconds 700
}
function There() {
  $v = Get-ItemProperty $run -Name HarborUiTest -ErrorAction SilentlyContinue
  "$([bool]$v) $(Test-Path $entry) $(Test-Path "$data\saves\slot1.sav") $(Test-Path "$shared\saves\slot1.sav")"
}
function Expect($what) { $n = There; "there now: $n"; if ($n -ne $what) { Shot 'unexpected'; throw "expected $what" } }

try {
  Shot '1-results'
  Expect 'True True True True'
  Press 'Show'                    # Other possible leftovers (small folders)
  Shot '2-possible'
  Wheel -20
  Press 'Show details' -last
  Wheel -20
  Shot '2b-open'
  Press 'View details' -last
  Shot '3-details'
  Press 'Select for removal'
  Shot '3b-bar'                   # still scrolled down: Review is in the bar
  Press 'Review 3 items'
  Shot '4-review'
  Press 'Move to Quarantine'
  Find 'View Quarantine' | Out-Null
  Start-Sleep 1
  Shot '5-result'
  Press 'View Quarantine'
  Shot '6-quarantine'
  $n = There; "after the removal: $n"
  if (($n -split ' ' | Where-Object { $_ -eq 'False' }).Count -ne 3) { throw 'not three items gone' }
  Press 'Restore all'
  Start-Sleep 3
  Shot '7-restored'
  Expect 'True True True True'
  Press 'Leftovers'
  Shot '8-back'
} finally {
  if (!$p.HasExited) { Stop-Process -Id $p.Id -Force } else { "the app ended with $($p.ExitCode)" }
  Remove-ItemProperty $run HarborUiTest -ErrorAction SilentlyContinue
  Remove-Item $entry -Recurse -ErrorAction SilentlyContinue
  Remove-Item $data, $shared -Recurse -ErrorAction SilentlyContinue
}

# README pictures of the made-up sample report. Nothing is pressed that moves anything.
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
New-Item -Path $key -Force | Out-Null
foreach ($set in @(@('home-dark', 0, $false), @('results-dark', 0, $true), @('results-light', 1, $true), @('home-light', 1, $false))) {
  Set-ItemProperty -Path $key -Name AppsUseLightTheme -Value $set[1] -Type DWord
  if ($set[2]) { $env:RESIDUE_PREVIEW_REPORT = "$PWD\docs\sample-report.json" } else { Remove-Item Env:RESIDUE_PREVIEW_REPORT -ErrorAction SilentlyContinue }
  $p = Start-Process target\release\residue-app.exe -PassThru
  Start-Sleep 5
  $p.Refresh(); $h = $p.MainWindowHandle
  [W]::SetWindowPos($h, [IntPtr]::Zero, 40, 40, 1120, 760, 0x0040) | Out-Null
  [W]::SetForegroundWindow($h) | Out-Null
  [W]::SetCursorPos(1500, 1000) | Out-Null
  Start-Sleep 3
  Shot $set[0]
  Stop-Process -Id $p.Id -Force
  Start-Sleep 1
}
