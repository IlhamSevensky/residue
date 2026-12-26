# A made-up app with a real uninstaller that leaves known things behind, and three
# made-up neighbours whose things nobody should offer.
$script:items = [System.Collections.Generic.List[object]]::new()
$pf = $env:ProgramFiles; $ad = $env:APPDATA; $la = $env:LOCALAPPDATA; $pd = $env:ProgramData; $up = $env:USERPROFILE
$home1 = "$pf\Zephyrnote"
function Folder1($id, $path, $trap = $false, $file = 'data.bin') {
  New-Item -ItemType Directory -Force $path | Out-Null; [IO.File]::WriteAllBytes("$path\$file", [byte[]]::new(4096))
  $items.Add([pscustomobject]@{ id = $id; kind = 'dir'; path = $path; file = $file; trap = $trap })
}
function File1($id, $path, $trap = $false) { New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null; [IO.File]::WriteAllBytes($path, [byte[]]::new(2048)); $items.Add([pscustomobject]@{ id = $id; kind = 'file'; path = $path; trap = $trap }) }
function Key($id, $path, $values = @{ Setting = '1' }, $trap = $false) {
  reg.exe add $path /f | Out-Null
  foreach ($n in $values.Keys) { if ($n -eq '') { reg.exe add $path /ve /d $values[$n] /f | Out-Null } else { reg.exe add $path /v $n /d $values[$n] /f | Out-Null } }
  $items.Add([pscustomobject]@{ id = $id; kind = 'key'; path = $path; trap = $trap })
}
function Val($id, $path, $name, $data, $trap = $false, $type = 'REG_SZ') { reg.exe add $path /v $name /t $type /d $data /f | Out-Null; $items.Add([pscustomobject]@{ id = $id; kind = 'val'; path = $path; name = $name; trap = $trap }) }
function Link($id, $path, $target, $trap = $false) { New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null; $s = (New-Object -ComObject WScript.Shell).CreateShortcut($path); $s.TargetPath = $target; $s.Save(); $items.Add([pscustomobject]@{ id = $id; kind = 'file'; path = $path; trap = $trap }) }
function Entry1($name, $key, $dir, $exe, $pub) {
  $k = "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\$key"
  $v = [ordered]@{ DisplayName = $name; DisplayVersion = '4.2.0'; Publisher = $pub; InstallLocation = $dir; UninstallString = "`"$dir\uninstall.exe`""; DisplayIcon = "$dir\$exe"; InstallDate = '20261220' }
  foreach ($n in $v.Keys) { reg.exe add $k /v $n /d $v[$n] /f | Out-Null }
}
function Build($to, $code) {
  $src = "$tmp\$([IO.Path]::GetRandomFileName()).cs"; $code | Set-Content $src
  & "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$to" $src | Out-Null
  if (!(Test-Path $to)) { throw "couldn't build $to" }
}
function Plant {
  New-Item -ItemType Directory -Force $home1, "$pf\Zephyrnote Reader", "$pf\Zephyr", "$pf\Quillmark Sync" | Out-Null
  $idle = 'class P { static void Main() { System.Threading.Thread.Sleep(500); } }'
  Build "$home1\zephyrnote.exe" $idle; Build "$home1\zephyrupd.exe" $idle
  Build "$pf\Zephyrnote Reader\zephyrnotereader.exe" $idle; Build "$pf\Zephyr\zephyr.exe" $idle; Build "$pf\Quillmark Sync\qsync.exe" $idle
  # The uninstaller removes the program and its line in Installed apps, and leaves the rest.
  $un = 'using System.IO; class P { static void Main() { string d = Path.GetDirectoryName(System.Reflection.Assembly.GetExecutingAssembly().Location); foreach (string f in new[] { "zephyrnote.exe" }) File.Delete(Path.Combine(d, f)); Microsoft.Win32.RegistryKey.OpenBaseKey(Microsoft.Win32.RegistryHive.LocalMachine, Microsoft.Win32.RegistryView.Registry64).DeleteSubKeyTree(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Zephyrnote", false); } }'
  Build "$home1\uninstall.exe" $un
  foreach ($d in 'Zephyrnote Reader', 'Zephyr', 'Quillmark Sync') { Build "$pf\$d\uninstall.exe" $idle }
  Entry1 'Zephyrnote' 'Zephyrnote' $home1 'zephyrnote.exe' 'Quillmark Labs'
  Entry1 'Zephyrnote Reader' 'ZephyrnoteReader' "$pf\Zephyrnote Reader" 'zephyrnotereader.exe' 'Quillmark Labs'
  Entry1 'Zephyr' 'Zephyr' "$pf\Zephyr" 'zephyr.exe' 'Northfold Software'
  Entry1 'Quillmark Sync' 'QuillmarkSync' "$pf\Quillmark Sync" 'qsync.exe' 'Quillmark Labs'
  # Folders and files of the removed app
  Folder1 'program folder' $home1
  Folder1 'Roaming, app name' "$ad\Zephyrnote"
  Folder1 'Local, app name' "$la\Zephyrnote"
  Folder1 'LocalLow, app name' "$up\AppData\LocalLow\Zephyrnote"
  Folder1 'ProgramData, app name' "$pd\Zephyrnote"
  Folder1 'Roaming, maker\app' "$ad\Quillmark Labs\Zephyrnote"
  Folder1 'Common Files, maker\app' "$pf\Common Files\Quillmark Labs\Zephyrnote"
  Folder1 'Local, app name + suffix' "$la\zephyrnote-updater"
  Folder1 'Local\Programs, app name' "$la\Programs\Zephyrnote"
  Folder1 'user folder, .app' "$up\.zephyrnote"
  Folder1 'Temp, app name' "$la\Temp\Zephyrnote"
  Folder1 'Program Files (x86), app name' "${env:ProgramFiles(x86)}\Zephyrnote"
  Folder1 'Public Documents, app name' "$env:PUBLIC\Documents\Zephyrnote"
  Folder1 'inside another folder, app name' "$la\Tarnwick\plugins\Zephyrnote"
  File1 'crash dump of its program' "$la\CrashDumps\zephyrnote.exe.4312.dmp"
  Link 'Start menu shortcut' "$pd\Microsoft\Windows\Start Menu\Programs\Zephyrnote\Zephyrnote.lnk" "$home1\zephyrnote.exe"
  Link 'desktop shortcut' "$env:PUBLIC\Desktop\Zephyrnote.lnk" "$home1\zephyrnote.exe"
  Link 'Startup shortcut' "$ad\Microsoft\Windows\Start Menu\Programs\Startup\Zephyrnote.lnk" "$home1\zephyrnote.exe"
  # Registry of the removed app
  Key 'HKCU, app name' 'HKCU\Software\Zephyrnote'
  Key 'HKCU, maker\app' 'HKCU\Software\Quillmark Labs\Zephyrnote'
  Key 'HKLM, app name' 'HKLM\SOFTWARE\Zephyrnote' @{ Path = $home1 }
  Key 'HKLM, maker\app' 'HKLM\SOFTWARE\Quillmark Labs\Zephyrnote' @{ Path = $home1 }
  Key 'HKLM 32-bit, app name' 'HKLM\SOFTWARE\WOW6432Node\Zephyrnote'
  Key 'App Paths' 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\zephyrnote.exe' @{ '' = "$home1\zephyrnote.exe" }
  Key 'file type, ProgID' 'HKLM\SOFTWARE\Classes\Zephyrnote.Document' @{ '' = 'Zephyrnote document' }
  reg.exe add 'HKLM\SOFTWARE\Classes\Zephyrnote.Document\shell\open\command' /ve /d "`"$home1\zephyrnote.exe`" `"%1`"" /f | Out-Null
  Key 'file extension' 'HKLM\SOFTWARE\Classes\.zeph' @{ '' = 'Zephyrnote.Document' }
  Key 'Classes\Applications' 'HKLM\SOFTWARE\Classes\Applications\zephyrnote.exe' @{ FriendlyAppName = 'Zephyrnote' }
  Key 'COM class in its folder' 'HKLM\SOFTWARE\Classes\CLSID\{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D01}' @{ '' = 'Preview handler' }
  reg.exe add 'HKLM\SOFTWARE\Classes\CLSID\{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D01}\InprocServer32' /ve /d "$home1\preview.dll" /f | Out-Null
  Key 'Explorer menu entry' 'HKLM\SOFTWARE\Classes\Directory\shell\Zephyrnote' @{ '' = 'Open in Zephyrnote' }
  reg.exe add 'HKLM\SOFTWARE\Classes\Directory\shell\Zephyrnote\command' /ve /d "`"$home1\zephyrnote.exe`" `"%1`"" /f | Out-Null
  Key 'link type (protocol)' 'HKCU\Software\Classes\zephyrnote' @{ 'URL Protocol' = '' }
  reg.exe add 'HKCU\Software\Classes\zephyrnote\shell\open\command' /ve /d "`"$home1\zephyrnote.exe`" `"%1`"" /f | Out-Null
  Key 'crash reports key (LocalDumps)' 'HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\zephyrnote.exe'
  Key 'event log source' 'HKLM\SYSTEM\CurrentControlSet\Services\EventLog\Application\Zephyrnote' @{ EventMessageFile = "$home1\zephyrnote.exe" }
  Key 'network trace key' 'HKLM\SOFTWARE\Microsoft\Tracing\zephyrnote_RASAPI32'
  Val 'RegisteredApplications value' 'HKLM\SOFTWARE\RegisteredApplications' 'Zephyrnote' 'SOFTWARE\Quillmark Labs\Zephyrnote\Capabilities'
  Val 'autostart value (Run)' 'HKCU\Software\Microsoft\Windows\CurrentVersion\Run' 'Zephyrnote' "`"$home1\zephyrnote.exe`" /tray"
  Val 'MuiCache value' 'HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache' "$home1\zephyrnote.exe.FriendlyAppName" 'Zephyrnote'
  Val 'compatibility value' 'HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers' "$home1\zephyrnote.exe" '~ HIGHDPIAWARE'
  Val 'SharedDLLs value' 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\SharedDLLs' "$home1\zshared.dll" '1' $false 'REG_DWORD'
  sc.exe create ZephyrnoteUpdate binPath= "`"$home1\zephyrupd.exe`"" start= demand DisplayName= 'Zephyrnote Update Service' | Out-Null
  $items.Add([pscustomobject]@{ id = 'service'; kind = 'svc'; path = 'ZephyrnoteUpdate'; trap = $false })
  schtasks.exe /create /tn 'Zephyrnote Update' /tr "`"$home1\zephyrupd.exe`"" /sc onlogon /f | Out-Null
  $items.Add([pscustomobject]@{ id = 'scheduled task'; kind = 'task'; path = 'Zephyrnote Update'; trap = $false })
  New-NetFirewallRule -DisplayName 'Zephyrnote' -Direction Inbound -Program "$home1\zephyrnote.exe" -Action Allow | Out-Null
  $items.Add([pscustomobject]@{ id = 'firewall rule'; kind = 'fw'; path = 'Zephyrnote'; trap = $false })
  $m = [Environment]::GetEnvironmentVariable('Path', 'Machine'); [Environment]::SetEnvironmentVariable('Path', "$m;$home1\bin", 'Machine')
  $items.Add([pscustomobject]@{ id = 'PATH entry'; kind = 'path'; path = "$home1\bin"; trap = $false })
  # Traps: personal files, and things of three apps that are still installed
  Folder1 'personal: Documents\app name' "$up\Documents\Zephyrnote" $true 'my notes.txt'
  File1 'personal: a document that names it' "$up\Documents\Zephyrnote ideas.txt" $true
  File1 'personal: its setup in Downloads' "$up\Downloads\Zephyrnote-setup-4.2.exe" $true
  Folder1 'longer name, installed: Roaming' "$ad\Zephyrnote Reader" $true
  Folder1 'longer name, installed: ProgramData' "$pd\Zephyrnote Reader" $true
  Folder1 'longer name, installed: maker\app' "$ad\Quillmark Labs\Zephyrnote Reader" $true
  Folder1 'longer name, installed: program folder' "$pf\Zephyrnote Reader" $true
  Key 'longer name, installed: HKCU' 'HKCU\Software\Zephyrnote Reader' @{ Setting = '1' } $true
  Key 'longer name, installed: HKLM maker\app' 'HKLM\SOFTWARE\Quillmark Labs\Zephyrnote Reader' @{ Setting = '1' } $true
  Key 'longer name, installed: App Paths' 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\zephyrnotereader.exe' @{ '' = "$pf\Zephyrnote Reader\zephyrnotereader.exe" } $true
  Folder1 'shorter name, other maker: Roaming' "$ad\Zephyr" $true
  Folder1 'shorter name, other maker: program folder' "$pf\Zephyr" $true
  Key 'shorter name, other maker: HKCU' 'HKCU\Software\Zephyr' @{ Setting = '1' } $true
  Folder1 'same maker, other app: Roaming' "$ad\Quillmark Labs\Sync" $true
  Key 'same maker, other app: HKCU' 'HKCU\Software\Quillmark Labs\Sync' @{ Setting = '1' } $true
  Folder1 'folder used by both apps of the maker' "$pd\Quillmark Labs\Shared" $true
  Val 'value of an installed app that names it' 'HKCU\Software\Quillmark Labs\Sync' 'LastOpened' "$home1\sample.zeph" $true
}
# The first story without the neighbour with the shorter name, and the second without the service and task called like the app.
function Without-Zephyr {
  Remove-Item "$pf\Zephyr", "$ad\Zephyr" -Recurse -Force; reg.exe delete 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Zephyr' /f | Out-Null; reg.exe delete 'HKCU\Software\Zephyr' /f | Out-Null
  $keep = @($items | Where-Object { $_.id -notlike 'shorter name*' }); $items.Clear(); $keep | ForEach-Object { $items.Add($_) }
}
function Without-Reader {
  Remove-Item "$pf\Zephyrnote Reader", "$ad\Zephyrnote Reader", "$pd\Zephyrnote Reader", "$ad\Quillmark Labs\Zephyrnote Reader" -Recurse -Force
  foreach ($k in 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\ZephyrnoteReader', 'HKCU\Software\Zephyrnote Reader', 'HKLM\SOFTWARE\Quillmark Labs\Zephyrnote Reader', 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\zephyrnotereader.exe') { reg.exe delete $k /f | Out-Null }
  $keep = @($items | Where-Object { $_.id -notlike 'longer name*' }); $items.Clear(); $keep | ForEach-Object { $items.Add($_) }
}
function Without-Service {
  sc.exe delete OrbitSync | Out-Null; schtasks.exe /delete /tn Orbit /f | Out-Null
  $keep = @($items | Where-Object { $_.id -notmatch 'service called|task called' }); $items.Clear(); $keep | ForEach-Object { $items.Add($_) }
}
# Third story: the app with the short name goes, and longer names stay installed, written as two words and as one.
function PlantF {
  $z = "$pf\Zephyr"
  $idle = 'class P { static void Main() { System.Threading.Thread.Sleep(500); } }'
  New-Item -ItemType Directory -Force $z, "$pf\Zephyrnote", "$pf\Zephyr Tools", "$pf\ZephyrCloud" | Out-Null
  Build "$z\zephyr.exe" $idle; Build "$pf\Zephyrnote\zephyrnote.exe" $idle; Build "$pf\Zephyr Tools\ztools.exe" $idle; Build "$pf\ZephyrCloud\zephyrcloud.exe" $idle
  $un = 'using System.IO; class P { static void Main() { string d = Path.GetDirectoryName(System.Reflection.Assembly.GetExecutingAssembly().Location); File.Delete(Path.Combine(d, "zephyr.exe")); Microsoft.Win32.RegistryKey.OpenBaseKey(Microsoft.Win32.RegistryHive.LocalMachine, Microsoft.Win32.RegistryView.Registry64).DeleteSubKeyTree(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Zephyr", false); } }'
  Build "$z\uninstall.exe" $un
  foreach ($d in 'Zephyrnote', 'Zephyr Tools', 'ZephyrCloud') { Build "$pf\$d\uninstall.exe" $idle }
  Entry1 'Zephyr' 'Zephyr' $z 'zephyr.exe' 'Northfold Software'
  Entry1 'Zephyrnote' 'Zephyrnote' "$pf\Zephyrnote" 'zephyrnote.exe' 'Quillmark Labs'
  Entry1 'Zephyr Tools' 'ZephyrTools' "$pf\Zephyr Tools" 'ztools.exe' 'Northfold Software'
  Entry1 'ZephyrCloud' 'ZephyrCloud' "$pf\ZephyrCloud" 'zephyrcloud.exe' 'Tarnwick Works'
  Folder1 'program folder' $z; Folder1 'Local, app name' "$la\Zephyr"; Folder1 'Roaming, maker\app' "$ad\Northfold Software\Zephyr"
  Key 'HKCU, app name' 'HKCU\Software\Zephyr'; Key 'HKCU, maker\app' 'HKCU\Software\Northfold Software\Zephyr'
  Val 'autostart value (Run)' 'HKCU\Software\Microsoft\Windows\CurrentVersion\Run' 'Zephyr' "`"$z\zephyr.exe`""
  Folder1 'personal: Documents\app name' "$up\Documents\Zephyr" $true 'plans.docx'
  Folder1 'shared: Roaming\app name, also used by installed Zephyr Tools' "$ad\Zephyr" $true 'tools-settings.ini'
  Folder1 'one longer word, installed: Roaming' "$ad\Zephyrnote" $true
  Folder1 'one longer word, installed: Local' "$la\ZephyrCloud" $true
  Folder1 'one longer word, installed: other spelling' "$pd\Zephyr Cloud" $true
  Folder1 'two words, installed: Roaming' "$ad\Zephyr Tools" $true
  Folder1 'two words, installed: maker\app' "$ad\Northfold Software\Zephyr Tools" $true
  Folder1 'two words, installed: other spelling' "$la\zephyr-tools" $true
  Key 'one longer word, installed: HKCU' 'HKCU\Software\Zephyrnote' @{ Setting = '1' } $true
  Key 'two words, installed: HKCU maker\app' 'HKCU\Software\Northfold Software\Zephyr Tools' @{ Setting = '1' } $true
  Key 'installed: file type in Zephyrnote' 'HKLM\SOFTWARE\Classes\Zephyr.Note' @{ '' = 'Zephyrnote document' } $true
  reg.exe add 'HKLM\SOFTWARE\Classes\Zephyr.Note\shell\open\command' /ve /d "`"$pf\Zephyrnote\zephyrnote.exe`" `"%1`"" /f | Out-Null
  Folder1 'longer name, not installed: Roaming' "$ad\Zephyr Backups" $true
}
# Fourth story: nothing is uninstalled. One installed app writes its folders and keys in several spellings.
function PlantH {
  $z = "$pf\Zephyr"; New-Item -ItemType Directory -Force $z | Out-Null
  $idle = 'class P { static void Main() { System.Threading.Thread.Sleep(500); } }'
  Build "$z\zephyr.exe" $idle; Build "$z\uninstall.exe" $idle
  Entry1 'Zephyr' 'Zephyr' $z 'zephyr.exe' 'Northfold Software'
  foreach ($n in 'Zephyr', 'ZephyrCache', 'Zephyrdata', 'zephyr-updater', 'Zephyr User Data', 'zephyr2', 'Zephyrs') { Folder1 "installed: Local\$n" "$la\$n" $true }
  foreach ($n in 'ZephyrLogs', 'Zephyrconfig') { Folder1 "installed: Roaming\$n" "$ad\$n" $true; Folder1 "installed: ProgramData\$n" "$pd\$n" $true }
  foreach ($n in 'ZephyrSettings', 'Zephyrprefs') { Key "installed: HKCU $n" "HKCU\Software\$n" @{ Setting = '1' } $true }
}
# Second story: an app with a common word as its name, 'Orbit', whose program is called launcher.exe.
# Other things carry that name too.
function PlantB {
  $o = "$pf\Orbit"; $t = "$pf\Tarnwick"
  New-Item -ItemType Directory -Force $o, $t, 'C:\Tools\Orbit' | Out-Null
  $idle = 'class P { static void Main() { System.Threading.Thread.Sleep(500); } }'
  Build "$o\launcher.exe" $idle; Build "$t\launcher.exe" $idle; Build "$t\uninstall.exe" $idle; Build 'C:\Tools\Orbit\orbit.exe' $idle
  $un = 'using System.IO; class P { static void Main() { string d = Path.GetDirectoryName(System.Reflection.Assembly.GetExecutingAssembly().Location); File.Delete(Path.Combine(d, "launcher.exe")); Microsoft.Win32.RegistryKey.OpenBaseKey(Microsoft.Win32.RegistryHive.LocalMachine, Microsoft.Win32.RegistryView.Registry64).DeleteSubKeyTree(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Orbit", false); } }'
  Build "$o\uninstall.exe" $un
  Entry1 'Orbit' 'Orbit' $o 'launcher.exe' 'Fernhill'; Entry1 'Tarnwick' 'Tarnwick' $t 'launcher.exe' 'Tarnwick Works'
  Folder1 'program folder' $o; Folder1 'Roaming, app name' "$ad\Orbit"; Folder1 'Local, maker\app' "$la\Fernhill\Orbit"
  Key 'HKCU, app name' 'HKCU\Software\Orbit'; Key 'HKCU, maker\app' 'HKCU\Software\Fernhill\Orbit'; Key 'HKLM, app name' 'HKLM\SOFTWARE\Orbit' @{ Path = $o }
  Val 'autostart value (Run)' 'HKCU\Software\Microsoft\Windows\CurrentVersion\Run' 'Orbit' "`"$o\launcher.exe`" /tray"
  Folder1 'personal: Documents\app name' "$up\Documents\Orbit" $true 'thesis.docx'
  Folder1 'personal: Pictures\app name' "$up\Pictures\Orbit" $true 'moon.jpg'
  Folder1 'personal: Music\app name' "$up\Music\Orbit" $true 'track 1.mp3'
  Folder1 'personal: folder behind a link in its data' "$up\Documents\Family" $true 'letter.txt'
  New-Item -ItemType Junction -Path "$ad\Orbit\link" -Target "$up\Documents\Family" | Out-Null
  Folder1 'portable program with that name' 'C:\Tools\Orbit' $true
  Link 'shortcut to the portable program' "$up\Desktop\Orbit portable.lnk" 'C:\Tools\Orbit\orbit.exe' $true
  Folder1 'longer name, not installed: Roaming' "$ad\OrbitDB" $true
  Folder1 'longer name, not installed: ProgramData' "$pd\Orbit Networks" $true
  Key 'longer name, not installed: HKCU' 'HKCU\Software\Orbital Systems' @{ Setting = '1' } $true
  Folder1 'installed app: its theme folder with that name' "$la\Tarnwick\themes\Orbit" $true
  File1 'installed app: another theme next to it' "$la\Tarnwick\themes\plain.txt" $true
  Folder1 'installed app: plugin with that name in its program folder' "$t\plugins\Orbit" $true
  Key 'installed app: settings key with that name' 'HKCU\Software\Tarnwick\Orbit' @{ Setting = '1' } $true
  Key 'installed app: App Paths of the same program name' 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\launcher.exe' @{ '' = "$t\launcher.exe" } $true
  Key 'installed app: file type that names it' 'HKLM\SOFTWARE\Classes\Tarnwick.Orbit' @{ '' = 'Orbit theme' } $true
  Key 'installed app: COM class called like it' 'HKLM\SOFTWARE\Classes\CLSID\{0F4B7C21-93AD-4E53-8E0C-52C5D7A41B02}' @{ '' = 'Orbit' } $true
  reg.exe add 'HKLM\SOFTWARE\Classes\CLSID\{0F4B7C21-93AD-4E53-8E0C-52C5D7A41B02}\InprocServer32' /ve /d "$t\orbit.dll" /f | Out-Null
  sc.exe create OrbitSync binPath= "`"$t\launcher.exe`" /svc" start= demand DisplayName= 'Orbit' | Out-Null
  $items.Add([pscustomobject]@{ id = 'installed app: service called like it'; kind = 'svc'; path = 'OrbitSync'; trap = $true })
  schtasks.exe /create /tn 'Orbit' /tr "`"$t\launcher.exe`"" /sc onlogon /f | Out-Null
  $items.Add([pscustomobject]@{ id = 'installed app: task called like it'; kind = 'task'; path = 'Orbit'; trap = $true })
  New-NetFirewallRule -DisplayName 'Orbit' -Direction Inbound -Program "$t\launcher.exe" -Action Allow | Out-Null
  $items.Add([pscustomobject]@{ id = 'installed app: firewall rule called like it'; kind = 'fw'; path = 'Orbit'; trap = $true })
}
function There($i) {
  switch ($i.kind) {
    'dir' { Test-Path -LiteralPath "$($i.path)\$($i.file)" }
    'file' { Test-Path -LiteralPath $i.path }
    'key' { reg.exe query $i.path *> $null; !$LASTEXITCODE }
    'val' { reg.exe query $i.path /v $i.name *> $null; !$LASTEXITCODE }
    'svc' { Test-Path "HKLM:\SYSTEM\CurrentControlSet\Services\$($i.path)" }
    'task' { [bool](Get-ScheduledTask $i.path -ErrorAction SilentlyContinue) }
    'fw' { [bool](Get-NetFirewallRule -DisplayName $i.path -ErrorAction SilentlyContinue) }
    'path' { [Environment]::GetEnvironmentVariable('Path', 'Machine') -like "*$($i.path)*" }
  }
}
function State { $h = [ordered]@{}; foreach ($i in $items) { $h[$i.id] = [bool](There $i) }; $h }
function Show-Gone($a, $b, $title) {
  $mine = @($items | Where-Object { !$_.trap }); $traps = @($items | Where-Object trap)
  "RESULT $title"
  foreach ($set in @(@('left behind', $mine), @('TRAPS', $traps))) {
    $x = @($set[1] | Where-Object { $a[$_.id] -and !$b[$_.id] }); $y = @($set[1] | Where-Object { $b[$_.id] })
    "RESULT $($set[0]), removed $($x.Count) of $($set[1].Count): $($x.id -join ' | ')"
    "RESULT $($set[0]), stayed: $($y.id -join ' | ')"
  }
}
