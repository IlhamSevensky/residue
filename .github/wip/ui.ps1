# Shared: windows and controls, seen from outside with Windows' own functions.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Only on a GitHub runner.' }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class U {
  public delegate bool P(IntPtr h, IntPtr l);
  public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool EnumWindows(P p, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr h, P p, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr h, int m, IntPtr w, StringBuilder l, int f, int ms, out IntPtr r);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, int m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int ht, uint f);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
  public static string Cls(IntPtr h){ var s=new StringBuilder(256); GetClassName(h,s,256); return s.ToString(); }
  public static string Txt(IntPtr h){ var s=new StringBuilder(4096); IntPtr r; SendMessageTimeout(h,0xD,(IntPtr)4095,s,2,800,out r); return s.ToString(); }
  public static uint Pid(IntPtr h){ uint p; GetWindowThreadProcessId(h,out p); return p; }
  public static List<IntPtr> Tops(){ var r=new List<IntPtr>(); EnumWindows((h,l)=>{ if(IsWindowVisible(h)) r.Add(h); return true; },IntPtr.Zero); return r; }
  public static List<IntPtr> Kids(IntPtr p){ var r=new List<IntPtr>(); EnumChildWindows(p,(h,l)=>{ r.Add(h); return true; },IntPtr.Zero); return r; }
  public static void Click(int x,int y,bool dbl,bool right){ SetCursorPos(x,y); System.Threading.Thread.Sleep(200); uint d=right?8u:2u,u=right?16u:4u; for(int i=0;i<(dbl?2:1);i++){ mouse_event(d,0,0,0,IntPtr.Zero); System.Threading.Thread.Sleep(40); mouse_event(u,0,0,0,IntPtr.Zero); System.Threading.Thread.Sleep(60);} }
}
"@
$out = (New-Item -ItemType Directory -Force out).FullName
$tmp = (New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\revo").FullName
$AE = [System.Windows.Automation.AutomationElement]; $TS = [System.Windows.Automation.TreeScope]; $any = [System.Windows.Automation.Condition]::TrueCondition
$script:n = 0
function Shot($name) { $script:n++; $s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $b = New-Object System.Drawing.Bitmap $s.Width, $s.Height; [System.Drawing.Graphics]::FromImage($b).CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save(("{0}\{1:00}-{2}.png" -f $out, $script:n, $name)); $b.Dispose() }
function Revo-Pids { @(Get-Process | Where-Object { $_.Name -match '^Revo' }).Id }
function Revo-Windows { $p = Revo-Pids; @([U]::Tops() | Where-Object { [U]::Pid($_) -in $p }) }
function Dump($name) {
  $lines = foreach ($w in [U]::Tops()) {
    $pn = (Get-Process -Id ([U]::Pid($w)) -ErrorAction SilentlyContinue).Name
    "=== $w $pn [$([U]::Cls($w))] $([U]::Txt($w))"
    if ($pn -match '^Revo|setup|unins|Un_|Au_') {
      foreach ($k in [U]::Kids($w)) { $r = New-Object U+RECT; [U]::GetWindowRect($k, [ref]$r) | Out-Null; "  w $k [$([U]::Cls($k))] v$([U]::IsWindowVisible($k)) $($r.L),$($r.T)-$($r.R),$($r.B) $(([U]::Txt($k) -replace '\s+', ' '))" }
      try { foreach ($e in $AE::FromHandle($w).FindAll($TS::Descendants, $any)) { $c = $e.Current; $b = $c.BoundingRectangle; "  a $($c.ControlType.ProgrammaticName -replace 'ControlType.', '') '$($c.Name -replace '\s+', ' ')' id=$($c.AutomationId) $([int]$b.X),$([int]$b.Y) $([int]$b.Width)x$([int]$b.Height)" } } catch { "  a (failed: $_)" }
    }
  }
  $lines | Set-Content ("$out\tree-$name.txt")
}
function Install-Revo {
  curl.exe -fsSL --retry 3 -o "$tmp\revosetup.exe" https://revouninstaller.b-cdn.net/ruf275/revosetup.exe
  if ((Get-FileHash "$tmp\revosetup.exe").Hash -ne '52AEE6DFEF718E36E0081EE05E0E9E0F7ACC0A7829D59C998FAE239EBDF8AE08') { throw 'another file than the one whose licence was read' }
  # The maintainer said yes to this licence for this test (Dec 26, 2026).
  $p = Start-Process "$tmp\revosetup.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-' -PassThru
  if (!$p.WaitForExit(120000)) { throw 'Revo setup did not end' }
  $script:revo = (Get-Item "$env:ProgramFiles\VS Revo Group\Revo Uninstaller\RevoUnin.exe", "$env:ProgramFiles\VS Revo Group\Revo Uninstaller\RevoUn.exe" -ErrorAction SilentlyContinue)[0].FullName
}
function Install-App($id) {
  $a = (Get-Content tests/cloud/apps.json -Raw | ConvertFrom-Json).apps | Where-Object id -eq $id
  $ext = $a.args -eq 'msi' ? 'msi' : 'exe'; $f = "$env:USERPROFILE\Downloads\$id-setup.$ext"
  curl.exe -fsSL --retry 3 -o $f $a.url
  if ((Get-FileHash $f).Hash -ne $a.sha256) { throw "$id has another SHA-256" }
  $p = $ext -eq 'msi' ? (Start-Process msiexec.exe "/i `"$f`" /qn /norestart" -PassThru) : (Start-Process $f $a.args -PassThru)
  $p.WaitForExit(180000) | Out-Null
}
# ---- Reading the screen as text and clicking on it ----------------------------------
function See($name, [switch]$print) {
  Shot $name; $png = "{0}\{1:00}-{2}.png" -f $out, $script:n, $name
  $lines = powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\ocr.ps1" -Picture $png
  $script:seen = @($lines | Where-Object { $_ -match "`t" } | ForEach-Object { $p = $_ -split "`t", 5; [pscustomobject]@{ x = [int]$p[0]; y = [int]$p[1]; x2 = [int]$p[2]; y2 = [int]$p[3]; text = $p[4] } })
  if ($print) { "SCREEN $name"; if (!$script:seen) { "  (nothing read) $($lines | Select-Object -First 3)" }; $script:seen | Sort-Object y, x | ForEach-Object { "  $($_.x),$($_.y) $($_.text)" } }
}
function Find-Text($re) { @($script:seen | Where-Object { $_.text -match $re } | Sort-Object y, x) }
function Click-Text($re, [switch]$double, [switch]$right, [switch]$last, $dx = 0, $dy = 0) {
  $f = Find-Text $re; if (!$f) { "CLICK '$re': not on the screen"; return }
  $e = $last ? $f[-1] : $f[0]
  "CLICK '$($e.text)' at $($e.x),$($e.y)"
  [U]::Click([int](($e.x + $e.x2) / 2 + $dx), [int](($e.y + $e.y2) / 2 + $dy), [bool]$double, [bool]$right)
}
function Until-Text($re, $seconds, $name) { $end = (Get-Date).AddSeconds($seconds); do { Start-Sleep 3; See $name; if (Find-Text $re) { return $true } } while ((Get-Date) -lt $end); $false }
function Clean-Desk { try { Set-DisplayResolution -Width 1600 -Height 1000 -Force | Out-Null } catch { "resolution: $_" }; Get-Process SystemPropertiesPerformance -ErrorAction SilentlyContinue | Stop-Process -Force; (New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 1 }
Add-Type 'using System; using System.Runtime.InteropServices; public static class F { [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); }'
# Only what is in the front window, to keep the log short.
function See-Front($name) {
  $h = Own-Window; $r = New-Object U+RECT; [U]::GetWindowRect($h, [ref]$r) | Out-Null
  See $name
  "SCREEN $name, front: [$([U]::Cls($h))] '$([U]::Txt($h))' $($r.L),$($r.T)-$($r.R),$($r.B)"
  $script:seen | Where-Object { $_.x -ge $r.L - 2 -and $_.x2 -le $r.R + 8 -and $_.y -ge $r.T - 2 -and $_.y2 -le $r.B + 8 } | Sort-Object y, x | ForEach-Object { "  $($_.x),$($_.y) $($_.text)" }
}
function Keys($k) { [System.Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds 700 }
# Items of a real tree or list, with their ticks, when the program lets others read them.
# The tool's own window that is asked for by $script:own (process name), else the front one.
function Own-Window {
  if ($script:own) { $w = @([U]::Tops() | Where-Object { (Get-Process -Id ([U]::Pid($_)) -ErrorAction SilentlyContinue).Name -match $script:own -and [U]::Cls($_) -notmatch 'tooltip|Shadow|TApplication|^Afx' } | Select-Object -First 1); if ($w) { return $w[0] } }
  [F]::GetForegroundWindow()
}
function Read-Tree($name) { "  TREE of $name"; powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\tree.ps1" -Window ([long](Own-Window)) }
function Front-Buttons { $h = Own-Window; @([U]::Kids($h) | Where-Object { [U]::IsWindowVisible($_) } | ForEach-Object { $r = New-Object U+RECT; [U]::GetWindowRect($_, [ref]$r) | Out-Null; [pscustomobject]@{ h = $_; cls = [U]::Cls($_); text = ([U]::Txt($_) -replace '&', '' -replace '\s+', ' ').Trim(); on = [U]::IsWindowEnabled($_); x = [int](($r.L + $r.R) / 2); y = [int](($r.T + $r.B) / 2); w = $r.R - $r.L; ht = $r.B - $r.T } }) }
function Show-Buttons($name) { Front-Buttons | Where-Object { $_.text -or $_.cls -match 'Tree|List|Button' } | ForEach-Object { "  WIN $name [$($_.cls)] '$($_.text.Substring(0, [Math]::Min(70, $_.text.Length)))' $($_.x),$($_.y) $($_.w)x$($_.ht)$($_.on ? '' : ' off')" } }
# Presses a button by its own text, wherever it is, else by what is read on the screen.
function Press-It($re) {
  $b = @(Front-Buttons | Where-Object { $_.text -match $re -and $_.on -and $_.w -gt 5 })
  if ($b) { "PRESS '$($b[0].text)' at $($b[0].x),$($b[0].y)"; [U]::Click($b[0].x, $b[0].y, $false, $false); $script:pressed = $true } elseif (Find-Text $re) { Click-Text $re -last; $script:pressed = $true } else { "PRESS '$re': not there"; $script:pressed = $false }
}
# A small part of the screen as text, to tell a ticked box from an empty one.
function Look-At($x, $y, $w = 22, $h = 20) {
  $b = New-Object System.Drawing.Bitmap $w, $h; [System.Drawing.Graphics]::FromImage($b).CopyFromScreen($x, $y, 0, 0, $b.Size)
  $colour = 0
  $rows = for ($j = 0; $j -lt $h; $j++) { -join $(for ($i = 0; $i -lt $w; $i++) { $c = $b.GetPixel($i, $j); if ([Math]::Max([Math]::Max($c.R, $c.G), $c.B) - [Math]::Min([Math]::Min($c.R, $c.G), $c.B) -gt 60) { $colour++ }; ' .:-=+*#%@'[[int](9 - $c.GetBrightness() * 9)] }) }
  $b.Dispose(); [pscustomobject]@{ rows = $rows; colour = $colour }
}
