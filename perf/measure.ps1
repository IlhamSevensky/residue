# Compares exe/before, exe/staging and exe/now on this machine, in turns.
$ErrorActionPreference = 'Stop'
$versions = 'before', 'staging', 'now' | Where-Object { Test-Path "exe/$_/residue.exe" }
function Median($v) { $s = @($v | Sort-Object); $s[[int][math]::Floor($s.Count / 2)] }

"== File size (bytes)"
foreach ($v in $versions) { Get-ChildItem "exe/$v" | ForEach-Object { '{0,-8} {1,-18} {2,12:n0}' -f $v, $_.Name, $_.Length } }

Add-Type -TypeDefinition @'
using System; using System.IO; using System.Diagnostics; using System.Runtime.InteropServices; using System.Text; using System.Threading;
public static class M {
  public static void Fill(string root, int folders, int files) {
    var data = new byte[700];
    for (int d = 0; d < folders; d++) {
      var dir = Path.Combine(root, "part" + (d / 50), "sub" + d); Directory.CreateDirectory(dir);
      for (int f = 0; f < files; f++) File.WriteAllBytes(Path.Combine(dir, "f" + f + ".dat"), data);
    }
  }
  delegate bool E(IntPtr w, IntPtr l);
  [DllImport("user32")] static extern bool EnumWindows(E e, IntPtr l);
  [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint p);
  [DllImport("user32")] static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32")] static extern bool PostMessage(IntPtr w, uint m, IntPtr a, IntPtr b);
  [DllImport("user32")] static extern IntPtr GetDC(IntPtr w);
  [DllImport("user32")] static extern int ReleaseDC(IntPtr w, IntPtr dc);
  [DllImport("gdi32")] static extern uint GetPixel(IntPtr dc, int x, int y);
  [DllImport("user32")] static extern bool GetWindowRect(IntPtr w, out R r);
  struct R { public int l, t, r, b; }
  static IntPtr Find(int pid) { IntPtr found = IntPtr.Zero; EnumWindows((w, l) => { uint p; GetWindowThreadProcessId(w, out p); R r; if (p == pid && IsWindowVisible(w) && GetWindowRect(w, out r) && r.r - r.l > 300) { found = w; return false; } return true; }, IntPtr.Zero); return found; }
  // Until the window shows, until the scan button is drawn, then memory and CPU time.
  public static double[] Start(string exe) {
    var t = Stopwatch.StartNew(); var p = Process.Start(new ProcessStartInfo(exe, "--as-is") { UseShellExecute = false });
    IntPtr w = IntPtr.Zero; double shown = -1, drawn = -1;
    while (t.ElapsedMilliseconds < 20000) {
      if (w == IntPtr.Zero) { w = Find(p.Id); if (w != IntPtr.Zero) shown = t.Elapsed.TotalMilliseconds; }
      else {
        R r; GetWindowRect(w, out r); var dc = GetDC(IntPtr.Zero); int teal = 0;
        for (int i = 0; i < 24 && teal == 0; i++) { uint c = GetPixel(dc, (r.l + r.r) / 2 + 60, r.t + (r.b - r.t) * (20 + i * 3) / 100); int cr = (int)(c & 255), cg = (int)(c >> 8 & 255), cb = (int)(c >> 16 & 255); if (cg > 140 && cr < 110 && cb > 120) teal++; }
        ReleaseDC(IntPtr.Zero, dc);
        if (teal > 0) { drawn = t.Elapsed.TotalMilliseconds; break; }
      }
      Thread.Sleep(4);
    }
    Thread.Sleep(3000); p.Refresh();
    var res = new double[] { shown, drawn, p.TotalProcessorTime.TotalMilliseconds, p.WorkingSet64 / 1048576.0, p.PrivateMemorySize64 / 1048576.0 };
    var cpu = p.TotalProcessorTime.TotalMilliseconds; Thread.Sleep(2000); p.Refresh();
    Array.Resize(ref res, 6); res[5] = p.TotalProcessorTime.TotalMilliseconds - cpu;
    if (w != IntPtr.Zero) PostMessage(w, 0x10, IntPtr.Zero, IntPtr.Zero);
    if (!p.WaitForExit(5000)) p.Kill();
    return res;
  }
  public static double[] Run(string exe, string args) {
    var t = Stopwatch.StartNew(); var p = Process.Start(new ProcessStartInfo(exe, args) { UseShellExecute = false, RedirectStandardOutput = true });
    double peak = 0; p.OutputDataReceived += (s, e) => { }; p.BeginOutputReadLine();
    while (!p.WaitForExit(15)) { try { p.Refresh(); peak = Math.Max(peak, p.PeakWorkingSet64); } catch { } }
    return new double[] { t.Elapsed.TotalMilliseconds, peak / 1048576.0, p.ExitCode };
  }
}
'@

function Scans($title, $times) {
  "== $title"
  $r = @{}; foreach ($v in $versions) { $r[$v] = @() }
  for ($i = 0; $i -lt $times; $i++) {
    foreach ($v in $versions) { $x = [M]::Run((Resolve-Path "exe/$v/residue.exe"), "scan --out $env:TEMP\$v.json"); $r[$v] += , $x; '{0,-8} {1,8:n0} ms {2,7:n0} MB peak  exit {3}' -f $v, $x[0], $x[1], $x[2] }
  }
  foreach ($v in $versions) { '{0,-8} median {1:n0} ms' -f $v, (Median ($r[$v] | ForEach-Object { $_[0] })) }
}
Scans 'Scan, as the machine is (the first one fills the file cache)' 16
'== Where the time goes'; foreach ($v in 'before', 'now') { "--- $v"; & "exe/$v/scan_times.exe" | Select-Object -First 45 }

"== Making large folders: 90,000 files"
[M]::Fill('C:\Program Files\Zephyrold', 400, 150); [M]::Fill("$env:LOCALAPPDATA\Orbitold", 200, 150)
Scans 'Scan with two large leftover folders' 3
"== Moving and restoring the large folder"
$moves = @{}; $backs = @{}; foreach ($v in $versions) { $moves[$v] = @(); $backs[$v] = @() }
foreach ($n in 1..5) { foreach ($v in $versions) {
  $exe = Resolve-Path "exe/$v/residue.exe"
  & $exe scan --out "$env:TEMP\$v.json" | Out-Null
  $rep = Get-Content "$env:TEMP\$v.json" -Raw | ConvertFrom-Json
  $f = $rep.findings | Where-Object { $_.target.path -eq 'C:\Program Files\Zephyrold' }
  if (-not $f) { "$v doesn't list it"; continue }
  $m = [M]::Run($exe, "remove $env:TEMP\$v.json $($f.id)"); $gone = -not (Test-Path 'C:\Program Files\Zephyrold')
  $id = [regex]::Matches((& $exe quarantine | Out-String), '\d{8}-\d{6}-[0-9a-f]+').Value | Sort-Object | Select-Object -Last 1
  $b = [M]::Run($exe, "restore $id"); $back = @(Get-ChildItem 'C:\Program Files\Zephyrold' -Recurse -File -ErrorAction SilentlyContinue).Count
  '{0,-8} move {1,8:n0} ms exit {2} gone {3}   restore {4,8:n0} ms exit {5} files {6}' -f $v, $m[0], $m[2], $gone, $b[0], $b[2], $back
  if ($n -gt 1) { $moves[$v] += $m[0]; $backs[$v] += $b[0] }
} }
foreach ($v in $versions) { '{0,-8} median move {1:n0} ms, restore {2:n0} ms' -f $v, (Median $moves[$v]), (Median $backs[$v]) }

"== 170 registry entries, in turns"
foreach ($n in 1..6) { foreach ($v in $versions) { & "exe/$v/many_items.exe" | ForEach-Object { '{0,-8} {1}' -f $v, $_ } } }

"== Start of the app (ms to the window, ms to the drawn button, CPU ms, MB working set, MB private, CPU ms in 2 idle s)"
$r = @{}; foreach ($v in $versions) { $r[$v] = @() }
for ($i = 0; $i -lt 6; $i++) { foreach ($v in $versions) { $x = [M]::Start((Resolve-Path "exe/$v/residue-app.exe")); if ($i) { $r[$v] += , $x }; '{0,-8} {1}' -f $v, (($x | ForEach-Object { '{0,8:n0}' -f $_ }) -join ' ') } }
foreach ($v in $versions) { '{0,-8} median {1}' -f $v, ((0..5 | ForEach-Object { $c = $_; '{0,8:n0}' -f (Median ($r[$v] | ForEach-Object { $_[$c] })) }) -join ' ') }
Get-ChildItem "$env:LOCALAPPDATA\Residue Staging" -ErrorAction SilentlyContinue | ForEach-Object Name
Get-Content "$env:LOCALAPPDATA\Residue Staging\settings.json" -ErrorAction SilentlyContinue
