# Every key and value of the registry where apps leave things, and the folders where they do,
# by name. Snap in lib.ps1 knows the usual places; this one is for the question whether
# something was there before an app, whatever kind of thing it is.
Add-Type -TypeDefinition @"
using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using Microsoft.Win32;
public static class Every {
  static readonly string[] Skip = { @"\Component Based Servicing", @"\SideBySide", @"\WindowsUpdate", @"\Components", @"\WOW6432Node\Classes", @"\ProfileNotification", @"\Wbem\Tracing", @"\Services\bam", @"\Services\Tcpip" };
  static void Walk(RegistryKey k, string at, List<string> to) {
    string[] values, subs;
    try { values = k.GetValueNames(); subs = k.GetSubKeyNames(); } catch { return; }
    foreach (var v in values) to.Add(at + " > " + v);
    foreach (var s in subs) {
      string p = at + "\\" + s; to.Add(p);
      if (Skip.Any(x => p.EndsWith(x, StringComparison.OrdinalIgnoreCase))) continue;
      try { using (var c = k.OpenSubKey(s)) if (c != null) Walk(c, p, to); } catch { }
    }
  }
  public static HashSet<string> Read(string[] keys, string[] folders, string[] flat) {
    var all = new ConcurrentBag<List<string>>();
    var jobs = new List<Tuple<RegistryKey, string>>();
    var top = new List<string>();
    foreach (var key in keys) {
      var hive = key.StartsWith("HKEY_LOCAL_MACHINE") ? Registry.LocalMachine : Registry.CurrentUser;
      var root = hive.OpenSubKey(key.Substring(key.IndexOf('\\') + 1)); if (root == null) continue;
      foreach (var v in root.GetValueNames()) top.Add(key + " > " + v);
      foreach (var s in root.GetSubKeyNames()) {
        string p = key + "\\" + s; top.Add(p);
        if (Skip.Any(x => p.EndsWith(x, StringComparison.OrdinalIgnoreCase))) continue;
        RegistryKey c = null; try { c = root.OpenSubKey(s); } catch { }
        if (c == null) continue;
        // One level more, so the big ones are shared out.
        try {
          foreach (var v in c.GetValueNames()) top.Add(p + " > " + v);
          foreach (var s2 in c.GetSubKeyNames()) {
            string p2 = p + "\\" + s2; top.Add(p2);
            if (Skip.Any(x => p2.EndsWith(x, StringComparison.OrdinalIgnoreCase))) continue;
            try { var c2 = c.OpenSubKey(s2); if (c2 != null) jobs.Add(Tuple.Create(c2, p2)); } catch { }
          }
        } catch { }
      }
    }
    all.Add(top);
    Parallel.ForEach(jobs, new ParallelOptions { MaxDegreeOfParallelism = 8 }, j => { var l = new List<string>(); using (j.Item1) Walk(j.Item1, j.Item2, l); all.Add(l); });
    var deep = new EnumerationOptions { RecurseSubdirectories = true, MaxRecursionDepth = 3, IgnoreInaccessible = true, AttributesToSkip = FileAttributes.ReparsePoint };
    var here = new EnumerationOptions { IgnoreInaccessible = true, AttributesToSkip = 0 };
    foreach (var f in folders) if (Directory.Exists(f)) all.Add(Directory.EnumerateDirectories(f, "*", deep).ToList());
    foreach (var f in flat) if (Directory.Exists(f)) all.Add(Directory.EnumerateFileSystemEntries(f, "*", here).ToList());
    var set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
    foreach (var l in all) foreach (var s in l) set.Add(s);
    return set;
  }
  public static string[] Since(HashSet<string> now, HashSet<string> old) { return now.Where(x => !old.Contains(x)).ToArray(); }
  // Those that are in one of these folders or keys.
  public static string[] Under(string[] all, string[] places) {
    return all.Where(x => places.Any(p => x.StartsWith(p + "\\", StringComparison.OrdinalIgnoreCase) || x.StartsWith(p + " > ", StringComparison.OrdinalIgnoreCase))).ToArray();
  }
  // Only the outermost of these.
  public static string[] Outer(string[] some) {
    var set = new HashSet<string>(some, StringComparer.OrdinalIgnoreCase);
    return some.Where(p => {
      int i = p.IndexOf(" > "); string q = i > 0 ? p.Substring(0, i) : null;
      if (q != null) { if (set.Contains(q)) return false; } else q = p;
      for (int j = q.LastIndexOf('\\'); j > 0; j = q.LastIndexOf('\\', j - 1)) if (set.Contains(q.Substring(0, j))) return false;
      return true;
    }).ToArray();
  }
}
"@
function Read-Everything {
  $w = [Diagnostics.Stopwatch]::StartNew()
  $up = $env:USERPROFILE
  $s = [Every]::Read(
    [string[]]@('HKEY_LOCAL_MACHINE\SOFTWARE', 'HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services', 'HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Session Manager', 'HKEY_CURRENT_USER\Software', 'HKEY_CURRENT_USER\AppEvents'),
    [string[]]@($env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramData, $env:APPDATA, $env:LOCALAPPDATA, "$up\AppData\LocalLow"),
    [string[]]@($up, "$env:LOCALAPPDATA\Temp", "$env:LOCALAPPDATA\CrashDumps", "$up\Desktop", "$env:PUBLIC\Desktop"))
  Write-Host "Read $($s.Count) names in $([int]$w.Elapsed.TotalSeconds) s"
  # Not unrolled into the pipeline.
  , $s
}
# How Read-Everything may call an item from a report. 32-bit programs see a part of the
# registry under another name.
function Places-Of($t) {
  $p = Place $t
  switch ($t.kind) {
    { $_ -in 'reg_key', 'reg_value' } {
      $p
      if ($p -match '\\SOFTWARE\\WOW6432Node\\Classes\\') { $p -replace '\\WOW6432Node\\Classes\\', '\Classes\WOW6432Node\'; $p -replace '\\WOW6432Node\\Classes\\', '\Classes\' }
    }
    'service' { "HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\$($t.name)" }
    'task' { "HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree\$($t.path.Trim('\'))" }
    default { $p }
  }
}
function Was-There($set, $t) { [bool](Places-Of $t | Where-Object { $set.Contains($_) }) }
# What a value or key says, short, to judge whose it is.
function Says($path) {
  try {
    $key, $name = $path -split ' > ', 2
    $k = Get-Item -LiteralPath "Registry::$key" -ErrorAction Stop
    $say = { param($k, $n) "$n = $(($k.GetValue($n, $null, 'DoNotExpandEnvironmentNames') | Select-Object -First 40) -join ' ')" }
    $all = if ($path -like '* > *') { & $say $k $name } else {
      $k.GetValueNames() | Select-Object -First 12 | ForEach-Object { & $say $k $_ }
      Get-ChildItem -LiteralPath $k.PSPath -Recurse -ErrorAction SilentlyContinue | Select-Object -First 25 | ForEach-Object { $c = $_; "[$($c.Name.Substring($k.Name.Length + 1))]"; $c.GetValueNames() | Select-Object -First 6 | ForEach-Object { & $say $c $_ } }
    }
    (($all -join '; ') -replace '\s+', ' ') -replace '(?<=.{700}).+'
  } catch { '' }
}
# Everything offered, with what is in it, for a person who judges whose it is.
function Save-Offers($findings, $before, $to) {
  @($findings | ForEach-Object {
      $f = $_; $t = $f.target
      [ordered]@{
        item = Show-Target $t; kind = $t.kind; class = $f.class; ticked = [bool]$f.would_preselect; view_only = "$($f.view_only)"; protected = "$($f.protected)"
        before = Was-There $before $t; why = @($f.evidence.detail)
        says = $t.kind -in 'reg_key', 'reg_value' ? (Says @(Places-Of $t | Where-Object { Test-Path -LiteralPath "Registry::$(($_ -split ' > ')[0])" })[0]) : $t.kind -eq 'folder' ? ((Get-ChildItem -LiteralPath $t.path -Force -ErrorAction SilentlyContinue | Select-Object -First 15 | ForEach-Object Name) -join '; ') : ''
      }
    }) | ConvertTo-Json -Depth 6 | Set-Content $to
}
