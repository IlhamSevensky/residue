# Throwaway: how the app's window answers the end of a session, a second start,
# a forced end, and a slow start with work left over from last time.
$ErrorActionPreference = 'Continue'
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text; using System.Collections.Generic;
public class W {
  [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeoutW(IntPtr h, uint m, IntPtr w, IntPtr l, uint f, uint t, out IntPtr r);
  [DllImport("user32.dll")] public static extern bool IsHungAppWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool EnumWindows(E e, IntPtr l); delegate bool E(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  public static List<string> Of(uint pid) { var o = new List<string>(); EnumWindows((h,l)=>{ uint p; GetWindowThreadProcessId(h, out p); if (p==pid) { var c=new StringBuilder(200); var t=new StringBuilder(200); GetClassNameW(h,c,200); GetWindowTextW(h,t,200); o.Add(h.ToInt64()+"|"+IsWindowVisible(h)+"|"+c+"|"+t);} return true; }, IntPtr.Zero); return o; }
}
'@
$exe = (Resolve-Path target/release/residue-app.exe).Path
$data = "$env:LOCALAPPDATA\Residue Staging"
function Start-App { $p = Start-Process $exe -PassThru; $null = $p.Handle; $sw=[Diagnostics.Stopwatch]::StartNew(); while ($sw.Elapsed.TotalSeconds -lt 90) { $p.Refresh(); if ($p.HasExited) { break }; $v = [W]::Of($p.Id) | ? { $_ -match '\|True\|.*Residue' }; if ($v) { break }; Start-Sleep -Milliseconds 50 }; "window after $([int]$sw.Elapsed.TotalMilliseconds) ms: $($v -join ' ; ')" | Out-Host; $p }
function Handle($p) { [IntPtr][long](([W]::Of($p.Id) | ? { $_ -match '\|True\|.*Residue' } | select -First 1).Split('|')[0]) }

"== FIRST START"; $p = Start-App; Start-Sleep 3
"all windows of it:"; [W]::Of($p.Id)
"== SECOND START"; $q = Start-App; Start-Sleep 2; "both running: $(!$p.HasExited -and !$q.HasExited)"; Stop-Process $q -Force
"== END OF SESSION"
$h = Handle $p; $r = [IntPtr]::Zero
$sw=[Diagnostics.Stopwatch]::StartNew()
$ok = [W]::SendMessageTimeoutW($h, 0x11, [IntPtr]::Zero, [IntPtr]::Zero, 2, 8000, [ref]$r)
"WM_QUERYENDSESSION: answered $ok, value $r, after $($sw.ElapsedMilliseconds) ms"
$ok = [W]::SendMessageTimeoutW($h, 0x16, [IntPtr]1, [IntPtr]::Zero, 2, 8000, [ref]$r)
Start-Sleep 3; $p.Refresh(); "WM_ENDSESSION: answered $ok; still running 3 s later: $(!$p.HasExited)"
"== CLOSE BUTTON"; $null=[W]::SendMessageTimeoutW($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero, 2, 8000, [ref]$r); Start-Sleep 3; $p.Refresh(); "still running: $(!$p.HasExited), code $($p.ExitCode)"

"== A DELETION LEFT OVER FROM LAST TIME"
$b = "$data\quarantine\20260101-000000-abcd"; $files = 60000
New-Item -ItemType Directory -Force "$b\items\1\Harbor" | Out-Null
$sw=[Diagnostics.Stopwatch]::StartNew()
1..60 | % { $d = "$b\items\1\Harbor\d$_"; [IO.Directory]::CreateDirectory($d) | Out-Null; 1..1000 | % { [IO.File]::WriteAllText("$d\$_.txt", 'x') } }
"planted $files files in $([int]$sw.Elapsed.TotalSeconds) s"
@{ manifest_version=1; batch='20260101-000000-abcd'; group='g'; tool_version='0'; channel='staging'; scope='user'; created_at='2026-01-01T00:00:00Z'; items=@(@{ n=1; state='deleted'; target=@{kind='folder'; path='C:\Users\x\AppData\Local\Harbor'}; app='Harbor'; class='proof' }) } | ConvertTo-Json -Depth 6 | Set-Content "$b\manifest.json"
$p = Start-App; "left over is gone now: $(!(Test-Path $b))"
if (Test-Path $b) { Get-ChildItem $b -Name }
Stop-Process $p -Force -ErrorAction SilentlyContinue

"== FOLDER MEMORY DAMAGED"
New-Item -ItemType Directory -Force $data | Out-Null
'{"version":1,"owners":[{"path":"C:\\ProgramData\\HarborOld","app":"Harbor","last_seen":"2026-01-01"}]}' | Set-Content "$data\history.json"
$f = [IO.File]::Open("$data\history.json", 'Open', 'Read', 'Write')   # held as a virus scanner could
$j = Start-Job { Start-Sleep 4 } 
& ./target/release/residue.exe scan --out r0.json | Select-Object -Last 1
$f.Close()
"old entry still there after a scan while the file was busy: $((Get-Content "$data\history.json" -Raw) -match 'HarborOld')"
& ./target/release/residue.exe scan --out r1.json | Select-Object -Last 1
"after the next scan: $((Get-Content "$data\history.json" -Raw) -match 'HarborOld')"

"== RECORDER ENDED BY FORCE"
$cli = (Resolve-Path target/release/residue.exe).Path
$si = New-Object Diagnostics.ProcessStartInfo $cli, 'record'; $si.RedirectStandardInput=$true; $si.UseShellExecute=$false
$r1 = [Diagnostics.Process]::Start($si); Start-Sleep 12
"sessions while recording: $((logman query -ets | Select-String Residue) -join ';')"
"a second Residue sees: "; & $cli record 2>&1 | Select-Object -Last 2
"it is still recording: $(!$r1.HasExited)"
Stop-Process $r1 -Force; Start-Sleep 2
"sessions after the forced end: $((logman query -ets | Select-String Residue) -join ';')"
Start-Sleep 20
"20 s later: $((logman query -ets | Select-String Residue) -join ';')"
& $cli record --discard
"after discard: $((logman query -ets | Select-String Residue) -join ';')"
logman stop 'Residue Staging recorder' -ets | Out-Null

"== NO GRAPHICS DRIVER"
$env:SLINT_DEBUG_PERFORMANCE=''; "runner display: $((Get-CimInstance Win32_VideoController).Name -join ', ')"
