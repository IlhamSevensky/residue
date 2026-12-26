# Drives the real app through recording a made-up installation.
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



# A made-up setup that installs without a question.
$dir = 'C:\ResidueRecordTest'
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item crates\cli\tests\installers\* $dir
Copy-Item "$env:SystemRoot\System32\cmd.exe" "$dir\app.exe"
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /Q /DQuick "$dir\harbor.iss"
$setup = "$dir\out\harbor-1.0.exe"
if (!(Test-Path $setup)) { throw 'no setup' }

$p = Start-Process target\debug\residue-app.exe -PassThru
Start-Sleep 6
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


function Until($name, $seconds) {
  $c = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty), $name
  for ($i = 0; $i -lt $seconds * 2; $i++) {
    if ($win.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $c)) { return }
    Start-Sleep -Milliseconds 500
  }
  Shot "never-$($name -replace '\W','-')"
  throw "'$name' never came"
}
$app = "$env:ProgramFiles\Residue Test Harbor"
try {
  Press 'Record'
  Start-Sleep 2
  Shot '1-first'
  Press 'Record' -last
  Shot '2-start'
  Press 'Choose setup file'
  Start-Sleep 4
  [System.Windows.Forms.SendKeys]::SendWait($setup)
  Start-Sleep 1
  [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
  Until 'Finish recording' 60
  Start-Sleep 6
  Shot '3-recording'
  $s = Get-Process | Where-Object { $_.MainWindowTitle -like 'Setup - Residue Test Harbor*' } | Select-Object -First 1
  if (!$s) { throw 'the setup has no window' }
  [W]::SetForegroundWindow($s.MainWindowHandle) | Out-Null
  Start-Sleep 1
  [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
  Until 'Setup has finished' 60
  Shot '4-finished'
  & "$app\harbor.exe" /c mkdir "$env:APPDATA\ZqFirstRun"
  Start-Sleep 2
  Press 'Finish recording'
  Until 'View items' 60
  Start-Sleep 1
  Shot '5-result'
  Press 'View items'
  Shot '6-items'
  Press 'Close'
  Press 'Back to recorded apps'
  Shot '7-list'
  Start-Process "$app\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait
  Start-Sleep 5
  Press 'Scan'
  Start-Sleep 1
  $e = Find 'Scan' # the round button has no name of its own, so click its middle
  $b = $win.Current.BoundingRectangle
  [W]::SetCursorPos([int]($b.X + 96 + ($b.Width - 96) / 2), [int]($b.Y + 525)) | Out-Null
  Start-Sleep -Milliseconds 300
  [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 80; [W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
  Until 'Export report' 120
  Start-Sleep 2
  Shot '8-scan'
  Press 'Record'
  Start-Sleep 3
  Shot '9-gone'
  Press 'View items'
  Press 'Delete recording'
  Start-Sleep 3
  Shot '10-deleted'
  # Closing the window in the middle of a recording asks first.
  Press 'Record' -last
  Press 'Install another way'
  Until 'Install the app now' 60
  Shot '11-other-way'
  $p.CloseMainWindow() | Out-Null
  Start-Sleep 2
  Shot '12-leaving'
  Press 'Discard and close'
  Start-Sleep 5
  if (!$p.HasExited) { throw 'still open' }
  if (Test-Path "$env:LOCALAPPDATA\Residue Staging\recording\active.json") { throw 'the recording was kept' }
} finally {
  if (!$p.HasExited) { Stop-Process -Id $p.Id -Force } else { "the app ended with $($p.ExitCode)" }
  logman query -ets
}

# README pictures of the made-up sample report. Nothing is pressed that moves anything.
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
New-Item -Path $key -Force | Out-Null
foreach ($set in @(@('home-dark', 0, $false), @('results-dark', 0, $true), @('results-light', 1, $true), @('home-light', 1, $false))) {
  Set-ItemProperty -Path $key -Name AppsUseLightTheme -Value $set[1] -Type DWord
  if ($set[2]) { $env:RESIDUE_PREVIEW_REPORT = "$PWD\docs\sample-report.json" } else { Remove-Item Env:RESIDUE_PREVIEW_REPORT -ErrorAction SilentlyContinue }
  $p = Start-Process target\debug\residue-app.exe -PassThru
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
