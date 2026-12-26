param([string]$Mode = 'Moderate')
. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
Clean-Desk; Plant; $s0 = State
Install-Revo; Start-Process $revo
$end = (Get-Date).AddSeconds(240); do { Start-Sleep 8; See 'list' } while ((Find-Text 'Loading') -and (Get-Date) -lt $end)
[U]::Click(300, 200, $false, $false); Start-Sleep 1; Keys '{END}'; Start-Sleep 1; See 'end'
Click-Text '^Zephyrnote$' -double; Start-Sleep 3; See-Front 'ask'; Read-Tree 'ask'
$rp0 = @(Get-ComputerRestorePoint -ErrorAction SilentlyContinue).Count
Keys '{ENTER}'
"modes asked: $(Until-Text 'Advanced' 150 'wait-modes')"; See-Front 'modes'; Read-Tree 'modes'
$s1 = State; "gone by its own uninstaller: $(($s1.Keys | Where-Object { $s0[$_] -and !$s1[$_] }) -join '; ')"
Click-Text "^.{0,3}$Mode"; Start-Sleep 1; See-Front 'mode-chosen'
Click-Text '^Scan$' -last
$t = Get-Date
"results: $(Until-Text 'Select All|Finish|no leftover|not found' 200 'wait-scan') after $([int]((Get-Date) - $t).TotalSeconds) s"
foreach ($page in 'page1', 'page2') {
  See-Front $page; Read-Tree $page
  if (!(Find-Text 'Select All')) { break }
  Click-Text '^Select All'; Start-Sleep 2; See-Front "$page-selected"; Read-Tree "$page-selected"
  Click-Text '^Delete$' -last; Start-Sleep 3; See-Front "$page-sure"
  if (Find-Text '^Yes$') { Click-Text '^Yes$' -last; Start-Sleep 5 }
  See-Front "$page-deleted"
  $s2 = State; Show-Gone $s1 $s2 "Revo Free, $Mode, after $page, everything it offers"; $s1 = $s2
  if (Find-Text '^Next') { Click-Text '^Next' -last; Start-Sleep 4 }
}
See-Front 'end'
"restore points: before $rp0, now $(@(Get-ComputerRestorePoint -ErrorAction SilentlyContinue).Count)"
Get-ChildItem "$env:APPDATA\VS Revo Group", "$env:LOCALAPPDATA\VS Revo Group", "$env:ProgramData\VS Revo Group" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { "its files: $($_.FullName) $($_.Length)" } | Select-Object -First 40
(New-Object -ComObject Shell.Application).Namespace(10).Items() | ForEach-Object { "in the Recycle Bin: $($_.Name)" } | Select-Object -First 40
