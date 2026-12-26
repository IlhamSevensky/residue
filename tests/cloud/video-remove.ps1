# The part on video: scan, move to Quarantine, restore, compare, delete for good.
# Loaded by run.ps1: uses the variables and functions of run.ps1 and lib.ps1.
function Quarantined {
  foreach ($s in "$env:LOCALAPPDATA\Residue Staging\quarantine", "$env:ProgramData\Residue Staging\quarantine") {
    Get-ChildItem "$s\*\manifest.json" -ErrorAction SilentlyContinue | ForEach-Object { Read-Report $_.FullName | ForEach-Object items }
  }
}
function Review-Button { $n = @(Names | Where-Object { $_ -match '^Review \d+ items?$' }); if (!$n.Count) { throw 'no Review button' }; $n[-1] }
function Move-Them($shot) {
  Press-Fixed (Review-Button)
  Await 'Move to Quarantine' | Out-Null
  Shot "$shot-review"; Wait 1500
  Press-Fixed 'Move to Quarantine'
  Await 'View Quarantine' 90 | Out-Null
  Wait 800; Shot "$shot-moved"
}

Start-Recording $ffmpeg "$Out\residue-remove-and-restore.mp4"
Say 'A throwaway Windows PC in the cloud' "Real apps were installed and used: 7-Zip, VLC, KeePassXC, WinMerge and Notepad++." 3500
Say 'Then four of them were removed' "7-Zip, VLC and KeePassXC with their own uninstallers. WinMerge's folder was deleted by hand. Notepad++ stays." 4500

Say '1. Scan' 'Residue looks for what the removed apps left behind.' 1000
Press 'Scan' -pick { param($a) $a | Sort-Object { $_.Current.BoundingRectangle.X } | Select-Object -Last 1 }
Await 'Export report' 180 | Out-Null
Wait 1500; Shot '1-results'
Say '2. Safe to remove' 'References to files that no longer exist. These are already selected.' 2500

Say '3. Folders the apps left' 'Folders are never selected by Residue. Each one is opened and looked at first.' 1500
$opened = @{}
foreach ($f in $folders) {
  $small = ($f.size_bytes ?? 0) -lt 1MB
  if ($f.class -eq 'weak') {
    $s = $small ? 'Other possible leftovers' : 'Possible leftovers'
    if (!$opened[$s]) { Press-Near $s 'Show'; $opened[$s] = $true }
  }
  $same = @($r.findings | Where-Object { !$_.protected -and $_.class -eq $f.class -and $_.app_guess -eq $f.app_guess })
  if ($same.Count -gt 1) {
    $k = "$($f.app_guess)/$($f.class)"
    if (!$opened[$k]) { Click-At (Into-View { $a = @(All $f.app_guess)[-1]; $y = $a.Current.BoundingRectangle.Top; All 'Show details' | Where-Object { $_.Current.BoundingRectangle.Top -ge $y - 12 } | Sort-Object { $_.Current.BoundingRectangle.Top } | Select-Object -First 1 }); $opened[$k] = $true }
    Press-Near $f.target.path 'View details'
  } else {
    Click-At (Into-View { $a = @(All $f.app_guess)[-1]; $y = $a.Current.BoundingRectangle.Top; All 'View details' | Where-Object { $_.Current.BoundingRectangle.Top -ge $y - 12 } | Sort-Object { $_.Current.BoundingRectangle.Top } | Select-Object -First 1 })
  }
  Await 'Select for removal' | Out-Null
  $shown = [bool](All $f.target.path).Count
  Check "Details show the right folder: $($f.target.path)" $shown
  Shot "2-details-$(($f.target.path -split '\\')[-2..-1] -join '-')"; Wait 1500
  Press-Fixed 'Select for removal'
}

Say '4. Move to Quarantine' 'Nothing is deleted yet. Everything can be restored.' 1200
Move-Them '3'
$moved = @(Quarantined | Where-Object state -eq 'moved')
$names = @($moved | ForEach-Object { Show-Target $_.target })
Check "All $($folders.Count) chosen folders are in Quarantine" (!@($folders | Where-Object { (Show-Target $_.target) -notin $names }).Count) "$($moved.Count) items moved: $($names -join '; ')"
Check 'Every moved item is gone from its place' (!@($moved | Where-Object { $null -ne (Get-Print $_.target) }).Count)
$skipped = @(Quarantined | Where-Object state -eq 'skipped')
Check 'Nothing was skipped' (!$skipped.Count) (($skipped | ForEach-Object { "$(Show-Target $_.target): $($_.note)" }) -join '; ')
Check 'Nothing moved that the scan did not offer' (!@($names | Where-Object { !$prints.ContainsKey($_) }).Count)
Wait 1000

Say '5. Restore' 'Changed your mind? Restore all puts everything back where it was.' 800
Press-Fixed 'View Quarantine'
Wait 800; Shot '4-quarantine'
Press 'Restore all'
for ($i = 0; $i -lt 120 -and @(Quarantined | Where-Object state -eq 'moved').Count; $i++) { Wait 250 }
Wait 1200; Shot '5-restored'
$diff = @($moved | Where-Object { (Get-Print $_.target) -cne $prints[(Show-Target $_.target)] })
Check "All $($moved.Count) items came back exactly the same (contents, dates, permissions)" ($moved.Count -and !$diff.Count) (($diff | ForEach-Object { Show-Target $_.target }) -join '; ')
foreach ($d in $diff) {
  $n = (Show-Target $d.target) -replace '\W+', '-'
  $prints[(Show-Target $d.target)] | Set-Content "$Out\diff-$n-before.txt"; Get-Print $d.target | Set-Content "$Out\diff-$n-after.txt"
}
Say 'Compared with before' ($diff.Count ? "$($diff.Count) of $($moved.Count) items are different. See the results." : "All $($moved.Count) items are back: same files, same contents, same dates and permissions.") 3500

Say '6. Move them again, then delete for good' 'This time the leftovers of the four removed apps are deleted permanently.' 1000
Press-Fixed 'Leftovers'
Wait 1000
foreach ($app in $mine | Where-Object { (Show-Target $_.target) -in $names } | ForEach-Object app_guess | Select-Object -Unique) {
  $label = "Select $app"
  for ($n = @(All $label).Count - 1; $n -ge 0; $n--) {
    $e = Into-View { @(All $label)[$n] }
    $on = $false; $t = $null
    if ($e.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$t)) { $on = $t.Current.ToggleState -eq 'On' }
    if (!$on) { Click-At $e }
  }
}
Move-Them '6'
$second = @(Quarantined | Where-Object state -eq 'moved')
Press-Fixed 'View Quarantine'
Wait 1000
Say '7. Delete permanently' 'The button has to be held down, so one click never deletes anything.' 1200
Press 'Hold to delete permanently' 1900
for ($i = 0; $i -lt 60 -and @(Quarantined | Where-Object state -eq 'moved').Count; $i++) { Wait 250 }
Wait 1200; Shot '7-deleted'
Check "All $($second.Count) items were deleted permanently" ($second.Count -and !@(Quarantined | Where-Object state -eq 'moved').Count -and !@($second | Where-Object { $null -ne (Get-Print $_.target) }).Count) (($second | ForEach-Object { Show-Target $_.target }) -join '; ')
$rest = @("$env:LOCALAPPDATA\Residue Staging\quarantine", "$env:ProgramData\Residue Staging\quarantine" | Where-Object { Test-Path $_ } | ForEach-Object { Get-ChildItem $_ -Recurse -File -Force } | Where-Object Name -ne 'manifest.json')
Check 'No quarantined files are left on disk' (!$rest.Count) (($rest | Select-Object -First 5 FullName | ForEach-Object FullName) -join '; ')

$same = $true
for ($i = 0; $i -lt $keepData.Count; $i++) { if (((Get-FolderPrint $keepData[$i]) -join "`n") -cne @($keepPrints)[$i]) { $same = $false } }
Check 'Notepad++ (still installed) was not touched' $same
Check 'All personal files are still there, unchanged' (Personal-Safe)
$p = Start-Process 'C:\Program Files\Notepad++\notepad++.exe' -PassThru; Wait 2500; $p.Refresh()
Check 'Notepad++ still starts' (!$p.HasExited)
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
[W]::SetForegroundWindow($hwnd) | Out-Null
$bad = @($checks | Where-Object { $_.ok -eq $false }).Count
Say 'Done' "Notepad++ still works and the personal files are untouched. $(@($checks | Where-Object ok).Count) checks passed, $bad failed." 4500
