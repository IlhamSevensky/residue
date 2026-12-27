# Setup and Windows' Installed apps have to close a Residue that is open. Nothing here
# reads its window, so nothing else can be what keeps it running.
$oldSetup = (Resolve-Path "$OldDist\Residue-Staging-Setup.exe").Path
$installed = "$home1\residue-staging.exe"
Add-Type @"
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class Wins {
  delegate bool Each(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each f, IntPtr p);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  public static string[] Of(int id) {
    var l = new List<string>();
    EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == id) { var c = new StringBuilder(200); var t = new StringBuilder(200); GetClassName(h, c, 200); GetWindowText(h, t, 200); l.Add((IsWindowVisible(h) ? "visible " : "hidden ") + c + " '" + t + "'"); } return true; }, IntPtr.Zero);
    return l.ToArray();
  }
}
"@
function Stop-All { Get-Process | Where-Object Path -eq $installed | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 1 }
function Quietly($exe, $line) {
  Remove-Item "$tmp\said.txt" -ErrorAction SilentlyContinue
  $q = Start-Process $exe "$line --result `"$tmp\said.txt`"" -PassThru; $null = $q.Handle; $null = $q.WaitForExit(60000)
  "exit code $($q.ExitCode) $(Get-Content "$tmp\said.txt" -ErrorAction SilentlyContinue)"
}
foreach ($set in @(@('the build before', $oldSetup), @('the same build', $setupExe))) {
  Stop-All
  Note "$($set[0]) installed: $(Quietly $set[1] '--quiet')"
  $p = Start-Process $installed -PassThru; Start-Sleep 5
  Note "Its windows: $([Wins]::Of($p.Id) -join ', ')"
  $said = Quietly $setupExe '--quiet'
  Check "Updating $($set[0]) closes the open Residue and puts the new one in place" ($p.HasExited -and $said -match 'code 0' -and (Get-FileHash $installed).Hash -eq (Get-FileHash $gui).Hash) $said
  if ($p.HasExited) { continue }
  Note "Its windows afterwards: $([Wins]::Of($p.Id) -join ', ')"
  Shot "after-$($set[0] -replace ' ', '-')"
  # A person tries again, or opens Residue again.
  Note "Setup once more: $(Quietly $setupExe '--quiet')"
  $q = Start-Process $installed -PassThru; Start-Sleep 7; $q.Refresh()
  Check 'After that Residue can be opened again' (!$q.HasExited -and $q.MainWindowHandle -ne 0) "still running from before: $(!$p.HasExited); the new start $($q.HasExited ? 'ended by itself' : 'runs'), its windows: $([Wins]::Of($q.Id) -join ', ')"
  Shot "opened-again-$($set[0] -replace ' ', '-')"
}
Stop-All
Note "Installed for the uninstall: $(Quietly $setupExe '--quiet')"
$p = Start-Process $installed -PassThru; Start-Sleep 5
$said = Quietly $installed '--uninstall --quiet'
Start-Sleep 4
Check 'Uninstalling closes the open Residue' ($p.HasExited -and !(Test-Path $installed)) "$said; the open one ended: $($p.HasExited)"
