# Sounds, firewall rules, components, file types and Explorer entries of real apps
# whose folder is gone, compared with what the registry itself says.
$gone = @(
  @{ id = '7zip.7zip'; at = '7-Zip'; exe = '7zFM.exe' }
  @{ id = 'WinMerge.WinMerge'; at = 'WinMerge'; exe = 'WinMergeU.exe' }
  @{ id = 'VideoLAN.VLC'; at = 'VideoLAN\VLC'; exe = 'vlc.exe' }
  @{ id = 'qBittorrent.qBittorrent'; at = 'qBittorrent'; exe = 'qbittorrent.exe' }
  @{ id = 'Pidgin.Pidgin'; at = 'Pidgin'; exe = 'pidgin.exe' }
  @{ id = 'TortoiseSVN.TortoiseSVN'; at = 'TortoiseSVN'; exe = 'bin\TortoiseProc.exe' }
)
$keep = @(
  @{ id = 'TortoiseGit.TortoiseGit'; at = 'TortoiseGit'; exe = 'bin\TortoiseGitProc.exe' }
  @{ id = 'Notepad++.Notepad++'; at = 'Notepad++'; exe = 'notepad++.exe' }
)
$r0 = Scan 'scan-0-before'
$base = @(Shown $r0 | ForEach-Object { Show-Target $_.target })
$classes0 = Class-Keys
$dvd = { $k = Get-Item 'HKLM:\SOFTWARE\Classes\DVD' -ErrorAction SilentlyContinue; $k ? ((Get-KeyPrint $k) -replace '^(K \S*) .*$', '$1') -join ' / ' : 'not there' }
Note "Windows' own file type DVD before any app: $(& $dvd)"
foreach ($a in $gone + $keep) {
  $a.ok = ((Installs $a.id @('--scope', 'machine')) -or (Installs $a.id)) -and (Find-App $a)
  if ($a.ok) { Use "$($a.dir)\$($a.exe)" 8 | Out-Null }
}
Installs 'M2Team.NanaZip' | Out-Null
Note "The same with VLC installed: $(& $dvd)"
$gone = @($gone | Where-Object ok); $keep = @($keep | Where-Object ok)
# A person can also pick a sound file of an app for one of Windows' own events.
$wav = @($gone.dir | ForEach-Object { Get-ChildItem -LiteralPath $_ -Recurse -Filter *.wav -ErrorAction SilentlyContinue })
$events = 'HKCU:\AppEvents\Schemes\Apps\.Default\SystemHand\.Current', 'HKCU:\AppEvents\Schemes\Apps\Explorer\Navigating\.Current'
for ($i = 0; $i -lt 2 -and $i -lt $wav.Count; $i++) { if (!(Test-Path $events[$i])) { New-Item $events[$i] -Force | Out-Null }; Set-Item $events[$i] $wav[$i].FullName }
Note "Sound files of the apps: $($wav.Count); two of them were chosen for sounds of Windows: $(($wav | Select-Object -First 2).FullName -join '; ')"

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
$norm = { param($s) ($s -replace '^(HKLM\\SOFTWARE\\WOW6432Node\\.*) \(32-bit\)$', '$1' -replace '^HKLM\\SOFTWARE\\WOW6432Node\\Classes\\(.*)$', 'HKLM\Software\Classes\$1 (32-bit)' -replace '^HKLM\\SOFTWARE\\Classes\\WOW6432Node\\(.*)$', 'HKLM\Software\Classes\$1 (32-bit)').ToLower() }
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
# 7-Zip itself came with the machine, so what it had before is its own.
$notTheirs = @($found | Where-Object { (Was-Class $classes0 $_.target) -and $_.app_guess -notmatch '7-?zip' })
Check 'No file type, component or menu entry is offered that was there before the apps' (!$notTheirs.Count) (List $notTheirs)
Note "DVD with VLC's folder deleted: $(& $dvd)"
$at = @(Shown $r2 | ForEach-Object { & $norm (Show-Target $_.target) } | ForEach-Object { $_ -replace ' \(32-bit\)$', '' } | Group-Object | Where-Object { $_.Count -gt 1 -and $_.Name -notmatch 'clsid' })
Check 'Nothing is listed twice under two names' (!$at.Count) (($at | ForEach-Object { "$($_.Name) x$($_.Count)" }) -join '; ')
Note "The old build lists those twice as well: $(@(Shown (First-Scan 'scan-2-old' (Resolve-Path "$OldDist\residue-cli-staging.exe").Path) | Where-Object { (Show-Target $_.target) -match 'Applications.vlc' }).Count) times vlc.exe"
$pre = @($found | Where-Object { $_.would_preselect })
Note "Selected at first: $(($pre | Group-Object { Kind-Of $_.target } | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
$theirs = @(Shown $r2 | Where-Object { (Show-Target $_.target) -notin $base } | Where-Object { "$(Show-Target $_.target) $($_.evidence.detail -join ' ')" -match 'TortoiseGit|TortoiseOverlays|Notepad\+\+|NanaZip|\\Subversion' })
Check 'Nothing of TortoiseGit, Notepad++, NanaZip or what Tortoise apps share is offered' (!$theirs.Count) (List $theirs)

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
