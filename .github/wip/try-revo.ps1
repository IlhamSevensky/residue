. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
Clean-Desk; Plant
$s0 = State; "not planted: $(($s0.Keys | Where-Object { !$s0[$_] }) -join '; ')"
Install-Revo; Start-Process $revo; Start-Sleep 14
See 'start' -print
Click-Text '^Zephyrnote$'; Start-Sleep 1
Click-Text '^Zephyrnote$' -right; Start-Sleep 2; See 'menu' -print
[System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep 1
See 'again'; Click-Text '^Zephyrnote$' -double
foreach ($i in 1..4) { Start-Sleep 5; See "uninstall-$i" -print }
Dump 'uninstall'; Get-Content "$out\tree-uninstall.txt" | Where-Object { $_ -match '^===.*Revo|vTrue|^  a (Button|Radio|Check|Tree|List)' } | Select-Object -First 120
Show-Gone $s0 (State) 'after the app''s own uninstaller'
