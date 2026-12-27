# The part on video: scan, move to Quarantine, restore, compare, delete for good.
# Loaded by run.ps1: uses the variables and functions of run.ps1 and lib.ps1.
Start-Recording $ffmpeg "$Out\residue-remove-and-restore.mp4"
Say 'A throwaway Windows PC in the cloud' "Real apps were installed and used: 7-Zip, VLC, KeePassXC, WinMerge and Notepad++." 3500
Say 'Then four of them were removed' "7-Zip, VLC and KeePassXC with their own uninstallers. WinMerge's folder was deleted by hand. Notepad++ stays." 4500

Say '1. Scan' 'Residue looks for what the removed apps left behind.' 1000
Press 'Scan' -pick { param($a) $a | Sort-Object { $_.Current.BoundingRectangle.X } | Select-Object -Last 1 }
Await 'Export report' 180 | Out-Null
Wait 1500; Shot '1-results'
Say '2. Safe to remove' 'References to files that no longer exist. These are already selected.' 2500

Say '3. Folders the apps left' 'Folders are never selected by Residue. Each one is opened and looked at first.' 1500
Choose-Folders $folders $r.findings '2-details'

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
Wait 2500; Shot '4-quarantine'
Press 'Restore all'
for ($i = 0; $i -lt 120 -and @(Quarantined | Where-Object state -eq 'moved').Count; $i++) { Wait 250 }
Wait 1200; Shot '5-restored'
$diff = @($moved | Where-Object { (Get-Print $_.target) -cne $prints[(Show-Target $_.target)] })
Check "All $($moved.Count) items came back the same (contents, dates, settings, permissions)" ($moved.Count -and !$diff.Count) (($diff | ForEach-Object { Show-Target $_.target }) -join '; ')
foreach ($d in $diff) {
  $n = (Show-Target $d.target) -replace '\W+', '-'
  $prints[(Show-Target $d.target)] | Set-Content "$Out\diff-$n-before.txt"; Get-Print $d.target | Set-Content "$Out\diff-$n-after.txt"
}
Say 'Compared with before' ($diff.Count ? "$($diff.Count) of $($moved.Count) items are different. See the results." : "All $($moved.Count) items are back: same contents, dates, settings and permissions.") 3500

Say '6. Move them again, then delete for good' 'This time the leftovers of the four removed apps are deleted permanently.' 1000
Press-Fixed 'Leftovers'
Wait 1000
Tick-All @($mine | Where-Object { (Show-Target $_.target) -in $names } | ForEach-Object { "Select $($_.app_guess)" } | Select-Object -Unique)
Move-Them '6'
$second = @(Quarantined | Where-Object state -eq 'moved')
Press-Fixed 'View Quarantine'
Wait 2000
Say '7. Delete permanently' 'The button has to be held down, so one click never deletes anything.' 1200
Press 'Hold to delete permanently' 1900
for ($i = 0; $i -lt 60 -and @(Quarantined | Where-Object state -eq 'moved').Count; $i++) { Wait 250 }
Wait 1200; Shot '7-deleted'
Check "All $($second.Count) items were deleted permanently" ($second.Count -and !@(Quarantined | Where-Object state -eq 'moved').Count -and !@($second | Where-Object { $null -ne (Get-Print $_.target) }).Count) (($second | ForEach-Object { Show-Target $_.target }) -join '; ')
$rest = @("$env:LOCALAPPDATA\Residue Staging\quarantine", "$env:ProgramData\Residue Staging\quarantine" | Where-Object { Test-Path $_ } | ForEach-Object { Get-ChildItem $_ -Recurse -File -Force } | Where-Object Name -notin 'manifest.json', 'busy.lock', 'spare')
Check 'No quarantined files are left on disk' (!$rest.Count) (($rest | Select-Object -First 5 FullName | ForEach-Object FullName) -join '; ')

$same = $true
for ($i = 0; $i -lt $keepData.Count; $i++) { if (((Get-FolderPrint $keepData[$i]) -join "`n") -cne @($keepPrints)[$i]) { $same = $false } }
Check 'Notepad++ (still installed) was not touched' $same
Check 'All personal files are still there, unchanged' (Personal-Safe)
$p = Start-Process 'C:\Program Files\Notepad++\notepad++.exe' -PassThru; Wait 2000; $p.Refresh()
[W]::SetWindowPos($p.MainWindowHandle, [IntPtr]::Zero, -7, $CAP, $W0 + 14, $H0 - $CAP + 7, 0x0040) | Out-Null
Say '8. The app that stayed' 'Notepad++ was never offered and still starts.' 2000
Check 'Notepad++ still starts' (!$p.HasExited)
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
Stop-Process -Name gup -Force -ErrorAction SilentlyContinue   # its update question
[W]::SetForegroundWindow($hwnd) | Out-Null
$bad = @($checks | Where-Object { $_.ok -eq $false }).Count
Say 'Done' "Notepad++ still works and the personal files are untouched. $(@($checks | Where-Object ok).Count) checks passed, $bad failed." 4500
