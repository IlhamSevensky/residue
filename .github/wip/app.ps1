# Drives the real app through uninstalling made-up apps. Nothing else is pressed.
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


$base = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'
$plain = 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'
function Plant($name, $command) {
  $dir = "$env:ProgramFiles\$name"
  New-Item -ItemType Directory -Force $dir | Out-Null
  Copy-Item "$env:SystemRoot\System32\where.exe" "$dir\main.exe"
  Set-Content "$dir\crash.log" ('x' * 3000000)
  New-Item -ItemType Directory -Force "$env:APPDATA\$name" | Out-Null
  Set-Content "$env:APPDATA\$name\settings.ini" ('y' * 2000000)
  New-Item "HKCU:\Software\$name" -Force | Out-Null
  Set-ItemProperty "HKCU:\Software\$name" Volume 70
  New-Item "$base\$name" -Force | Out-Null
  Set-ItemProperty "$base\$name" DisplayName $name
  Set-ItemProperty "$base\$name" Publisher 'Zq Harbor'
  Set-ItemProperty "$base\$name" DisplayVersion '1.4'
  Set-ItemProperty "$base\$name" EstimatedSize 5000 -Type DWord
  Set-ItemProperty "$base\$name" InstallLocation $dir
  Set-ItemProperty "$base\$name" UninstallString $command
}
$apps = 'Zqbrindle', 'Zqcorvid', 'Zqdapple'
Plant 'Zqbrindle' "cmd.exe /c ping -n 6 127.0.0.1 >nul & del `"$env:ProgramFiles\Zqbrindle\main.exe`" & reg delete $plain\Zqbrindle /f /reg:64"
Plant 'Zqcorvid' 'cmd.exe /c exit 2'
Plant 'Zqdapple' "`"$env:ProgramFiles\Zqdapple\unins000.exe`""
function There($name) {
  "$(Test-Path "$base\$name") $(Test-Path "$env:ProgramFiles\$name") $(Test-Path "$env:APPDATA\$name\settings.ini") $(Test-Path "HKCU:\Software\$name")"
}
function Expect($name, $what) { $n = There $name; "$name now: $n"; if ($n -ne $what) { Shot 'unexpected'; throw "expected $what" } }

$p = Start-Process target\release\residue-app.exe -PassThru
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

function Search($text) {
  [W]::SetCursorPos(500, 200) | Out-Null
  $e = Find 'Search apps'
  $b = $e.Current.BoundingRectangle
  [W]::SetCursorPos([int]($b.X + 60), [int]($b.Y + $b.Height / 2)) | Out-Null
  [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
  Start-Sleep -Milliseconds 300
  [System.Windows.Forms.SendKeys]::SendWait('^a')
  [System.Windows.Forms.SendKeys]::SendWait($text)
  Start-Sleep -Milliseconds 700
}
try {
  Press 'Apps'
  Start-Sleep 5
  Shot '1-apps'
  Search 'zq harbor'
  Shot '2-search'
  Press 'Uninstall Zqbrindle'
  Start-Sleep 12
  Shot '3-ask'
  Press 'Uninstall'
  Start-Sleep 1
  Shot '4-uninstalling'
  Find 'Back to apps' | Out-Null
  Start-Sleep 2
  Shot '5-left'
  Expect 'Zqbrindle' 'False True True True'
  Press 'Review 1 item'
  Shot '6-review'
  Press 'Move to Quarantine'
  Find 'Undo' | Out-Null
  Start-Sleep 1
  Shot '7-moved'
  Expect 'Zqbrindle' 'False False True True'
  Press 'Undo'
  Start-Sleep 3
  Shot '8-undone'
  Expect 'Zqbrindle' 'False True True True'
  Press 'Back to apps'
  Start-Sleep 4
  Shot '9-later'
  Press 'Uninstall Zqcorvid'
  Start-Sleep 12
  Press 'Uninstall'
  Find 'Try again' | Out-Null
  Shot '10-failed'
  Expect 'Zqcorvid' 'True True True True'
  Press 'Back to apps'
  Start-Sleep 4
  Press 'Remove Zqdapple'
  Start-Sleep 12
  Shot '11-missing'
  Press 'Review items'
  Start-Sleep 12
  Shot '12-forced'
  Expect 'Zqdapple' 'True True True True'
  Press 'Review 2 items'
  Press 'Move to Quarantine'
  Find 'Undo' | Out-Null
  Expect 'Zqdapple' 'False False True True'
  Press 'Back to leftovers'
  Start-Sleep 1
  Press 'Back to apps'
  Start-Sleep 4
  Shot '13-end'
} finally {
  if (!$p.HasExited) { Stop-Process -Id $p.Id -Force } else { "the app ended with $($p.ExitCode)" }
  foreach ($n in $apps) {
    Remove-Item "$base\$n", "HKCU:\Software\$n", "$env:ProgramFiles\$n", "$env:APPDATA\$n" -Recurse -Force -ErrorAction SilentlyContinue
  }
}
