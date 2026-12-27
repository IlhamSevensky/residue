# The service that records apps, over updates and at the end: switched on while an older
# Residue without one was updated, kept when a build that has it is updated, also in the middle
# of an installation, and gone with everything it was given when Residue is removed.
$oldSetup = (Resolve-Path "$OldDist\Residue-Staging-Setup.exe").Path          # a build without the service
$withSetup = (Resolve-Path 'dist-older\Residue-Staging-Setup.exe').Path       # the first build with it
$service = 'ResidueStagingRecorder'
$installed = "$home1\residue-staging.exe"; $listener = "$home1\residue-recorder-staging.exe"
$notes = "$env:ProgramData\Residue Staging\recorder"
function Recorder { "$((Get-Service $service -ErrorAction SilentlyContinue).Status)" }
function Quietly($exe, $line) {
  Remove-Item "$tmp\said.txt" -ErrorAction SilentlyContinue
  $q = Start-Process $exe "$line --result `"$tmp\said.txt`"" -PassThru; $null = $q.Handle; $null = $q.WaitForExit(120000)
  "exit code $($q.ExitCode) $(Get-Content "$tmp\said.txt" -ErrorAction SilentlyContinue)"
}
function Read-Notes { @(Get-ChildItem $notes -ErrorAction SilentlyContinue | Where-Object Name -match '^[0-9a-f]{16}\.json$' | ForEach-Object { Get-Content $_.FullName -Raw | ConvertFrom-Json -Depth 30 }) }
function Wait-Notes($seconds = 300) { Start-Sleep 5; for ($i = 0; $i -lt $seconds / 3 -and @(Read-Notes | Where-Object stage -ne 'done').Count; $i++) { Start-Sleep 3 } }
function Records { & $cli recordings *> "$Out\recordings.txt"; @(Get-ChildItem "$data\apps\*.json" -ErrorAction SilentlyContinue | ForEach-Object { Read-Report $_.FullName }) }

# Everything the service is given: Windows' lists of who may listen, rights of accounts,
# firewall rules, its account's folder, the service and Residue's own folders and keys.
function Given {
  $g = @{}
  $k = Get-Item 'HKLM:\SYSTEM\CurrentControlSet\Control\WMI\Security'
  foreach ($n in $k.GetValueNames()) {
    $v = $k.GetValue($n)
    $g["who may listen: $n"] = $v -is [byte[]] ? ([Security.AccessControl.RawSecurityDescriptor]::new($v, 0)).GetSddlForm('All') : "$v"
    # Windows itself adds a second line like the first for its Store apps.
    $g["who may listen: $n"] = (($g["who may listen: $n"] -split '(?=\()' | Select-Object -Unique) -join '')
  }
  secedit.exe /export /areas USER_RIGHTS /cfg "$tmp\rights.inf" | Out-Null
  Get-Content "$tmp\rights.inf" | Where-Object { $_ -match '^Se\w+ = ' } | ForEach-Object { $n, $v = $_ -split ' = ', 2; $g["account right: $n"] = $v }
  foreach ($at in 'FirewallRules', 'RestrictedServices\Static\System', 'RestrictedServices\Configurable\System', 'RestrictedServices\AppIso\FirewallRules') {
    $f = Get-Item "HKLM:\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\$at" -ErrorAction SilentlyContinue
    if ($f) { foreach ($n in $f.GetValueNames()) { $g["firewall: $at > $n"] = "$($f.GetValue($n))" } }
  }
  Get-CimInstance Win32_Service | ForEach-Object { $g["service: $($_.Name)"] = "$($_.PathName) $($_.StartName) $($_.StartMode)" }
  Get-ChildItem C:\Users -Directory -Force | ForEach-Object { $g["profile: $($_.FullName)"] = '' }
  Get-ChildItem 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList' | ForEach-Object { $g["profile list: $($_.PSChildName)"] = "$($_.GetValue('ProfileImagePath'))" }
  Get-ChildItem 'HKLM:\SYSTEM\CurrentControlSet\Control\WMI\Autologger' | ForEach-Object { $g["logger: $($_.PSChildName)"] = '' }
  Get-EventLog -List | ForEach-Object { $g["log: $($_.Log)"] = '' }
  # What Windows holds open until it restarts is on its list of what to delete then.
  $gone = @((Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager').PendingFileRenameOperations -replace '^\*\d+')
  $f = "$env:WINDIR\ServiceProfiles\$service"
  $stays = @(@($f) + @(Get-ChildItem $f -Recurse -Force -ErrorAction SilentlyContinue | ForEach-Object FullName) | Where-Object { (Test-Path -LiteralPath $_) -and "\??\$_" -notin $gone })
  if ($stays.Count) { $g["profile folder: $service"] = "$($stays | Select-Object -First 5)" }
  foreach ($p in $home1, "$env:ProgramData\Residue Staging", $data, 'HKLM:\SOFTWARE\Residue Staging', 'HKCU:\Software\Residue Staging', $homeKey) { if (Test-Path $p) { $g["Residue: $p"] = (Get-ChildItem $p -Recurse -Force -ErrorAction SilentlyContinue | Select-Object -First 6 | ForEach-Object Name) -join ', ' } }
  (logman.exe query -ets) | Where-Object { $_ -match 'Residue' } | ForEach-Object { $g["listening: $_"] = '' }
  $g
}
function Differences($now, $was) {
  @($now.Keys | Where-Object { !$was.ContainsKey($_) } | ForEach-Object { "new: $_ = $($now[$_])" }) +
  @($was.Keys | Where-Object { !$now.ContainsKey($_) } | ForEach-Object { "gone: $_ = $($was[$_])" }) +
  @($now.Keys | Where-Object { $was.ContainsKey($_) -and $now[$_] -cne $was[$_] } | ForEach-Object { "changed: $_ from $($was[$_]) to $($now[$_])" }) | Sort-Object
}
# Windows starts and makes services and rules of its own meanwhile. Only what has to do with
# Residue, its account or the lists counts; the rest is noted.
$sid = (sc.exe showsid $service | Where-Object { $_ -match 'S-1-5-80-[\d-]+' } | ForEach-Object { $Matches[0] })
function Ours($list) { @($list | Where-Object { $_ -match "Residue|$sid|who may listen|account right" }) }
$was = Given
Note "Its account: $sid"

# ---- An older Residue without the service is updated, and it is switched on -------------------
Note "The build before, installed: $(Quietly $oldSetup '--quiet')"
Check 'The build before has no such service' (!(Recorder) -and (Test-Path $installed))
Open-Video 'residue-automatic-recording'
Say 'Update' 'An older Residue is installed. The new one can record apps on its own.' 500
Start-Process $setupExe; Find-Window 'Residue Staging Setup'; Wait 1000; Shot '1-update'
# An update keeps the choice, and the build before had none to keep.
Note "The update asks about recording apps: $(Has 'Record new apps')"
Press-Fixed (@('Install again', 'Update') | Where-Object { (All $_).Count } | Select-Object -First 1)
Await 'Open Residue Staging' 90 | Out-Null; Wait 800; Shot '3-updated'
Check 'After the update there is no service that nobody asked for' (!(Recorder) -and (Get-FileHash $installed).Hash -eq (Get-FileHash $gui).Hash) (Recorder)
Say 'Switch it on' 'After an update the choice is in Settings.' 300
Press-Fixed 'Open Residue Staging'; Start-Sleep 4; Find-Window 'Residue Staging' 40
[W]::SetWindowPos($hwnd, [IntPtr]::Zero, -7, $CAP, $W0 + 14, $H0 - $CAP + 7, 0x0040) | Out-Null; Wait 1200
Press-Fixed 'Settings'; Wait 1000; Switch-It 'Record new apps automatically' | Out-Null
for ($i = 0; $i -lt 60 -and (Recorder) -ne 'Running'; $i++) { Wait 500 }
Wait 1500; Shot '2-switched-on'
Check 'Switched on in Settings, the service runs' ((Recorder) -eq 'Running') (Recorder)
$s = Get-CimInstance Win32_Service -Filter "Name='$service'"
Note "The service: $($s.PathName), as $($s.StartName), $($s.StartMode), $(sc.exe qprivs $service | Out-String | ForEach-Object { $_ -replace '\s+', ' ' }), $(sc.exe qsidtype $service | Out-String | ForEach-Object { $_ -replace '\s+', ' ' })"
$on = Given
Note "What it was given: $((Ours (Differences $on $was)) -join ' || ')"
Get-Process | Where-Object Path -eq $installed | Stop-Process -Force; Wait 500

# ---- An app installed like a person does, and the record in the window -------------------------
Say 'Install an app' 'Nothing is pressed in Residue. The service notices the setup by itself.' 500
$ok = Installs 'WinMerge.WinMerge' @('--scope', 'machine'); if (!$ok) { $ok = Installs 'WinMerge.WinMerge' }
$a7 = @{ id = 'WinMerge.WinMerge'; at = 'WinMerge'; exe = 'WinMergeU.exe' }
if (Find-App $a7) { Use "$($a7.dir)\WinMergeU.exe" 8 | Out-Null }
Say 'Wait' 'A recording ends when the setup has been quiet for a while.' 300
Wait-Notes
$n = Read-Notes
Note "Notes of the service: $(($n | ForEach-Object { "$($_.kind) by $(Split-Path $_.setup -Leaf), $($_.stage)" }) -join '; ')"
Start-Process $installed; Start-Sleep 4; Find-Window 'Residue Staging' 40
[W]::SetWindowPos($hwnd, [IntPtr]::Zero, -7, $CAP, $W0 + 14, $H0 - $CAP + 7, 0x0040) | Out-Null; Wait 1200
Press-Fixed 'Record'; Wait 2500; Shot '4-record'
$seen = [bool](Names | Where-Object { $_ -match 'WinMerge' })
Check 'The Record screen shows the app that nobody recorded by hand' $seen ((Names | Select-Object -First 40) -join ' | ')
Press-Fixed 'Settings'; Wait 1500; Shot '5-settings'
Note "Settings says: $((Names | Where-Object { $_ -match 'record|service|setup' }) -join ' | ')"
Get-Process | Where-Object Path -eq $installed | Stop-Process -Force; Wait 800
$rec = @(Records | Where-Object { $_.app.name -match 'WinMerge' })[0]
Check 'There is a record of it, made automatically' ($rec -and @($rec.installs).automatic -contains $true) "$(@($rec.items).Count) items"

# ---- Updated again while the service runs, and in the middle of an installation -------------------
$pid0 = (Get-CimInstance Win32_Service -Filter "Name='$service'").ProcessId
$said = Quietly $setupExe '--quiet'
$pid1 = (Get-CimInstance Win32_Service -Filter "Name='$service'").ProcessId
Check 'A quiet installation over it keeps the service on' ($said -match 'code 0' -and (Recorder) -eq 'Running' -and $pid1 -ne $pid0) "$said; $(Recorder)"
$rec = @(Records | Where-Object { $_.app.name -match 'WinMerge' })[0]
Check 'The record is still there' ([bool]$rec)
$job = Start-Job { winget install --id 'TheDocumentFoundation.LibreOffice' -e --source winget --silent --accept-package-agreements --accept-source-agreements --disable-interactivity }
for ($i = 0; $i -lt 400 -and !@(Read-Notes).Count; $i++) { Start-Sleep -Milliseconds 500 }
Start-Sleep 8
$busy = @(Read-Notes).Count
$said = Quietly $setupExe '--quiet'
Note "Residue installed again in the middle of LibreOffice's setup: $said; notes then: $busy"
Wait-Job $job -Timeout 400 | Out-Null; Receive-Job $job | Select-Object -Last 2 | Write-Host
# A recording waits for the first opening for ten minutes.
$so = "$env:ProgramFiles\LibreOffice\program\soffice.exe"; if (Test-Path $so) { Use $so 20 | Out-Null }
Wait-Notes 800
$n = Read-Notes
$lo = @(Records | Where-Object { $_.app.name -match 'LibreOffice' })[0]
Check 'An app whose setup ran during that is recorded, and the record says that something is missing' ($lo -and @($lo.items).Count -gt 3 -and @($lo.not_read | Where-Object { $_ }).Count) "$(@($lo.items).Count) items; $(@($lo.not_read) -join '; '); notes: $(($n | ForEach-Object { "$($_.kind) $($_.stage) $($_.gaps)" }) -join '; ')"
$wrong = @($lo.items | Where-Object { (Show-Target $_.target) -match 'Residue|WinMerge' })
Check "Nothing of Residue or another app is on LibreOffice's record" (!$wrong.Count) (($wrong | ForEach-Object { Show-Target $_.target }) -join '; ')

# ---- Residue is removed: nothing of the service may stay -------------------------------------------
Say 'Remove Residue' 'The service, its rights and its rules have to go too.' 500
$null = (Get-ItemProperty $homeKey).UninstallString -match '^"([^"]+)"\s*(.*)$'; Start-Process $Matches[1] $Matches[2]
Find-Window 'Uninstall Residue Staging' 40; Wait 1000; Shot '6-remove'
Note "It says: $((Names) -join ' | ')"
Press-Fixed 'Uninstall'
Await 'Residue Staging is uninstalled' 90 | Out-Null; Wait 500; Shot '7-removed'
Press-Fixed 'Close'; Start-Sleep 10
Stop-Recording
$left = Differences (Given) $was
if ((Ours $left).Count) { Start-Sleep 90; $left = Differences (Given) $was }
Check 'Removing Residue takes the service, its account, its rights and its firewall rules along' (!(Ours $left).Count) ((Ours $left) -join ' || ')
Note "Other changes on the machine meanwhile, by Windows and the two apps: $(($left | Where-Object { $_ -notin (Ours $left) } | Select-Object -First 25 | ForEach-Object { $_ -replace '(?<=.{160}).+' }) -join ' || ')"

# ---- The first build that had the service, updated, then switched off -------------------------------
Note "The first build with the service, installed: $(Quietly $withSetup '--quiet --record-apps')"
$h = (Get-FileHash $listener).Hash
Check 'It runs there' ((Recorder) -eq 'Running') (Recorder)
$said = Quietly $setupExe '--quiet'
Check 'Updated, the service still runs, with the new program' ($said -match 'code 0' -and (Recorder) -eq 'Running' -and (Get-FileHash $installed).Hash -eq (Get-FileHash $gui).Hash) "$said; $(Recorder); its program $((Get-FileHash $listener).Hash -eq $h ? 'did not change between the builds' : 'is a new one')"
$said = Quietly $setupExe '--quiet --no-record-apps'
$left = @(Ours (Differences (Given) $was) | Where-Object { $_ -notmatch '^new: Residue:|^new: profile|Uninstall' })
Check 'Switched off by a quiet installation, nothing of it is left' (!(Recorder) -and !$left.Count) "$said; $($left -join ' || ')"
Note "Removed again: $(Quietly $installed '--uninstall --quiet --remove-data --delete-quarantine')"; Start-Sleep 6
$left = Ours (Differences (Given) $was)
Check 'A quiet removal leaves nothing either' (!$left.Count) ($left -join ' || ')
