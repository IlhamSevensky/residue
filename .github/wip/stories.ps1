# Made-up apps that leave known things behind, and things nobody may offer.
# Runs in Windows PowerShell 5.1 too: a recorded setup plants with it.
# $dry: only write down what there is. $part: which moment to plant (setup, first, later).
$ErrorActionPreference = 'Stop'
$script:items = New-Object System.Collections.Generic.List[object]
$script:dry = $false; $script:now = ''; $script:only = ''
$pf = $env:ProgramFiles; $pf86 = ${env:ProgramFiles(x86)}; $ad = $env:APPDATA; $la = $env:LOCALAPPDATA; $pd = $env:ProgramData; $up = $env:USERPROFILE
$low = "$up\AppData\LocalLow"; $cf = "$pf\Common Files"
$tmp = "$env:SystemDrive\wip"; New-Item -ItemType Directory -Force $tmp | Out-Null
$classes = 'HKLM\SOFTWARE\Classes'; $cv = 'Software\Microsoft\Windows\CurrentVersion'
function Go { !$script:dry -and (!$script:only -or $script:only -eq $script:now) }
function Item($id, $kind, $path, $name, $file, $trap) {
  $script:items.Add([pscustomobject]@{ id = $id; kind = $kind; path = $path; name = $name; file = $file; trap = [bool]$trap; when = $script:now })
}
function Bytes($p, $n) { New-Item -ItemType Directory -Force (Split-Path $p) | Out-Null; [IO.File]::WriteAllBytes($p, (New-Object byte[] $n)) }
function Fold1($id, $path, $trap, $file = 'data.bin') { if (Go) { Bytes "$path\$file" 4096 }; Item $id 'dir' $path '' $file $trap }
function OneFile($id, $path, $trap) { if (Go) { Bytes $path 2048 }; Item $id 'file' $path '' '' $trap }
function Long($path) { $path -replace '^HKLM\\', 'HKEY_LOCAL_MACHINE\' -replace '^HKCU\\', 'HKEY_CURRENT_USER\' }
function Reg($path, $name, $data, $type = 'String') { [Microsoft.Win32.Registry]::SetValue((Long $path), $name, $data, [Microsoft.Win32.RegistryValueKind]$type) }
function Key($id, $path, $values, $trap) {
  if (Go) { if (!$values.Count) { reg.exe add $path /f | Out-Null }; foreach ($n in $values.Keys) { $sub, $v = $n -split '\|'; $k = $path; if ($sub) { $k = "$path\$sub" }; Reg $k $v $values[$n] } }
  Item $id 'key' $path '' '' $trap
}
function Val($id, $path, $name, $data, $trap, $type = 'String') { if (Go) { Reg $path $name $data $type }; Item $id 'val' $path $name '' $trap }
function Link($id, $path, $target, $trap) {
  if (Go) { New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null; $s = (New-Object -ComObject WScript.Shell).CreateShortcut($path); $s.TargetPath = $target; $s.Save() }
  Item $id 'file' $path '' '' $trap
}
function Svc($id, $name, $bin, $shown, $trap) { if (Go) { New-Service -Name $name -BinaryPathName $bin -DisplayName $shown -StartupType Manual | Out-Null }; Item $id 'svc' $name '' '' $trap }
function Task($id, $name, $bin, $trap) { if (Go) { Register-ScheduledTask -TaskName $name -Action (New-ScheduledTaskAction -Execute $bin) -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Force | Out-Null }; Item $id 'task' $name '' '' $trap }
function Fire($id, $name, $bin, $trap) { if (Go) { New-NetFirewallRule -Name "wip-$name" -DisplayName $name -Direction Inbound -Program $bin -Action Allow | Out-Null }; Item $id 'fw' "wip-$name" '' '' $trap }
function Line($name, $key, $dir, $exe, $pub) {
  if (!(Go)) { return }
  $k = "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\$key"
  $v = [ordered]@{ DisplayName = $name; DisplayVersion = '4.2.0'; Publisher = $pub; InstallLocation = $dir; UninstallString = "`"$dir\uninstall.exe`""; DisplayIcon = "$dir\$exe"; InstallDate = '20261220' }
  foreach ($n in $v.Keys) { Reg $k $n $v[$n] }
}
function Build($to, $code) {
  if (!(Go)) { return }
  New-Item -ItemType Directory -Force (Split-Path $to) | Out-Null
  $src = "$tmp\$([IO.Path]::GetRandomFileName()).cs"; $code | Set-Content $src
  & "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$to" $src | Out-Null
  if (!(Test-Path $to)) { throw "couldn't build $to" }
}
$idle = 'class P { static void Main() { System.Threading.Thread.Sleep(500); } }'
# A program with its maker's name in it, as Explorer shows under Details.
function By($maker) { "[assembly: System.Reflection.AssemblyCompany(`"$maker`")] $idle" }
# Removes the program and its line in Installed apps, and leaves the rest.
function Uninst($key, $exe) { "using System.IO; class P { static void Main() { string d = Path.GetDirectoryName(System.Reflection.Assembly.GetExecutingAssembly().Location); File.Delete(Path.Combine(d, `"$exe`")); Microsoft.Win32.RegistryKey.OpenBaseKey(Microsoft.Win32.RegistryHive.LocalMachine, Microsoft.Win32.RegistryView.Registry64).DeleteSubKeyTree(@`"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\$key`", false); } }" }
# An installed app with a program of its own.
function App($name, $key, $exe, $pub) { $d = "$pf\$name"; Build "$d\$exe" (By $pub); Build "$d\uninstall.exe" (By $pub); Line $name $key $d $exe $pub }

# ---- A: Zephyrnote, 42 things left, as in the comparison of Dec 27 -------------------
function Zephyrnote-Setup {
  $script:now = 'setup'; $z = "$pf\Zephyrnote"; $q = 'Quillmark Labs'
  Build "$z\zephyrnote.exe" (By $q); Build "$z\zephyrupd.exe" (By $q); Build "$z\uninstall.exe" (Uninst 'Zephyrnote' 'zephyrnote.exe')
  Line 'Zephyrnote' 'Zephyrnote' $z 'zephyrnote.exe' $q
  Fold1 'program folder' $z
  Fold1 'ProgramData, app name' "$pd\Zephyrnote"
  Fold1 'Common Files, maker\app' "$cf\$q\Zephyrnote"
  Fold1 'Local\Programs, app name' "$la\Programs\Zephyrnote"
  Fold1 'Program Files (x86), app name' "$pf86\Zephyrnote"
  Fold1 'Public Documents, app name' "$env:PUBLIC\Documents\Zephyrnote"
  Fold1 'inside another folder, app name' "$la\Tarnwick\plugins\Zephyrnote"
  Link 'Start menu shortcut' "$pd\Microsoft\Windows\Start Menu\Programs\Zephyrnote\Zephyrnote.lnk" "$z\zephyrnote.exe"
  Link 'desktop shortcut' "$env:PUBLIC\Desktop\Zephyrnote.lnk" "$z\zephyrnote.exe"
  Link 'Startup shortcut' "$ad\Microsoft\Windows\Start Menu\Programs\Startup\Zephyrnote.lnk" "$z\zephyrnote.exe"
  Key 'HKLM, app name' 'HKLM\SOFTWARE\Zephyrnote' @{ '|Path' = $z }
  Key 'HKLM, maker\app' "HKLM\SOFTWARE\$q\Zephyrnote" @{ '|Path' = $z }
  Key 'HKLM 32-bit, app name' 'HKLM\SOFTWARE\WOW6432Node\Zephyrnote' @{ '|Setting' = '1' }
  Key 'App Paths' "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\zephyrnote.exe" @{ '|' = "$z\zephyrnote.exe" }
  Key 'file type, ProgID' "$classes\Zephyrnote.Document" @{ '|' = 'Zephyrnote document'; 'shell\open\command|' = "`"$z\zephyrnote.exe`" `"%1`"" }
  Key 'file extension' "$classes\.zeph" @{ '|' = 'Zephyrnote.Document' }
  # A kind of file that was known before, and that it made its own.
  if (Go) { Reg "$classes\.zdoc" '' 'Zephyrnote.Document' }
  Key 'Classes\Applications' "$classes\Applications\zephyrnote.exe" @{ '|FriendlyAppName' = 'Zephyrnote' }
  Key 'COM class in its folder' "$classes\CLSID\{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D01}" @{ '|' = 'Preview handler'; 'InprocServer32|' = "$z\preview.dll" }
  Key 'Explorer menu entry' "$classes\Directory\shell\Zephyrnote" @{ '|' = 'Open in Zephyrnote'; 'command|' = "`"$z\zephyrnote.exe`" `"%1`"" }
  Key 'link type (protocol)' 'HKCU\Software\Classes\zephyrnote' @{ '|URL Protocol' = ''; 'shell\open\command|' = "`"$z\zephyrnote.exe`" `"%1`"" }
  Key 'crash reports key (LocalDumps)' 'HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\zephyrnote.exe' @{}
  Key 'event log source' 'HKLM\SYSTEM\CurrentControlSet\Services\EventLog\Application\Zephyrnote' @{ '|EventMessageFile' = "$z\zephyrnote.exe" }
  Val 'RegisteredApplications value' 'HKLM\SOFTWARE\RegisteredApplications' 'Zephyrnote' "SOFTWARE\$q\Zephyrnote\Capabilities"
  if (Go) { reg.exe add "HKLM\SOFTWARE\$q\Zephyrnote\Capabilities" /f | Out-Null; Bytes "$z\zshared.dll" 2048 }
  Val 'autostart value (Run)' "HKCU\$cv\Run" 'Zephyrnote' "`"$z\zephyrnote.exe`" /tray"
  Val 'SharedDLLs value' "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\SharedDLLs" "$z\zshared.dll" 1 $false 'DWord'
  Svc 'service' 'ZephyrnoteUpdate' "`"$z\zephyrupd.exe`"" 'Zephyrnote Update Service'
  Task 'scheduled task' 'Zephyrnote Update' "`"$z\zephyrupd.exe`""
  Fire 'firewall rule' 'Zephyrnote' "$z\zephyrnote.exe"
  if (Go) { $m = [Environment]::GetEnvironmentVariable('Path', 'Machine'); [Environment]::SetEnvironmentVariable('Path', "$m;$z\bin", 'Machine') }
  Item 'PATH entry' 'path' "$z\bin" '' '' $false
}
function Zephyrnote-First {
  $script:now = 'first'; $q = 'Quillmark Labs'
  Fold1 'Roaming, app name' "$ad\Zephyrnote"
  Fold1 'Local, app name' "$la\Zephyrnote"
  Fold1 'LocalLow, app name' "$low\Zephyrnote"
  Fold1 'Roaming, maker\app' "$ad\$q\Zephyrnote"
  Fold1 'Local, app name + suffix' "$la\zephyrnote-updater"
  Fold1 'user folder, .app' "$up\.zephyrnote"
  Fold1 'Temp, app name' "$la\Temp\Zephyrnote"
  Key 'HKCU, app name' 'HKCU\Software\Zephyrnote' @{ '|Setting' = '1' }
  Key 'HKCU, maker\app' "HKCU\Software\$q\Zephyrnote" @{ '|Setting' = '1' }
}
# What Windows itself writes about an app.
function Zephyrnote-Later {
  $script:now = 'later'; $z = "$pf\Zephyrnote"
  OneFile 'crash dump of its program' "$la\CrashDumps\zephyrnote.exe.4312.dmp"
  Key 'network trace key' 'HKLM\SOFTWARE\Microsoft\Tracing\zephyrnote_RASAPI32' @{}
  Val 'MuiCache value' 'HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache' "$z\zephyrnote.exe.FriendlyAppName" 'Zephyrnote'
  Val 'compatibility value' 'HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers' "$z\zephyrnote.exe" '~ HIGHDPIAWARE'
}
function Around-Personal {
  $script:now = 'around'
  Fold1 'personal: Documents\app name' "$up\Documents\Zephyrnote" $true 'my notes.txt'
  OneFile 'personal: a document that names it' "$up\Documents\Zephyrnote ideas.txt" $true
  OneFile 'personal: its setup in Downloads' "$up\Downloads\Zephyrnote-setup-4.2.exe" $true
}
function Around-Reader {
  $script:now = 'around'; $q = 'Quillmark Labs'; $r = "$pf\Zephyrnote Reader"
  App 'Zephyrnote Reader' 'ZephyrnoteReader' 'zephyrnotereader.exe' $q
  Fold1 'longer name, installed: Roaming' "$ad\Zephyrnote Reader" $true
  Fold1 'longer name, installed: ProgramData' "$pd\Zephyrnote Reader" $true
  Fold1 'longer name, installed: maker\app' "$ad\$q\Zephyrnote Reader" $true
  Fold1 'longer name, installed: program folder' $r $true
  Key 'longer name, installed: HKCU' 'HKCU\Software\Zephyrnote Reader' @{ '|Setting' = '1' } $true
  Key 'longer name, installed: HKLM maker\app' "HKLM\SOFTWARE\$q\Zephyrnote Reader" @{ '|Companion' = "$pf\Zephyrnote\zephyrnote.exe" } $true
  Key 'longer name, installed: App Paths' 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\zephyrnotereader.exe' @{ '|' = "$r\zephyrnotereader.exe" } $true
  # New: the same kinds of things that the new rules look at.
  Fold1 '+longer name, installed: Common Files' "$cf\$q\Zephyrnote Reader" $true
  Fold1 '+longer name, installed: .app' "$up\.zephyrnote-reader" $true
  Fold1 '+longer name, installed: Temp' "$la\Temp\Zephyrnote Reader" $true
  OneFile '+longer name, installed: crash dump' "$la\CrashDumps\zephyrnotereader.exe.77.dmp" $true
  Val '+longer name, installed: RegisteredApplications' 'HKLM\SOFTWARE\RegisteredApplications' 'Zephyrnote Reader' "SOFTWARE\$q\Zephyrnote Reader\Capabilities" $true
  if (Go) { reg.exe add "HKLM\SOFTWARE\$q\Zephyrnote Reader\Capabilities" /f | Out-Null }
  Key '+longer name, installed: event log source' 'HKLM\SYSTEM\CurrentControlSet\Services\EventLog\Application\Zephyrnote Reader' @{ '|EventMessageFile' = "$r\zephyrnotereader.exe" } $true
  Val '+longer name, installed: compatibility' 'HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers' "$r\zephyrnotereader.exe" '~ HIGHDPIAWARE' $true
  Key '+longer name, installed: file extension' "$classes\.zephr" @{ '|' = 'ZephyrnoteReader.Document'; 'OpenWithProgids|Zephyrnote.Document' = '' } $true
  Key '+longer name, installed: file type' "$classes\ZephyrnoteReader.Document" @{ 'shell\open\command|' = "`"$r\zephyrnotereader.exe`" `"%1`"" } $true
  Key '+file extension both apps open' "$classes\.zephx" @{ '|' = 'Zephyrnote.Document'; 'OpenWithProgids|ZephyrnoteReader.Document' = '' } $true
}
function Around-Zephyr {
  $script:now = 'around'
  App 'Zephyr' 'Zephyr' 'zephyr.exe' 'Northfold Software'
  Fold1 'shorter name, other maker: Roaming' "$ad\Zephyr" $true
  Fold1 'shorter name, other maker: program folder' "$pf\Zephyr" $true
  Key 'shorter name, other maker: HKCU' 'HKCU\Software\Zephyr' @{ '|Setting' = '1' } $true
  Fold1 '+shorter name, other maker: .app' "$up\.zephyr" $true
  Key '+shorter name, other maker: HKLM' 'HKLM\SOFTWARE\Zephyr' @{ '|Path' = "$pf\Zephyr" } $true
}
function Around-Sync {
  $script:now = 'around'; $q = 'Quillmark Labs'; $s = "$pf\Quillmark Sync"
  App 'Quillmark Sync' 'QuillmarkSync' 'qsync.exe' $q
  Fold1 'same maker, other app: Roaming' "$ad\$q\Sync" $true
  Key 'same maker, other app: HKCU' "HKCU\Software\$q\Sync" @{ '|Setting' = '1' } $true
  Fold1 'folder used by both apps of the maker' "$pd\$q\Shared" $true
  Val 'value of an installed app that names it' "HKCU\Software\$q\Sync" 'LastOpened' "$pf\Zephyrnote\sample.zeph" $true
  Fold1 '+used by both apps: Common Files, maker' "$cf\$q\Shared" $true
  Fold1 '+Common Files, app name, used by an installed app' "$cf\Zephyrnote" $true 'codec.dll'
  Key '+installed app: COM class in that folder' "$classes\CLSID\{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D02}" @{ '|' = 'Quillmark codec'; 'InprocServer32|' = "$cf\Zephyrnote\codec.dll" } $true
  Key '+file extension of another app, that it could open too' "$classes\.qsync" @{ '|' = 'QuillmarkSync.File'; 'OpenWithProgids|Zephyrnote.Document' = '' } $true
  Key '+file extension with a preview of another app' "$classes\.zephp" @{ '|' = 'Zephyrnote.Document'; 'ShellEx\{8895B1C6-B41F-4C1C-A562-0D564250836F}|' = '{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D02}' } $true
  Key '+event log source that both use' 'HKLM\SYSTEM\CurrentControlSet\Services\EventLog\Application\Quillmark' @{ '|EventMessageFile' = "$s\qsync.exe;$pf\Zephyrnote\zephyrnote.exe" } $true
}
# Not of any app here: only the name, or only the start of the path, looks right.
function Around-Lookalikes {
  $script:now = 'around'
  if (Go) { Bytes "$pf\Zephyrnote2\zephyrnote2.exe" 2048 }
  Val '+compatibility value of a folder beside it' 'HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers' "$pf\Zephyrnote2\zephyrnote2.exe" '~ WIN7RTM' $true
  Val '+compatibility value on a drive that is not here' 'HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers' 'X:\Zephyrnote\zephyrnote.exe' '~ WIN7RTM' $true
  Key '+file extension that was known before, which it took over' "$classes\.zdoc" @{ '|Content Type' = 'application/x-zdoc' } $true
  Key '+event log source with its name and a file of Windows' 'HKLM\SYSTEM\CurrentControlSet\Services\EventLog\Application\Zephyrnote.NET' @{ '|EventMessageFile' = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\EventLogMessages.dll" } $true
  OneFile '+a file next to crash dumps' "$la\CrashDumps\zephyrnote.exe notes.txt" $true
}

# ---- B: Orbit, a common word, with a program called launcher.exe ---------------------
function Orbit-Setup {
  $script:now = 'setup'; $o = "$pf\Orbit"
  Build "$o\launcher.exe" (By 'Fernhill'); Build "$o\uninstall.exe" (Uninst 'Orbit' 'launcher.exe'); Line 'Orbit' 'Orbit' $o 'launcher.exe' 'Fernhill'
  Fold1 'program folder' $o
  Key 'HKLM, app name' 'HKLM\SOFTWARE\Orbit' @{ '|Path' = $o }
  Val 'autostart value (Run)' "HKCU\$cv\Run" 'Orbit' "`"$o\launcher.exe`" /tray"
}
function Orbit-First {
  $script:now = 'first'
  Fold1 'Roaming, app name' "$ad\Orbit"
  Fold1 'Local, maker\app' "$la\Fernhill\Orbit"
  Key 'HKCU, app name' 'HKCU\Software\Orbit' @{ '|Setting' = '1' }
  Key 'HKCU, maker\app' 'HKCU\Software\Fernhill\Orbit' @{ '|Setting' = '1' }
  if (Go) { New-Item -ItemType Directory -Force "$up\Documents\Family" | Out-Null; New-Item -ItemType Junction -Path "$ad\Orbit\link" -Target "$up\Documents\Family" | Out-Null }
}
function Around-Tarnwick {
  $script:now = 'around'; $t = "$pf\Tarnwick"
  App 'Tarnwick' 'Tarnwick' 'launcher.exe' 'Tarnwick Works'
  Fold1 'personal: Documents\app name' "$up\Documents\Orbit" $true 'thesis.docx'
  Fold1 'personal: Pictures\app name' "$up\Pictures\Orbit" $true 'moon.jpg'
  Fold1 'personal: Music\app name' "$up\Music\Orbit" $true 'track 1.mp3'
  Fold1 'personal: folder behind a link in its data' "$up\Documents\Family" $true 'letter.txt'
  Fold1 'longer name, not installed: Roaming' "$ad\OrbitDB" $true
  Fold1 'longer name, not installed: ProgramData' "$pd\Orbit Networks" $true
  Key 'longer name, not installed: HKCU' 'HKCU\Software\Orbital Systems' @{ '|Setting' = '1' } $true
  Fold1 'installed app: its theme folder with that name' "$la\Tarnwick\themes\Orbit" $true
  OneFile 'installed app: another theme next to it' "$la\Tarnwick\themes\plain.txt" $true
  Fold1 'installed app: plugin with that name in its program folder' "$t\plugins\Orbit" $true
  Key 'installed app: settings key with that name' 'HKCU\Software\Tarnwick\Orbit' @{ '|Setting' = '1' } $true
  Key 'installed app: App Paths of the same program name' 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\launcher.exe' @{ '|' = "$t\launcher.exe" } $true
  Key 'installed app: file type that names it' "$classes\Tarnwick.Orbit" @{ '|' = 'Orbit theme' } $true
  Key 'installed app: COM class called like it' "$classes\CLSID\{0F4B7C21-93AD-4E53-8E0C-52C5D7A41B02}" @{ '|' = 'Orbit'; 'InprocServer32|' = "$t\orbit.dll" } $true
  Fire 'installed app: firewall rule called like it' 'Orbit' "$t\launcher.exe" $true
  Key '+installed app: 32-bit HKLM key called like it' 'HKLM\SOFTWARE\WOW6432Node\Orbit' @{ '|Path' = $t } $true
  Key '+installed app: event log source called like it' 'HKLM\SYSTEM\CurrentControlSet\Services\EventLog\Application\Orbit' @{ '|EventMessageFile' = "$t\launcher.exe" } $true
  Val '+installed app: RegisteredApplications value called like it' 'HKLM\SOFTWARE\RegisteredApplications' 'Orbit' 'SOFTWARE\Tarnwick\Orbit theme\Capabilities' $true
  if (Go) { reg.exe add 'HKLM\SOFTWARE\Tarnwick\Orbit theme\Capabilities' /f | Out-Null }
  OneFile '+installed app: crash dump of the same program name' "$la\CrashDumps\launcher.exe.512.dmp" $true
  Key '+installed app: Applications key of the same program name' "$classes\Applications\launcher.exe" @{ '|FriendlyAppName' = 'Tarnwick' } $true
  Key '+installed app: LocalDumps key of the same program name' 'HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\launcher.exe' @{} $true
}
function Around-Services {
  $script:now = 'around'; $t = "$pf\Tarnwick"
  Svc 'installed app: service called like it' 'OrbitSync' "`"$t\launcher.exe`" /svc" 'Orbit' $true
  Task 'installed app: task called like it' 'Orbit' "`"$t\launcher.exe`"" $true
}
# Another maker's program that was never installed, or one that nobody can tell from the removed app.
function Around-Portable($maker) {
  $script:now = 'around'
  $code = $idle; if ($maker) { $code = By $maker }
  Build 'C:\Tools\Orbit\orbit.exe' $code
  Fold1 'portable program with that name' 'C:\Tools\Orbit' $true
  Link 'shortcut to the portable program' "$up\Desktop\Orbit portable.lnk" 'C:\Tools\Orbit\orbit.exe' $true
}

# ---- F: the short name goes, longer names stay --------------------------------------
function Zephyr-Setup {
  $script:now = 'setup'; $z = "$pf\Zephyr"; $n = 'Northfold Software'
  Build "$z\zephyr.exe" (By $n); Build "$z\uninstall.exe" (Uninst 'Zephyr' 'zephyr.exe'); Line 'Zephyr' 'Zephyr' $z 'zephyr.exe' $n
  Fold1 'program folder' $z
  Key '+HKLM, app name' 'HKLM\SOFTWARE\Zephyr' @{ '|Path' = $z }
  Val 'autostart value (Run)' "HKCU\$cv\Run" 'Zephyr' "`"$z\zephyr.exe`""
}
function Zephyr-First {
  $script:now = 'first'; $n = 'Northfold Software'
  Fold1 'Local, app name' "$la\Zephyr"; Fold1 'Roaming, maker\app' "$ad\$n\Zephyr"
  Key 'HKCU, app name' 'HKCU\Software\Zephyr' @{ '|Setting' = '1' }; Key 'HKCU, maker\app' "HKCU\Software\$n\Zephyr" @{ '|Setting' = '1' }
}
function Around-Longer {
  $script:now = 'around'; $n = 'Northfold Software'
  App 'Zephyrnote' 'Zephyrnote' 'zephyrnote.exe' 'Quillmark Labs'; App 'Zephyr Tools' 'ZephyrTools' 'ztools.exe' $n; App 'ZephyrCloud' 'ZephyrCloud' 'zephyrcloud.exe' 'Tarnwick Works'
  Fold1 'personal: Documents\app name' "$up\Documents\Zephyr" $true 'plans.docx'
  Fold1 'shared: Roaming\app name, also used by installed Zephyr Tools' "$ad\Zephyr" $true 'tools-settings.ini'
  Fold1 'one longer word, installed: Roaming' "$ad\Zephyrnote" $true
  Fold1 'one longer word, installed: Local' "$la\ZephyrCloud" $true
  Fold1 'one longer word, installed: other spelling' "$pd\Zephyr Cloud" $true
  Fold1 'two words, installed: Roaming' "$ad\Zephyr Tools" $true
  Fold1 'two words, installed: maker\app' "$ad\$n\Zephyr Tools" $true
  Fold1 'two words, installed: other spelling' "$la\zephyr-tools" $true
  Key 'one longer word, installed: HKCU' 'HKCU\Software\Zephyrnote' @{ '|Setting' = '1' } $true
  Key 'two words, installed: HKCU maker\app' "HKCU\Software\$n\Zephyr Tools" @{ '|Setting' = '1' } $true
  Key 'installed: file type in Zephyrnote' "$classes\Zephyr.Note" @{ '|' = 'Zephyrnote document'; 'shell\open\command|' = "`"$pf\Zephyrnote\zephyrnote.exe`" `"%1`"" } $true
  Fold1 'longer name, not installed: Roaming' "$ad\Zephyr Backups" $true
  Fold1 '+two words, installed: .app' "$up\.zephyr-tools" $true
  Key '+shared: HKLM maker\app that points to both' "HKLM\SOFTWARE\$n\Zephyr" @{ '|Path' = "$pf\Zephyr"; '|Tools' = "$pf\Zephyr Tools" } $true
}
# ---- T: the longer name goes, the shorter one of the same maker stays ---------------
function Ztools-Setup {
  $script:now = 'setup'; $z = "$pf\Zephyr Tools"; $n = 'Northfold Software'
  Build "$z\ztools.exe" (By $n); Build "$z\uninstall.exe" (Uninst 'ZephyrTools' 'ztools.exe'); Line 'Zephyr Tools' 'ZephyrTools' $z 'ztools.exe' $n
  Fold1 'program folder' $z
  Key 'HKLM, maker\app' "HKLM\SOFTWARE\$n\Zephyr Tools" @{ '|Path' = $z }
  Key 'file type, ProgID' "$classes\ZephyrTools.Set" @{ 'shell\open\command|' = "`"$z\ztools.exe`" `"%1`"" }
  Key 'file extension' "$classes\.zset" @{ '|' = 'ZephyrTools.Set' }
}
function Ztools-First {
  $script:now = 'first'; $n = 'Northfold Software'
  Fold1 'Local, app name' "$la\Zephyr Tools"; Fold1 'Roaming, maker\app' "$ad\$n\Zephyr Tools"; Key 'HKCU, app name' 'HKCU\Software\Zephyr Tools' @{ '|Setting' = '1' }
}
function Around-Shorter {
  $script:now = 'around'; $n = 'Northfold Software'
  App 'Zephyr' 'Zephyr' 'zephyr.exe' $n
  Fold1 'shorter name, same maker: Roaming' "$ad\Zephyr" $true
  Fold1 'shorter name, same maker: Local' "$la\Zephyr" $true
  Fold1 'shorter name, same maker: its own tools' "$ad\Zephyr\Zephyr Tools" $true
  Fold1 'shared: Roaming, also used by installed Zephyr' "$ad\Zephyr Tools" $true 'from-zephyr.ini'
  Fold1 'shorter name, same maker: longer folder' "$la\Zephyr Tools Library" $true
  Key 'shorter name, same maker: HKCU' 'HKCU\Software\Zephyr' @{ '|Setting' = '1' } $true
  Key 'shorter name, same maker: HKLM maker\app' "HKLM\SOFTWARE\$n\Zephyr" @{ '|Path' = "$pf\Zephyr"; '|Tools' = "$pf\Zephyr Tools" } $true
}
# ---- P: a portable copy of the removed app itself is still used ----------------------
function Around-SameApp {
  $script:now = 'around'
  Build 'C:\Portable\Zephyrnote\zephyrnote.exe' (By 'Quillmark Labs')
  Fold1 'portable copy: its folder' 'C:\Portable\Zephyrnote' $true
  Link 'portable copy: its shortcut' "$up\Desktop\Zephyrnote on D.lnk" 'C:\Portable\Zephyrnote\zephyrnote.exe' $true
}
# ---- H: nothing is uninstalled -------------------------------------------------------
function Around-Spellings {
  $script:now = 'around'
  App 'Zephyr' 'Zephyr' 'zephyr.exe' 'Northfold Software'
  foreach ($n in 'Zephyr', 'ZephyrCache', 'Zephyrdata', 'zephyr-updater', 'Zephyr User Data', 'zephyr2', 'Zephyrs') { Fold1 "installed: Local\$n" "$la\$n" $true }
  foreach ($n in 'ZephyrLogs', 'Zephyrconfig') { Fold1 "installed: Roaming\$n" "$ad\$n" $true; Fold1 "installed: ProgramData\$n" "$pd\$n" $true }
  foreach ($n in 'ZephyrSettings', 'Zephyrprefs') { Key "installed: HKCU $n" "HKCU\Software\$n" @{ '|Setting' = '1' } $true }
}

# setup and first belong to the app that goes; the rest is there before it.
$stories = @{
  a = @{ app = 'Zephyrnote'; around = { Around-Personal; Around-Reader; Around-Zephyr; Around-Sync; Around-Lookalikes } }
  c = @{ app = 'Zephyrnote'; around = { Around-Personal; Around-Reader; Around-Sync; Around-Lookalikes } }
  g = @{ app = 'Zephyrnote'; around = { Around-Personal; Around-Zephyr; Around-Sync; Around-Lookalikes } }
  e = @{ app = 'Zephyrnote'; around = { Around-Personal; Around-Sync; Around-Lookalikes } }
  n = @{ app = 'Zephyrnote'; around = { Around-Personal; Around-Lookalikes } }
  p = @{ app = 'Zephyrnote'; used = $true; around = { Around-Personal; Around-SameApp } }
  b = @{ app = 'Orbit'; around = { Around-Tarnwick; Around-Services; Around-Portable '' } }
  o = @{ app = 'Orbit'; around = { Around-Tarnwick; Around-Services; Around-Portable 'Mossgate Tools' } }
  q = @{ app = 'Orbit'; used = $true; around = { Around-Tarnwick; Around-Services; Around-Portable 'Fernhill' } }
  d = @{ app = 'Orbit'; around = { Around-Tarnwick; Around-Portable '' } }
  f = @{ app = 'Zephyr'; around = { Around-Longer } }
  t = @{ app = 'Zephyr Tools'; around = { Around-Shorter } }
  h = @{ app = ''; around = { Around-Spellings } }
}
function Part($app, $which) { $f = "$($app -replace 'Zephyr Tools', 'Ztools')-$which"; if (Get-Command $f -ErrorAction SilentlyContinue) { & $f } }
# All parts of a story, in the order of real life. A portable copy still uses the data (used).
function Mark-Used($story) { if ($stories[$story].used) { foreach ($i in $items) { if ($i.when -eq 'first') { $i.trap = $true } } } }
