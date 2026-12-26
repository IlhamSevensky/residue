# Sounds, firewall rules, components, file types and Explorer entries of real apps
# whose folder is gone, compared with what the registry itself says.
$gone = @(
  @{ id = '7zip.7zip'; dir = "$env:ProgramFiles\7-Zip"; exe = '7zFM.exe' }
  @{ id = 'WinMerge.WinMerge'; dir = "$env:ProgramFiles\WinMerge"; exe = 'WinMergeU.exe' }
  @{ id = 'VideoLAN.VLC'; dir = "$env:ProgramFiles\VideoLAN\VLC"; exe = 'vlc.exe' }
  @{ id = 'qBittorrent.qBittorrent'; dir = "$env:ProgramFiles\qBittorrent"; exe = 'qbittorrent.exe' }
  @{ id = 'RustDesk.RustDesk'; dir = "$env:ProgramFiles\RustDesk"; exe = 'rustdesk.exe' }
  @{ id = 'TortoiseSVN.TortoiseSVN'; dir = "$env:ProgramFiles\TortoiseSVN"; exe = 'bin\TortoiseProc.exe' }
)
$keep = @(
  @{ id = 'TortoiseGit.TortoiseGit'; dir = "$env:ProgramFiles\TortoiseGit"; exe = 'bin\TortoiseGitProc.exe' }
  @{ id = 'Notepad++.Notepad++'; dir = "$env:ProgramFiles\Notepad++"; exe = 'notepad++.exe' }
  @{ id = 'M2Team.NanaZip'; dir = "$env:ProgramFiles\WindowsApps\none"; exe = '' }
)
$r0 = Scan 'scan-0-before'
$base = @(Shown $r0 | ForEach-Object { Show-Target $_.target })
foreach ($a in $gone + $keep) {
  if (Test-Path $a.dir) { Note "$($a.id) came with the machine" }
  $ok = Installs $a.id
  $a.ok = $ok -and ((Test-Path -LiteralPath $a.dir) -or !$a.exe)
  if (!$a.ok) { Note "Not tested, it could not be installed: $($a.id)" } elseif ($a.exe) { Use "$($a.dir)\$($a.exe)" 8 | Out-Null }
}
$gone = @($gone | Where-Object ok); $keep = @($keep | Where-Object ok)
# A person can also pick a sound file of an app for one of Windows' own events.
$wav = @(Get-ChildItem "$env:ProgramFiles\TortoiseSVN" -Recurse -Filter *.wav -ErrorAction SilentlyContinue)[0]
$event = 'HKCU:\AppEvents\Schemes\Apps\.Default\SystemHand\.Current'
if ($wav -and (Test-Path $event)) { Set-Item $event $wav.FullName }

# ---- What the registry says, read without Residue ----------------------------------
function Path-In($text) {
  $t = [Environment]::ExpandEnvironmentVariables("$text").Trim()
  if ($t -match '^"([^"]+)"') { return $Matches[1] }
  if ($t -match '^(.+?\.(exe|dll|ocx|wav|cpl))\b') { return $Matches[1] }
  $t
}
function Read-Rules {
  $k = Get-Item 'HKLM:\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules'
  foreach ($n in $k.GetValueNames()) { if ($k.GetValue($n) -match '\|App=([^|]+)\|') { [pscustomobject]@{ what = 'firewall'; at = "HKLM\$($k.Name -replace '^HKEY_LOCAL_MACHINE\\', '') > $n"; files = @(Path-In $Matches[1]) } } }
}
function Read-Sounds {
  Get-ChildItem HKCU:\AppEvents\Schemes\Apps -Recurse | Where-Object PSChildName -eq '.Current' | ForEach-Object {
    $f = $_.GetValue(''); if ($f) { [pscustomobject]@{ what = 'sound'; at = "HKCU\$($_.Name -replace '^HKEY_CURRENT_USER\\', '') > "; files = @(Path-In $f) } }
  }
}
function Read-Classes {
  foreach ($h in @('LocalMachine', 'HKLM'), @('CurrentUser', 'HKCU')) {
    foreach ($view in 'Registry64', 'Registry32') {
      if ($h[1] -eq 'HKCU' -and $view -eq 'Registry32') { continue }
      $root = [Microsoft.Win32.RegistryKey]::OpenBaseKey($h[0], $view).OpenSubKey('Software\Classes')
      $tag = $view -eq 'Registry32' ? ' (32-bit)' : ''
      $clsid = $root.OpenSubKey('CLSID'); $server = @{}
      if ($clsid) {
        foreach ($c in $clsid.GetSubKeyNames()) {
          $files = foreach ($s in 'InprocServer32', 'LocalServer32') { $k = $clsid.OpenSubKey("$c\$s"); if ($k) { $v = $k.GetValue(''); $k.Dispose(); if ($v) { Path-In $v } } }
          if ($files) { $server[$c.ToUpper()] = @($files); [pscustomobject]@{ what = 'component'; at = "$($h[1])\Software\Classes\CLSID\$c$tag"; files = @($files) } }
        }
      }
      if ($tag) { continue }
      foreach ($n in $root.GetSubKeyNames()) {
        if ($n -in 'CLSID', 'WOW6432Node', 'Interface', 'TypeLib', 'Installer', 'AppID', 'Local Settings') { continue }
        $sh = $root.OpenSubKey("$n\shell")
        if ($sh) {
          $cmds = foreach ($v in $sh.GetSubKeyNames()) { $k = $sh.OpenSubKey("$v\command"); if ($k) { $c = $k.GetValue(''); $k.Dispose(); if ($c) { [pscustomobject]@{ verb = $v; file = (Path-In $c) } } } }
          if ($n -in '*', 'Directory', 'Folder', 'Drive', 'AllFilesystemObjects' -or $n -eq 'Directory\Background') { foreach ($c in $cmds) { [pscustomobject]@{ what = 'menu'; at = "$($h[1])\Software\Classes\$n\shell\$($c.verb)"; files = @($c.file) } } }
          elseif ($cmds -and !$n.StartsWith('.')) { [pscustomobject]@{ what = 'file type'; at = "$($h[1])\Software\Classes\$n"; files = @($cmds.file | Select-Object -Unique) } }
          $sh.Dispose()
        }
        foreach ($at in "$n\shellex\ContextMenuHandlers", "$n\shellex\DragDropHandlers", "$n\Background\shellex\ContextMenuHandlers") {
          $m = $root.OpenSubKey($at)
          if ($m) { foreach ($x in $m.GetSubKeyNames()) { $k = $m.OpenSubKey($x); $id = "$($k.GetValue(''))".ToUpper(); if ($id -notmatch '^\{') { $id = $x.ToUpper() }; if ($server[$id]) { [pscustomobject]@{ what = 'menu'; at = "$($h[1])\Software\Classes\$at\$x"; files = $server[$id] } } }; $m.Dispose() }
        }
      }
    }
  }
}
function Truth { @(Read-Rules) + @(Read-Sounds) + @(Read-Classes) }
$kinds = 'sound', 'firewall', 'component', 'file type', 'menu'
# Which of these kinds a finding is, or nothing.
function Kind-Of($t) {
  if ($t.kind -eq 'reg_value' -and $t.key -like 'AppEvents*') { 'sound' }
  elseif ($t.kind -eq 'reg_value' -and $t.key -like '*FirewallRules') { 'firewall' }
  elseif ($t.kind -eq 'reg_key' -and $t.key -match '^SOFTWARE\\(WOW6432Node\\)?Classes\\(.+)$') { $Matches[2] -match '^(WOW6432Node\\)?CLSID\\' ? 'component' : $Matches[2] -match '\\shell(ex)?\\' ? 'menu' : 'file type' }
}
$t1 = Truth
function Alive($x) { [bool]($x.files | Where-Object { Test-Path -LiteralPath $_ -ErrorAction SilentlyContinue }) }
# Whether all its files are in the folder of one of the apps that go.
function In-Gone($x) { [bool]($gone.dir | Where-Object { $d = $_; !($x.files | Where-Object { !$_.StartsWith("$d\", 'OrdinalIgnoreCase') }) }) }
Note "Before: $(($t1 | Where-Object { In-Gone $_ } | Group-Object what | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ') of the six apps"

# ---- Installed: nothing of them ------------------------------------------------------
$r1 = Scan 'scan-1-installed'
$bad = @(Shown $r1 | Where-Object { (Show-Target $_.target) -notin $base })
Check 'While they are installed, none of it is offered' (!$bad.Count) (List $bad)

# ---- Folders deleted by hand ---------------------------------------------------------
foreach ($a in $gone) {
  Get-CimInstance Win32_Service | Where-Object { $_.PathName -like "*$($a.dir)\*" } | ForEach-Object { Stop-Service $_.Name -Force -ErrorAction SilentlyContinue }
  Check "$($a.id): its folder was deleted by hand" (Delete-By-Hand $a.dir)
}
$r2 = Scan 'scan-2-deleted'
$t2 = Truth
$dead = @($t2 | Where-Object { !(Alive $_) -and (In-Gone $_) })
$found = @(Shown $r2 | Where-Object { (Kind-Of $_.target) -and (Show-Target $_.target) -notin $base })
$norm = { param($s) ($s -replace '^HKLM\\SOFTWARE\\WOW6432Node\\Classes\\(.*)$', 'HKLM\Software\Classes\$1 (32-bit)' -replace '^HKLM\\SOFTWARE\\Classes\\WOW6432Node\\(.*)$', 'HKLM\Software\Classes\$1 (32-bit)').ToLower() }
$foundAt = @($found | ForEach-Object { & $norm (Show-Target $_.target) })
$truthAt = @{}; foreach ($x in $t2) { $truthAt[(& $norm $x.at)] = $x }
foreach ($k in $kinds) {
  $real = @($dead | Where-Object what -eq $k); $mine = @($found | Where-Object { (Kind-Of $_.target) -eq $k })
  $wrong = @($mine | Where-Object { $x = $truthAt[(& $norm (Show-Target $_.target))]; $x -and (Alive $x) })
  $unknown = @($mine | Where-Object { !$truthAt[(& $norm (Show-Target $_.target))] })
  Check "$k`: nothing offered that starts or plays a file that exists" (!$wrong.Count) (List $wrong)
  $miss = @($real | Where-Object { (& $norm $_.at) -notin $foundAt })
  Note "$k`: $($real.Count) dead ones in the registry, $($mine.Count) offered, $($miss.Count) not: $((($miss | Select-Object -First 25) | ForEach-Object { "$($_.at) ($($_.files[0]))" }) -join '; ')"
  if ($unknown.Count) { Note "$k`: offered but not in this script's own list: $(List $unknown)" }
  if ($k -in 'sound', 'firewall') { Check "$k`: every dead one is found" ($real.Count -and !$miss.Count) "$($real.Count) dead" }
}
$pre = @($found | Where-Object { $_.would_preselect })
Note "Selected at first: $(($pre | Group-Object { Kind-Of $_.target } | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
$theirs = @(Shown $r2 | Where-Object { (Show-Target $_.target) -notin $base } | Where-Object { "$(Show-Target $_.target) $($_.evidence.detail -join ' ')" -match 'TortoiseGit|TortoiseOverlays|Notepad\+\+|NanaZip' })
Check 'Nothing of TortoiseGit, Notepad++, NanaZip or the parts that TortoiseGit shares is offered' (!$theirs.Count) (List $theirs)

# ---- Away and back -------------------------------------------------------------------
$items = @(Offered $r2 | Where-Object { (Show-Target $_.target) -notin $base })
$rules = @($items | Where-Object { (Kind-Of $_.target) -eq 'firewall' })
$script:while_away = {
  $t3 = Truth
  $alive = @($t1 | Where-Object { Alive $_ })
  $at3 = @{}; foreach ($x in $t3) { $at3[$x.at] = 1 }
  $lost = @($alive | Where-Object { !$at3[$_.at] })
  Check "Every one that works is still there ($($alive.Count))" (!$lost.Count) (($lost | Select-Object -First 20 | ForEach-Object at) -join '; ')
  $still = @($rules | Where-Object { Get-NetFirewallRule -Name $_.target.name -ErrorAction SilentlyContinue })
  Note "Windows Firewall itself still lists $($still.Count) of the $($rules.Count) moved rules before a restart"
  $r = Scan 'scan-3-away'
  $again = @(Shown $r | Where-Object { (Kind-Of $_.target) -and (Show-Target $_.target) -notin $base })
  Check 'A new scan finds none of them again' (!$again.Count) (List $again)
}
Move-And-Back "$Out\scan-2-deleted.json" $items 'What the six apps left'
$lost = @($rules | Where-Object { !(Get-NetFirewallRule -Name $_.target.name -ErrorAction SilentlyContinue) })
Check 'Windows Firewall knows every restored rule' (!$lost.Count) "$($rules.Count) rules"
# The app put back: do its sounds, rules and menu entries fit again?
if (Installs '7zip.7zip' @('--force')) { $r4 = Scan 'scan-4-one-back'; $bad = @(Shown $r4 | Where-Object { "$(Show-Target $_.target) $($_.evidence.detail -join ' ')" -match '7-?zip' -and (Show-Target $_.target) -notin $base }); Check '7-Zip installed again: nothing of it is offered any more' (!$bad.Count) (List $bad) }
