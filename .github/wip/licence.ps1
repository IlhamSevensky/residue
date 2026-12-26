# Opens the setup only as far as its licence page, prints the text and closes it.
# Nothing is accepted and nothing is installed.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Only on a GitHub runner.' }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class U {
  public delegate bool P(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(P p, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr h, P p, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, int m, IntPtr w, StringBuilder l);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, int m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, int m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  public static string Cls(IntPtr h){ var s=new StringBuilder(256); GetClassName(h,s,256); return s.ToString(); }
  public static string Txt(IntPtr h){ int n=(int)SendMessage(h,0xE,IntPtr.Zero,IntPtr.Zero); var s=new StringBuilder(n+2); SendMessage(h,0xD,(IntPtr)(n+1),s); return s.ToString(); }
  public static List<IntPtr> Tops(){ var r=new List<IntPtr>(); EnumWindows((h,l)=>{ if(IsWindowVisible(h)) r.Add(h); return true; },IntPtr.Zero); return r; }
  public static List<IntPtr> Kids(IntPtr p){ var r=new List<IntPtr>(); EnumChildWindows(p,(h,l)=>{ r.Add(h); return true; },IntPtr.Zero); return r; }
}
"@
New-Item -ItemType Directory -Force out | Out-Null
$t = (New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\revo").FullName
function Shot($n) { $s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $b = New-Object System.Drawing.Bitmap $s.Width, $s.Height; [System.Drawing.Graphics]::FromImage($b).CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save("$pwd\out\$n.png"); $b.Dispose() }
curl.exe -fsSL --retry 3 -o "$t\revosetup.exe" https://revouninstaller.b-cdn.net/ruf275/revosetup.exe
curl.exe -fsSL --retry 3 -o "$t\portable.zip" https://revouninstaller.b-cdn.net/ruf275/RevoUninstaller_Portable.zip
Get-ChildItem $t | ForEach-Object { "$($_.Name) $($_.Length) $((Get-FileHash $_.FullName).Hash)" }
$sig = Get-AuthenticodeSignature "$t\revosetup.exe"; "signature: $($sig.Status) $($sig.SignerCertificate.Subject)"
Add-Type -AssemblyName System.IO.Compression.FileSystem
$z = [IO.Compression.ZipFile]::OpenRead("$t\portable.zip")
'--- portable: names'; $z.Entries | Where-Object { $_.FullName -notmatch '\\lang|/lang' } | Select-Object -First 60 | ForEach-Object { "$($_.FullName) $($_.Length)" }
foreach ($e in $z.Entries | Where-Object { $_.FullName -match 'licen|eula|agree|\.(txt|rtf)$' -and $_.Length -lt 200kb -and $_.FullName -notmatch 'lang' }) { "--- $($e.FullName)"; $r = New-Object IO.StreamReader $e.Open(); $r.ReadToEnd(); $r.Close() }
$z.Dispose()
$before = @([U]::Tops())
$p = Start-Process "$t\revosetup.exe" -PassThru
for ($step = 1; $step -le 6; $step++) {
  Start-Sleep 6; Shot "step-$step"
  $tops = @([U]::Tops() | Where-Object { $_ -notin $before })
  $done = $false
  foreach ($w in $tops) {
    "--- window [$([U]::Cls($w))] $([U]::Txt($w))"
    $kids = @([U]::Kids($w) | Where-Object { [U]::IsWindowVisible($_) })
    foreach ($k in $kids) { $x = [U]::Txt($k); if ($x) { "[$([U]::Cls($k))] $x" }; if ([U]::Cls($k) -match 'RichEdit' -and $x.Length -gt 400) { $done = $true } }
    if ($done) { break }
    # Only the language question and a welcome page are passed. Never a page with an "accept" choice.
    if ($kids | Where-Object { [U]::Txt($_) -match 'accept|agree' }) { $done = $true; break }
    $b = $kids | Where-Object { [U]::Cls($_) -match 'Button' -and ([U]::Txt($_) -replace '&', '') -match '^(OK|Next)' } | Select-Object -First 1
    if ($b) { "pressing $([U]::Txt($b))"; [U]::PostMessage($b, 0xF5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; break }
  }
  if ($done) { break }
}
Get-Process | Where-Object { $_.Path -like "$t*" -or $_.Name -like 'revosetup*' } | Stop-Process -Force
