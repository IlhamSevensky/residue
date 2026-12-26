. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
Clean-Desk; Plant
$s0 = State
Install-Revo; Start-Process $revo
$end = (Get-Date).AddSeconds(240)
do { Start-Sleep 10; See 'list' } while ((Find-Text 'Loading') -and (Get-Date) -lt $end)
"list ready after $([int](240 - ($end - (Get-Date)).TotalSeconds)) s"
See 'start' -print
# The list has no names for other programs to read, so: typing jumps to a program, or scroll.
[U]::Click(300, 200, $false, $false); Start-Sleep 1; [System.Windows.Forms.SendKeys]::SendWait('zephyrnote'); Start-Sleep 2; See 'typed' -print
if (!(Find-Text '^Zephyrnote')) { [System.Windows.Forms.SendKeys]::SendWait('{END}'); Start-Sleep 2; See 'end' -print }
Click-Text '^Zephyrnote' -right; Start-Sleep 2; See 'menu' -print
[System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep 1; See 'again'
Click-Text '^Zephyrnote' -double
foreach ($i in 1..5) { Start-Sleep 5; See "uninstall-$i" -print }
Dump 'uninstall'; Get-Content "$out\tree-uninstall.txt" | Where-Object { $_ -match '^===.*Revo|vTrue' -and $_ -notmatch 'DockBar|ControlBar' } | Select-Object -First 80
