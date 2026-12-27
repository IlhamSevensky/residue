# Ends Residue by force at many moments while it moves or restores items, for the cases that
# cut work off. Nothing may be lost, whatever the moment.
$stores = "$data\quarantine", "$env:ProgramData\Residue Staging\quarantine"
$groups = { @(& $cli quarantine | Where-Object { $_ -match '^(\S+)  \d{4}-' } | ForEach-Object { ($_ -split ' ')[0] }) }
$changed = { @($items | Where-Object { (Get-Print $_.target) -cne $prints[$_.id] }) }
$sleep = { param($ms) $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.Elapsed.TotalMilliseconds -lt $ms) { } }
function Start-Cli($line) {
  $p = Start-Process $cli $line -PassThru -NoNewWindow -RedirectStandardOutput "$tmp\cut.txt" -RedirectStandardError "$tmp\cut-errors.txt"
  $null = $p.Handle; $p
}
# $moves and $backs: how many moments of a removal and of a restore. $quickest says how long, in
# milliseconds, the quickest removal took.
function Cut-Off($file, $items, $name, $moves = 40, $backs = 30, $more = @()) {
  $prints = @{}; foreach ($f in $items) { $prints[$f.id] = Get-Print $f.target }
  $ids = @($items.id)
  $line = ($more | ForEach-Object { $_ -match '^--' ? $_ : "`"$_`"" }) -join ' '
  # How long moving and restoring take once they have begun.
  $p = Start-Cli "remove `"$file`" $($ids -join ' ') $line"
  while (!$p.HasExited -and !(Get-ChildItem $stores -Filter manifest.json -Recurse -Depth 1 -ErrorAction SilentlyContinue)) { }
  $w = [Diagnostics.Stopwatch]::StartNew(); $p.WaitForExit(); $move = $w.ElapsedMilliseconds
  Check "$name`: All $($items.Count) items moved when nothing gets in the way" (!@($items | Where-Object { $null -ne (Get-Print $_.target) }).Count) ((Get-Content "$tmp\cut.txt" | Where-Object { $_ -match '^Skipped' }) -join '; ')
  $w = [Diagnostics.Stopwatch]::StartNew(); & $cli restore @(& $groups)[0] | Out-Null; $back = $w.ElapsedMilliseconds
  Check "$name`: and came back the same" (!(& $changed).Count) (List (& $changed))
  $times = "$move and $back ms"
  # Windows is slower the first time, so the moments are spread over the second one.
  $p = Start-Cli "remove `"$file`" $($ids -join ' ') $line"
  while (!$p.HasExited -and !(Get-ChildItem $stores -Filter manifest.json -Recurse -Depth 1 -ErrorAction SilentlyContinue)) { }
  $w = [Diagnostics.Stopwatch]::StartNew(); $p.WaitForExit(); $move = [Math]::Min($move, $w.ElapsedMilliseconds)
  $w = [Diagnostics.Stopwatch]::StartNew(); & $cli restore @(& $groups)[0] | Out-Null; $back = [Math]::Min($back, $w.ElapsedMilliseconds)
  Note "$name`: The first time took $times. Moving takes $move ms, restoring $back ms"

  $log = @(); $lost = @(); $wrongAfter = @()
  $steps = $moves; $inWork = 0
  foreach ($n in 0..($steps - 1)) {
    # Spread over the work, and never later than the quickest move so far took.
    $at = [int]($move * (($n * 0.618) % 1))
    $p = Start-Cli "remove `"$file`" $($ids -join ' ') $line"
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
  Note "$name`: Ended by force $inWork times before the move was done"
  Note "$name`: Moving cut off: $($log -join ' | ')"
  Check "$name`: Cut off at $steps moments while moving, no item is ever missing from both places" (!$lost.Count) ($lost -join '; ')
  Check "$name`: Each time a restore brings all of it back the same" (!$wrongAfter.Count) ($wrongAfter -join ' || ')

  $log = @(); $lost = @(); $wrongAfter = @(); $steps = $backs; $inWork = 0
  foreach ($n in 0..($steps - 1)) {
    & $cli remove $file @ids @more 2>&1 | Out-Null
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
  Note "$name`: Ended by force $inWork times before the restore was done"
  Note "$name`: Restoring cut off: $($log -join ' | ')"
  Check "$name`: Cut off at $steps moments while restoring, no item is ever missing from both places" (!$lost.Count) ($lost -join '; ')
  Check "$name`: Each time a second restore brings the rest back the same" (!$wrongAfter.Count) ($wrongAfter -join ' || ')
  $rest = @(Quarantined | Where-Object { $_.state -notin 'restored', 'skipped', 'pending', 'deleted' })
  Check "$name`: Quarantine holds nothing afterwards" (!$rest.Count) (($rest | ForEach-Object { "$($_.state) $(Show-Target $_.target)" }) -join '; ')
  $script:quickest = $move
}
