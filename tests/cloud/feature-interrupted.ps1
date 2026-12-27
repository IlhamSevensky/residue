# Work that is cut off: Residue is ended by force at many moments while it moves or
# restores what real apps left. Nothing may be lost, whatever the moment.
$apps = @(
  @{ id = '7zip.7zip'; at = '7-Zip'; exe = '7zFM.exe' }
  @{ id = 'WinMerge.WinMerge'; at = 'WinMerge'; exe = 'WinMergeU.exe' }
  @{ id = 'VideoLAN.VLC'; at = 'VideoLAN\VLC'; exe = 'vlc.exe' }
  @{ id = 'qBittorrent.qBittorrent'; at = 'qBittorrent'; exe = 'qbittorrent.exe' }
)
$base = @(Shown (Scan 'scan-0-before') | ForEach-Object { Show-Target $_.target })
$apps = @($apps | Where-Object { (Installs $_.id @('--scope', 'machine')) -or (Installs $_.id) } | Where-Object { Find-App $_ })
foreach ($a in $apps) { Use "$($a.dir)\$($a.exe)" 8 | Out-Null }
$code = "$env:LOCALAPPDATA\Programs\VSCodium\VSCodium.exe"
if (Installs 'VSCodium.VSCodium') { if (Test-Path $code) { Use $code 15 | Out-Null } }
Scan 'scan-1-installed' | Out-Null
Uninstalls '^VSCodium' | Out-Null
foreach ($a in $apps) { Delete-By-Hand $a.dir | Out-Null }
$r = Scan 'scan-2-gone'
$file = "$Out\scan-2-gone.json"
$items = @(Offered $r | Where-Object { (Show-Target $_.target) -notin $base })
$prints = @{}; foreach ($f in $items) { $prints[$f.id] = Get-Print $f.target }
Note "$($items.Count) items: $(($items | Group-Object { $_.target.kind } | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
$ids = @($items.id)
$stores = "$data\quarantine", "$env:ProgramData\Residue Staging\quarantine"
$groups = { @(& $cli quarantine | Where-Object { $_ -match '^(\S+)  \d{4}-' } | ForEach-Object { ($_ -split ' ')[0] }) }
$changed = { @($items | Where-Object { (Get-Print $_.target) -cne $prints[$_.id] }) }
$sleep = { param($ms) $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.Elapsed.TotalMilliseconds -lt $ms) { } }
function Start-Cli($line) {
  $p = Start-Process $cli $line -PassThru -NoNewWindow -RedirectStandardOutput "$tmp\cut.txt" -RedirectStandardError "$tmp\cut-errors.txt"
  $null = $p.Handle; $p
}
# How long moving and restoring take once they have begun.
$p = Start-Cli "remove `"$file`" $($ids -join ' ')"
while (!$p.HasExited -and !(Get-ChildItem $stores -Filter manifest.json -Recurse -Depth 1 -ErrorAction SilentlyContinue)) { }
$w = [Diagnostics.Stopwatch]::StartNew(); $p.WaitForExit(); $move = $w.ElapsedMilliseconds
Check "All $($items.Count) items moved when nothing gets in the way" (!@($items | Where-Object { $null -ne (Get-Print $_.target) }).Count) ((Get-Content "$tmp\cut.txt" | Where-Object { $_ -match '^Skipped' }) -join '; ')
$w = [Diagnostics.Stopwatch]::StartNew(); & $cli restore @(& $groups)[0] | Out-Null; $back = $w.ElapsedMilliseconds
Check 'and came back the same' (!(& $changed).Count) (List (& $changed))
$times = "$move and $back ms"
# Windows is slower the first time, so the moments are spread over the second one.
$p = Start-Cli "remove `"$file`" $($ids -join ' ')"
while (!$p.HasExited -and !(Get-ChildItem $stores -Filter manifest.json -Recurse -Depth 1 -ErrorAction SilentlyContinue)) { }
$w = [Diagnostics.Stopwatch]::StartNew(); $p.WaitForExit(); $move = [Math]::Min($move, $w.ElapsedMilliseconds)
$w = [Diagnostics.Stopwatch]::StartNew(); & $cli restore @(& $groups)[0] | Out-Null; $back = [Math]::Min($back, $w.ElapsedMilliseconds)
Note "The first time took $times. Moving takes $move ms, restoring $back ms"

$log = @(); $lost = @(); $wrongAfter = @()
$steps = 40; $inWork = 0
foreach ($n in 0..($steps - 1)) {
  # Spread over the work, and never later than the quickest move so far took.
  $at = [int]($move * (($n * 0.618) % 1))
  $p = Start-Cli "remove `"$file`" $($ids -join ' ')"
  while (!$p.HasExited -and !(Get-ChildItem $stores -Filter manifest.json -Recurse -Depth 1 -ErrorAction SilentlyContinue)) { }
  & $sleep $at
  $cut = !$p.HasExited; if ($cut) { $p.Kill(); $inWork++ } elseif ($at) { $move = [Math]::Min($move, $at) }; $p.WaitForExit()
  $g = & $groups
  $states = @(Quarantined | Group-Object state | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', '
  # Every item is in its place, or its record says that Quarantine has it.
  $held = @(Quarantined | Where-Object { $_.state -in 'moved', 'moving', 'partial' } | ForEach-Object { Show-Target $_.target })
  $lost += @($items | Where-Object { $null -eq (Get-Print $_.target) -and (Show-Target $_.target) -notin $held } | ForEach-Object { "after $at ms: $(Show-Target $_.target)" })
  $said = foreach ($x in $g) { & $cli restore $x 2>&1 }
  $bad = & $changed
  $log += "$at ms$($cut ? '' : ' (already done)'): $states"
  if ($bad.Count) { $wrongAfter += "cut after $at ms: $(List $bad) $said"; & $cli restore @(& $groups)[0] 2>&1 | Out-Null }
}
Note "Ended by force $inWork times before the move was done"
Note "Moving cut off: $($log -join ' | ')"
Check "Cut off at $steps moments while moving, no item is ever missing from both places" (!$lost.Count) ($lost -join '; ')
Check 'Each time a restore brings all of it back the same' (!$wrongAfter.Count) ($wrongAfter -join ' || ')

$log = @(); $lost = @(); $wrongAfter = @(); $steps = 30; $inWork = 0
foreach ($n in 0..($steps - 1)) {
  & $cli remove $file @ids 2>&1 | Out-Null
  $g = @(& $groups)[0]
  $at = [int]($back * (($n * 0.618) % 1))
  $p = Start-Cli "restore $g"
  & $sleep $at
  $cut = !$p.HasExited; if ($cut) { $p.Kill(); $inWork++ } elseif ($at) { $back = [Math]::Min($back, $at) }; $p.WaitForExit()
  $states = @(Quarantined | Group-Object state | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', '
  $held = @(Quarantined | Where-Object { $_.state -in 'moved', 'restoring', 'partial' } | ForEach-Object { Show-Target $_.target })
  $lost += @($items | Where-Object { $null -eq (Get-Print $_.target) -and (Show-Target $_.target) -notin $held } | ForEach-Object { "after $at ms: $(Show-Target $_.target)" })
  $said = foreach ($x in & $groups) { & $cli restore $x 2>&1 }
  $bad = & $changed
  $log += "$at ms$($cut ? '' : ' (already done)'): $states"
  if ($bad.Count) { $wrongAfter += "cut after $at ms: $(List $bad) $said" }
}
Note "Ended by force $inWork times before the restore was done"
Note "Restoring cut off: $($log -join ' | ')"
Check "Cut off at $steps moments while restoring, no item is ever missing from both places" (!$lost.Count) ($lost -join '; ')
Check 'Each time a second restore brings the rest back the same' (!$wrongAfter.Count) ($wrongAfter -join ' || ')
$rest = @(Quarantined | Where-Object { $_.state -notin 'restored', 'skipped', 'pending', 'deleted' })
Check 'Quarantine holds nothing afterwards' (!$rest.Count) (($rest | ForEach-Object { "$($_.state) $(Show-Target $_.target)" }) -join '; ')

# ---- A file of it is open in another program ----------------------------------------------
$f = @($items | Where-Object { $_.target.kind -eq 'folder' -and (Get-ChildItem -LiteralPath $_.target.path -Recurse -File -Force) })[0]
if ($f) {
  $open = [IO.File]::Open((Get-ChildItem -LiteralPath $f.target.path -Recurse -File -Force)[0].FullName, 'Open', 'Read', 'None')
  $said = (& $cli remove $file $f.id 2>&1) -join '; '
  $open.Dispose()
  Check 'A folder with an open file stays whole, and the reason is given' ((Get-Print $f.target) -ceq $prints[$f.id] -and $said -match 'Skipped') $said
}

# ---- The window: ended by force in the middle, then opened again -----------------------------
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch {}
Get-ChildItem $stores -Directory -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
$p = Start-Cli "remove `"$file`" $($ids -join ' ')"
while (!$p.HasExited -and !(Get-ChildItem $stores -Filter manifest.json -Recurse -Depth 1 -ErrorAction SilentlyContinue)) { }
& $sleep ([int]($move / 3))
$cut = !$p.HasExited; if ($cut) { $p.Kill() }; $p.WaitForExit()
Start-App $gui
Wait 1500; Shot '1-next-start'
$n = Names
Check 'The next start says what was interrupted' ($cut -and [bool]($n | Where-Object { $_ -match 'was interrupted' })) (($n | Where-Object { $_ -match 'interrupt|item|restore' }) -join ' | ')
if (All 'Restore') {
  Press-Fixed 'Restore'
  for ($i = 0; $i -lt 400 -and @(Quarantined | Where-Object { $_.state -in 'moved', 'restoring', 'moving', 'partial' }).Count; $i++) { Wait 250 }
  Wait 1500; Shot '2-restored'
}
$bad = & $changed
Check 'Restore in the window brings all of it back the same' (!$bad.Count) (List $bad)
Stop-Process -Id $app.Id -Force; Wait 800
Start-App $gui; Wait 1500; Shot '3-closed-by-force'
Note "After the window itself was ended by force it says: $((Names | Where-Object { $_ -match 'unexpectedly|interrupt' }) -join ' | ')"
