# IObit's setup up to the choice of extra programs, which are turned off. Installs nothing.
. "$PSScriptRoot\ui.ps1"; Clean-Desk
$f = "$tmp\iobit-setup.exe"; curl.exe -fsSL --ssl-revoke-best-effort --retry 3 -o $f https://cdn.iobit.com/dl/iobituninstaller.exe
if ((Get-FileHash $f).Hash -ne 'EFFE8EEA77153B3CF544DFDD6F8C056B3E1FD726E7E067E1735E947963BBFEC7') { throw 'another file' }
Start-Process $f; Start-Sleep 15; See 'setup'
foreach ($re in 'Advanced SystemCare', 'Driver Booster') {
  $e = (Find-Text $re)[0]; $y = [int](($e.y + $e.y2) / 2)
  $a = Look-At ($e.x - 34) ($y - 10) 34; "BOX $re before, coloured dots $($a.colour)"; $a.rows
  [U]::Click($e.x - 18, $y, $false, $false); Start-Sleep 1; [U]::SetCursorPos(600, 200) | Out-Null; Start-Sleep 1
  $a = Look-At ($e.x - 34) ($y - 10) 34; "BOX $re after a click, coloured dots $($a.colour)"; $a.rows
}
Click-Text '^Custom Install'; Start-Sleep 2; See 'custom' -print
