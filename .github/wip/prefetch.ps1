# Does Windows' own record of started programs (Prefetch) say which folders a program used?
$ErrorActionPreference = 'Continue'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Only on a GitHub runner.' }
$k = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters'
"OS $([Environment]::OSVersion.Version) $((Get-CimInstance Win32_OperatingSystem).Caption)"
"P EnablePrefetcher $((Get-ItemProperty $k -ErrorAction SilentlyContinue).EnablePrefetcher) SysMain $((Get-Service SysMain -ErrorAction SilentlyContinue).Status) $((Get-Service SysMain -ErrorAction SilentlyContinue).StartType)"
"P files before: $(@(Get-ChildItem C:\Windows\Prefetch\*.pf -ErrorAction SilentlyContinue).Count)"
Add-Type @"
using System; using System.IO; using System.Runtime.InteropServices; using System.Text;
public static class Pf {
  [DllImport("ntdll.dll")] static extern uint RtlGetCompressionWorkSpaceSize(ushort f, out uint a, out uint b);
  [DllImport("ntdll.dll")] static extern uint RtlDecompressBufferEx(ushort f, byte[] o, int ol, byte[] i, int il, out int fin, byte[] ws);
  public static byte[] Read(string p) {
    byte[] b = File.ReadAllBytes(p); if (b[0] != 'M' || b[1] != 'A' || b[2] != 'M') return b;
    int n = BitConverter.ToInt32(b, 4); byte[] c = new byte[b.Length - 8]; Array.Copy(b, 8, c, 0, c.Length);
    uint a, d; RtlGetCompressionWorkSpaceSize(4, out a, out d); byte[] o = new byte[n]; int fin;
    uint r = RtlDecompressBufferEx(4, o, n, c, c.Length, out fin, new byte[a]); if (r != 0) throw new Exception("status " + r.ToString("x")); return o; }
  public static string[] Names(byte[] b) { int at = BitConverter.ToInt32(b, 0x64), n = BitConverter.ToInt32(b, 0x68); return Encoding.Unicode.GetString(b, at, n).Split(new[]{'\0'}, StringSplitOptions.RemoveEmptyEntries); }
}
"@
function Look($title) {
  $all = @(Get-ChildItem C:\Windows\Prefetch\*.pf -ErrorAction SilentlyContinue); "P $title`: $($all.Count) files"
  foreach ($f in $all | Where-Object Name -match '^(VLC|KEEPASS|NOTEPAD\+|WINMERGE|7ZFM)') {
    try { $n = [Pf]::Names([Pf]::Read($f.FullName)); "P $($f.Name) $($f.Length) bytes, $($n.Count) names; in the user's folders or ProgramData:"; $n | Where-Object { $_ -match '\\USERS\\|\\PROGRAMDATA\\' } | Where-Object { $_ -notmatch 'MICROSOFT' } | Select-Object -First 10 | ForEach-Object { "P    $_" } } catch { "P $($f.Name) $_" }
  }
}
if ((Get-ItemProperty $k -ErrorAction SilentlyContinue).EnablePrefetcher -ne 3) { Set-ItemProperty $k EnablePrefetcher 3 -Type DWord; "P switched EnablePrefetcher on" }
Set-Service SysMain -StartupType Automatic; Start-Service SysMain; "P SysMain now $((Get-Service SysMain).Status)"
$began = Get-Date
$apps = (Get-Content tests/cloud/apps.json -Raw | ConvertFrom-Json).apps | Where-Object id -in 'keepassxc', 'notepadpp', 'winmerge', '7zip'
foreach ($a in $apps) {
  $ext = $a.args -eq 'msi' ? 'msi' : 'exe'; $f = "$env:RUNNER_TEMP\$($a.id).$ext"
  curl.exe -fsSL --retry 3 -o $f $a.url
  if ((Get-FileHash $f).Hash -ne $a.sha256) { "P $($a.id): another file"; continue }
  $p = $ext -eq 'msi' ? (Start-Process msiexec.exe "/i `"$f`" /qn /norestart" -PassThru) : (Start-Process $f $a.args -PassThru); $p.WaitForExit(120000) | Out-Null
  $exe = Join-Path $a.folder $a.run; if (!(Test-Path $exe)) { "P $($a.id): not installed"; continue }
  foreach ($i in 1, 2) { $p = $a.run_args ? (Start-Process $exe $a.run_args -PassThru) : (Start-Process $exe -PassThru); Start-Sleep 16; $null = $p.CloseMainWindow(); Start-Sleep 2; Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 2 }
}
Start-Sleep 25; "P new: $((Get-ChildItem C:\Windows\Prefetch\*.pf | Where-Object LastWriteTime -gt $began).Name -join ', ')"; Look 'after'
