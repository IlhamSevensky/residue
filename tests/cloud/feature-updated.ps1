# An update over an older Residue: what two older builds moved to Quarantine, also when
# one of them was ended by force in the middle, has to come back the same with this one.
$old = (Resolve-Path "$OldDist\residue-cli-staging.exe").Path
$oldSetup = (Resolve-Path "$OldDist\Residue-Staging-Setup.exe").Path
$older = (Resolve-Path 'dist-older\residue-cli-staging.exe').Path
Note "Older builds: $(& $older --version) and $(& $old --version)"
$apps = @(
  @{ id = '7zip.7zip'; at = '7-Zip'; exe = '7zFM.exe' }
  @{ id = 'WinMerge.WinMerge'; at = 'WinMerge'; exe = 'WinMergeU.exe' }
  @{ id = 'VideoLAN.VLC'; at = 'VideoLAN\VLC'; exe = 'vlc.exe' }
  @{ id = 'qBittorrent.qBittorrent'; at = 'qBittorrent'; exe = 'qbittorrent.exe' }
  @{ id = 'Pidgin.Pidgin'; at = 'Pidgin'; exe = 'pidgin.exe' }
)
# The older Residue is installed first, with its own setup.
Start-Process $oldSetup; Find-Window 'Residue Staging Setup'; Press-Fixed 'Install'
Await 'Open Residue Staging' 60 | Out-Null; Press-Fixed 'Close'
$exe = @(Get-ChildItem $home1 -Filter residue-staging.exe)[0].FullName
$hashOld = (Get-FileHash $exe).Hash
$base = @(Shown (Scan 'scan-0-before' $old) | ForEach-Object { Show-Target $_.target })
$apps = @($apps | Where-Object { (Installs $_.id @('--scope', 'machine')) -or (Installs $_.id) } | Where-Object { Find-App $_ })
foreach ($a in $apps) { Use "$($a.dir)\$($a.exe)" 8 | Out-Null }
$code = "$env:LOCALAPPDATA\Programs\VSCodium\VSCodium.exe"
if (Installs 'VSCodium.VSCodium') { if (Test-Path $code) { Use $code 15 | Out-Null } }
Scan 'scan-1-installed' $old | Out-Null
Uninstalls '^VSCodium' | Out-Null
foreach ($a in $apps) { Delete-By-Hand $a.dir | Out-Null }
# Two kinds that these apps don't leave, made up: a service and a scheduled task.
# With a name to show, as real services have: Windows adds one when a service is made again.
sc.exe create ResidueTestService binPath= 'C:\Program Files\Made up\service.exe' DisplayName= 'Residue test service' | Out-Null
schtasks.exe /create /tn 'Residue test task' /tr '"C:\Program Files\Made up\task.exe"' /sc monthly /f | Out-Null

$prints = @{}; $target = @{}
$mine = { param($r) @(Offered $r | Where-Object { (Show-Target $_.target) -notin $base }) }
function Remember($items) { foreach ($f in $items) { $k = Show-Target $f.target; $target[$k] = $f.target; $prints[$k] = Get-Print $f.target } }
$kinds = { param($i) ($i | Group-Object { $_.target.kind } | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ' }
$groups = { @(& $cli quarantine | Where-Object { $_ -match '^(\S+)  \d{4}-' } | ForEach-Object { ($_ -split ' ')[0] }) }
$states = { (Quarantined | Group-Object state | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ' }
# A third by the oldest one, from a report of its own.
$all = & $mine (Scan 'scan-2-older' $older)
$i = 0; $a1 = @($all | Group-Object { $_.target.kind } | ForEach-Object { $_.Group | Where-Object { $script:i++ % 3 -eq 0 } })
Remember $a1; $ids = @($a1.id); & $older remove "$Out\scan-2-older.json" @ids 2>&1 | Set-Content "$Out\older-remove.txt"
$gone = @($a1 | Where-Object { $null -eq (Get-Print $_.target) }).Count
Check "The build 6e36630 moved its items ($gone of $($a1.Count))" ($gone -ge $a1.Count - 2 -and $gone) (& $kinds $a1)
# Half of the rest by the installed one, the other half cut off in the middle.
$all = & $mine (Scan 'scan-3-old' $old)
$i = 0; $a2 = @($all | Group-Object { $_.target.kind } | ForEach-Object { $_.Group | Where-Object { $script:i++ % 2 -eq 0 } })
$a3 = @($all | Where-Object { $_.id -notin $a2.id })
Remember $a2; $ids = @($a2.id); & $old remove "$Out\scan-3-old.json" @ids 2>&1 | Set-Content "$Out\old-remove.txt"
$gone = @($a2 | Where-Object { $null -eq (Get-Print $_.target) }).Count
Check "The build before this one moved its items ($gone of $($a2.Count))" ($gone -ge $a2.Count - 2 -and $gone) (& $kinds $a2)
Remember $a3; $ids = @($a3.id)
$had = @(Get-ChildItem "$data\quarantine", "$env:ProgramData\Residue Staging\quarantine" -Filter manifest.json -Recurse -Depth 1 -ErrorAction SilentlyContinue).Count
$p = Start-Process $old "remove `"$Out\scan-3-old.json`" $($ids -join ' ')" -PassThru -NoNewWindow -RedirectStandardOutput "$tmp\cut.txt"; $null = $p.Handle
while (!$p.HasExited -and @(Get-ChildItem "$data\quarantine", "$env:ProgramData\Residue Staging\quarantine" -Filter manifest.json -Recurse -Depth 1 -ErrorAction SilentlyContinue).Count -le $had) { }
$some = @($a3 | Where-Object { $_.target.kind -eq 'reg_key' }); $some = $some[[int]($some.Count / 3)].target
while (!$p.HasExited) { try { if ($null -eq (Get-Print $some)) { break } } catch { break } }
$cut = !$p.HasExited; if ($cut) { $p.Kill() }; $p.WaitForExit()
Note "The same build, ended by force $($cut ? 'in the middle' : 'too late') of $($a3.Count) items. Quarantine: $(& $states)"
$away = @($target.Keys | Where-Object { $null -eq (Get-Print $target[$_]) })
$settings = "$data\settings.json"
if (!(Test-Path $settings)) { Set-Content $settings '{"check_for_updates": false, "start_as_admin": true}' }
$setBefore = Get-Content $settings -Raw | ConvertFrom-Json
$histBefore = (Get-Content "$data\history.json" -Raw | ConvertFrom-Json -Depth 10).owners.Count

# ---- The update, while the older one is open ------------------------------------------------
Open-Video 'residue-update'
Say 'Update' 'An older Residue is installed and open, with items in its Quarantine.' 500
Start-Process $exe; Start-Sleep 4; Find-Window 'Residue Staging' 40; Shot '1-older-open'
Start-Process $setupExe
Find-Window 'Residue Staging Setup'; Wait 800; Shot '2-update'
$n = Names
Check 'Setup says that Quarantine, recordings and settings stay, and that Residue is open' ([bool]($n -match 'stay as they are') -and [bool]($n -match 'is open')) ($n -join ' | ')
Press-Fixed (@('Install again', 'Update') | Where-Object { (All $_).Count } | Select-Object -First 1)
# Setup asks the open Residue to close. When that fails, find out what stays open.
function Await-Updated($what) {
  for ($i = 0; $i -lt 240 -and !(All 'Open Residue Staging').Count -and !(All 'Try again').Count; $i++) { Wait 250 }
  $fine = [bool](All 'Open Residue Staging').Count
  Check "$what`: setup closes the open Residue by itself" $fine ($fine ? '' : (Names) -join ' | ')
  if ($fine) { return }
  Shot 'update-stopped'
  $open = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -like "$home1\*" })
  foreach ($o in $open) {
    $q = Get-Process -Id $o.ProcessId
    Note "Still open: $($o.ExecutablePath) $($o.CommandLine), started $($q.StartTime.ToString('HH:mm:ss')), window '$($q.MainWindowTitle)' $($q.MainWindowHandle), answers: $($q.Responding)"
    $c = New-Object System.Windows.Automation.PropertyCondition $AE::ProcessIdProperty, ([int]$o.ProcessId)
    foreach ($w in $AE::RootElement.FindAll($TS::Children, $c)) { Note "It shows: $((@($w.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition)) | ForEach-Object { $_.Current.Name } | Where-Object { $_ } | Select-Object -Unique -First 30) -join ' | ')" }
    $sent = $q.CloseMainWindow(); $ended = $q.WaitForExit(8000)
    Note "Closed by this test instead: asked $sent, ended $ended"
    if (!$ended) { Stop-Process -Id $q.Id -Force }
  }
  Press-Fixed 'Try again'; Wait 1000
  $go = @('Install again', 'Update') | Where-Object { (All $_).Count } | Select-Object -First 1; if ($go) { Press-Fixed $go }
  Await 'Open Residue Staging' 60 | Out-Null
}
Await-Updated 'Over the older build'; Wait 600; Shot '3-updated'
Check 'The installed program is the new one' ((Get-FileHash $exe).Hash -eq (Get-FileHash $gui).Hash -and (Get-FileHash $exe).Hash -ne $hashOld)
Check 'Only one Residue is in Installed apps' (@(Get-Entries | Where-Object { $_.DisplayName -like 'Residue*' }).Count -eq 1)
Check 'What was away is still away, nothing came back or went by itself' (!@($target.Keys | Where-Object { ($null -eq (Get-Print $target[$_])) -ne ($_ -in $away) }).Count)
Press-Fixed 'Open Residue Staging'
Start-Sleep 4; Find-Window 'Residue Staging' 40
[W]::SetWindowPos($hwnd, [IntPtr]::Zero, -7, $CAP, $W0 + 14, $H0 - $CAP + 7, 0x0040) | Out-Null; Wait 1200; Shot '4-new-open'
Check 'The new one says what was interrupted' (!$cut -or [bool](Names | Where-Object { $_ -match 'was interrupted' })) ((Names | Where-Object { $_ -match 'interrupt|items are in' }) -join ' | ')
Press-Fixed 'Quarantine'; Wait 1500; Shot '5-quarantine'
Say 'Restore' 'The new Residue restores what the older ones moved.' 500
$g = & $groups
Check 'Quarantine lists the removals of both older builds' ($g.Count -eq 3) "$($g.Count): $(& $states)"
Press 'Restore all'
for ($i = 0; $i -lt 240 -and (& $groups).Count -ge $g.Count; $i++) { Wait 250 }
Wait 1500; Shot '6-one-restored'
$said = foreach ($x in & $groups) { & $cli restore $x 2>&1 }
$diff = @($target.Keys | Where-Object { (Get-Print $target[$_]) -cne $prints[$_] })
foreach ($d in $diff | Select-Object -First 4) { $f = $d -replace '\W+', '-'; $prints[$d] | Set-Content "$Out\diff-$f-before.txt"; Get-Print $target[$d] | Set-Content "$Out\diff-$f-after.txt" }
Check "All $($target.Count) items that the two older builds moved are back the same" ($target.Count -and !$diff.Count) "$($diff -join '; ') $($diff.Count ? $said : '')"
Check 'Quarantine holds nothing afterwards' (!@(Quarantined | Where-Object { $_.state -notin 'restored', 'skipped', 'pending', 'deleted' }).Count) (& $states)
Say 'Done' 'Everything is back the same.' 1500
# The same over itself, with the window open.
Start-Process $setupExe; Find-Window 'Residue Staging Setup'; Wait 600
Press-Fixed (@('Install again', 'Update') | Where-Object { (All $_).Count } | Select-Object -First 1)
Await-Updated 'Over the same build'
Stop-Recording; Get-Process | Where-Object Path -eq $exe | Stop-Process -Force
$set = Get-Content $settings -Raw | ConvertFrom-Json
Check 'The settings and remembered folders are kept' ($set.check_for_updates -eq $setBefore.check_for_updates -and $set.start_as_admin -eq $setBefore.start_as_admin -and (Get-Content "$data\history.json" -Raw | ConvertFrom-Json -Depth 10).owners.Count -ge $histBefore) "language: $($set.language)"

# ---- The new one finds, moves and deletes what the older ones did --------------------------------
$new = & $mine (Scan 'scan-4-new')
$at = @($new | ForEach-Object { Show-Target $_.target })
$less = @($target.Keys | Where-Object { $_ -notin $at -and $null -ne (Get-Print $target[$_]) })
Note "Offered by the older builds and not by the new one: $($less -join '; ')"
Note "Only offered by the new one: $(($at | Where-Object { !$target.ContainsKey($_) }) -join '; ')"
$f = @(& $mine (Scan 'scan-5-old' $old) | Where-Object { $_.target.kind -eq 'folder' })
$ids = @($f.id); & $old remove "$Out\scan-5-old.json" @ids 2>&1 | Out-Null
foreach ($x in & $groups) { & $cli delete $x 2>&1 | Out-Null }
$rest = @("$data\quarantine", "$env:ProgramData\Residue Staging\quarantine" | Where-Object { Test-Path $_ } | ForEach-Object { Get-ChildItem $_ -Recurse -File -Force } | Where-Object Name -notin 'manifest.json', 'busy.lock', 'spare')
Check "What an older build moved can be deleted for good ($($f.Count) folders)" ($f.Count -and !$rest.Count -and !@($f | Where-Object { $null -ne (Get-Print $_.target) }).Count) (($rest | Select-Object -First 5).FullName -join '; ')
sc.exe delete ResidueTestService | Out-Null; schtasks.exe /delete /tn 'Residue test task' /f 2>&1 | Out-Null
