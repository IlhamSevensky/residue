# Only the start of IObit's setup, to see what it asks and offers.
. "$PSScriptRoot\ui.ps1"; Clean-Desk
$f = "$tmp\iobit-setup.exe"; curl.exe -fsSL --ssl-revoke-best-effort --retry 3 -o $f https://cdn.iobit.com/dl/iobituninstaller.exe
if ((Get-FileHash $f).Hash -ne 'EFFE8EEA77153B3CF544DFDD6F8C056B3E1FD726E7E067E1735E947963BBFEC7') { throw 'another file' }
Start-Process $f; Start-Sleep 15; $own = 'iobit-setup|Setup'; See 'setup' -print
Get-Process | Where-Object { $_.Path -match 'iobit|\\Temp\\' } | ForEach-Object { "running: $($_.Name) $($_.Path)" }
