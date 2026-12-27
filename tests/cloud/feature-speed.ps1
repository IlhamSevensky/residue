# How long a scan takes and how much memory it uses, next to the build before, on a machine
# with many apps. The two take turns, so whatever Windows does meanwhile hits both.
Add-Type @"
using System; using System.Diagnostics; using System.Runtime.InteropServices;
public static class Mem {
  [StructLayout(LayoutKind.Sequential)] struct C { public uint cb, faults; public UIntPtr peakWs, ws, a, b, c, d, pagefile, peakPagefile; }
  [DllImport("psapi.dll", SetLastError=true)] static extern bool GetProcessMemoryInfo(IntPtr h, out C c, uint size);
  // Works for a program that has ended too, while its handle is open.
  public static double[] Of(Process p) { C c; if (!GetProcessMemoryInfo(p.Handle, out c, (uint)Marshal.SizeOf(typeof(C)))) return new double[] { 0, 0 }; return new double[] { (double)c.peakWs / 1048576, (double)c.peakPagefile / 1048576 }; }
}
"@
$old = (Resolve-Path "$OldDist\residue-cli-staging.exe").Path
$oldGui = (Resolve-Path "$OldDist\Residue-Staging-Portable.exe").Path
$ids = '7zip.7zip', 'WinMerge.WinMerge', 'VideoLAN.VLC', 'Audacity.Audacity', 'Notepad++.Notepad++', 'KeePassXCTeam.KeePassXC', 'Mozilla.Thunderbird', 'VSCodium.VSCodium', 'Inkscape.Inkscape', 'ShareX.ShareX', 'SumatraPDF.SumatraPDF', 'HandBrake.HandBrake'
$n = @($ids | Where-Object { Installs $_ }).Count
Note "$n more apps on the machine; $(@(& $cli apps --json | ConvertFrom-Json -Depth 20).Count) in Installed apps, $(@(& $old apps --json | ConvertFrom-Json -Depth 20).Count) for the build before"
Start-Sleep 20
function One($exe) {
  $w = [Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process $exe "scan --out `"$tmp\speed.json`"" -PassThru -NoNewWindow -RedirectStandardOutput "$tmp\speed.txt"; $null = $p.Handle
  $p.WaitForExit(); $ms = $w.Elapsed.TotalMilliseconds
  $m = [Mem]::Of($p)
  [pscustomobject]@{ ms = $ms; cpu = $p.TotalProcessorTime.TotalMilliseconds; ws = $m[0]; commit = $m[1] }
}
function Median($x) { $s = @($x | Sort-Object); [Math]::Round($s[[int][Math]::Floor($s.Count / 2)], 1) }
function Say-It($name, $r) { "$name`: median $(Median $r.ms) ms (fastest $([int]($r.ms | Measure-Object -Minimum).Minimum), slowest $([int]($r.ms | Measure-Object -Maximum).Maximum)), processor $(Median $r.cpu) ms, memory at most $(Median $r.ws) MB ($(Median $r.commit) MB of its own)" }
1..3 | ForEach-Object { One $cli; One $old } | Out-Null   # Windows reads everything from the disk the first times
$a = @(); $b = @()
foreach ($i in 1..25) { if ($i % 2) { $a += One $cli; $b += One $old } else { $b += One $old; $a += One $cli } }
Note (Say-It 'A scan, this build' $a); Note (Say-It 'A scan, the build before' $b)
$more = (Median $a.ms) / (Median $b.ms)
Check 'A scan takes at most a tenth longer than before' ($more -le 1.10) "$([Math]::Round(($more - 1) * 100, 1)) %"
Check 'and at most a tenth more memory' ((Median $a.ws) -le (Median $b.ws) * 1.10) "$(Median $a.ws) and $(Median $b.ws) MB"

# ---- With the service on ------------------------------------------------------------------
$p = Start-Process $setupExe '--quiet', '--record-apps' -PassThru -Wait
Start-Sleep 5
$c = @(); $d = @()
foreach ($i in 1..15) { $c += One $cli }
Note (Say-It 'A scan, this build, with the service on' $c)
$srv = Get-Process residue-recorder-staging
$t0 = $srv.TotalProcessorTime.TotalMilliseconds; $w = [Diagnostics.Stopwatch]::StartNew()
Start-Sleep 90; $srv.Refresh()
Note "The service: $([Math]::Round($srv.PrivateMemorySize64 / 1MB, 1)) MB of its own, $([Math]::Round($srv.WorkingSet64 / 1MB, 1)) MB in memory; in $([int]$w.Elapsed.TotalSeconds) quiet seconds it used $([Math]::Round($srv.TotalProcessorTime.TotalMilliseconds - $t0)) ms of the processor"
Check 'The service is small and quiet' ($srv.PrivateMemorySize64 -lt 6MB -and ($srv.TotalProcessorTime.TotalMilliseconds - $t0) -lt 900)

# ---- The window ----------------------------------------------------------------------------
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch {}
foreach ($set in @(@('this build', $gui), @('the build before', $oldGui), @('this build again', $gui), @('the build before again', $oldGui))) {
  Start-App $set[1]; Wait 3000
  $app.Refresh(); $idle = $app.PrivateMemorySize64 / 1MB
  $w = [Diagnostics.Stopwatch]::StartNew(); Press 'Scan' -pick { param($a) $a | Sort-Object { $_.Current.BoundingRectangle.X } | Select-Object -Last 1 }; Await 'Export report' 180 | Out-Null; $s = $w.ElapsedMilliseconds
  Wait 4000; $app.Refresh()
  $t0 = $app.TotalProcessorTime.TotalMilliseconds; Start-Sleep 10; $app.Refresh()
  Note "The window, $($set[0]): $([Math]::Round($idle)) MB of its own when open, $([Math]::Round($app.PrivateMemorySize64 / 1MB)) MB with the results; open after $($opened.ms) ms, results after $s ms; doing nothing it uses $([Math]::Round(($app.TotalProcessorTime.TotalMilliseconds - $t0) / 100, 1)) % of one core"
  Stop-Process -Id $app.Id -Force; $script:app = $null; Wait 800
}
$p = Start-Process "$home1\residue-staging.exe" '--uninstall', '--quiet', '--remove-data' -PassThru -Wait
