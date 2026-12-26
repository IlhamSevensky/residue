param([string]$Mode = 'Moderate')
. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
Clean-Desk; Plant; $s0 = State
Install-Revo; Start-Process $revo
$end = (Get-Date).AddSeconds(240); do { Start-Sleep 8; See 'list' } while ((Find-Text 'Loading') -and (Get-Date) -lt $end)
[U]::Click(300, 200, $false, $false); Start-Sleep 1; Keys '{END}'; Start-Sleep 1; See 'end'
Click-Text '^Zephyrnote$' -double; Start-Sleep 3; Keys '{ENTER}'
"modes asked: $(Until-Text 'Advanced' 150 'wait-modes')"; Show-Buttons 'modes'
$s1 = State; "gone by its own uninstaller: $(($s1.Keys | Where-Object { $s0[$_] -and !$s1[$_] }) -join '; ')"
Press-It "^.{0,3}$Mode"; Start-Sleep 1; See-Front 'mode-chosen'
$t = Get-Date; Press-It '^Scan$'
for ($i = 0; $i -lt 60; $i++) { Start-Sleep 3; if (Front-Buttons | Where-Object { $_.text -match '^(Select All|Finish|Delete)$' }) { break } }
"results after $([int]((Get-Date) - $t).TotalSeconds) s"
foreach ($page in 'page1', 'page2', 'page3') {
  Start-Sleep 2; See-Front $page; Show-Buttons $page; Read-Tree $page
  if (!(Front-Buttons | Where-Object { $_.text -match '^Select All$' })) { break }
  Press-It '^Select All$'; Start-Sleep 2; See-Front "$page-selected"; Read-Tree "$page-selected"
  Press-It '^Delete$'; Start-Sleep 3; See-Front "$page-sure"; Show-Buttons "$page-sure"
  Press-It '^Yes$'; Start-Sleep 5
  See-Front "$page-deleted"; Show-Buttons "$page-deleted"
  $s2 = State; Show-Gone $s1 $s2 "Revo Free, $Mode, $page, everything it offers"; $s1 = $s2
  Press-It '^Next'; if (!$pressed) { break }
  for ($i = 0; $i -lt 20; $i++) { Start-Sleep 2; if (Front-Buttons | Where-Object { $_.text -match '^(Select All|Finish)$' }) { break } }
}
Get-ChildItem "$env:APPDATA\VS Revo Group", "$env:LOCALAPPDATA\VS Revo Group", "$env:ProgramData\VS Revo Group" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { "its files: $($_.FullName) $($_.Length)" } | Select-Object -First 40
Get-ChildItem 'C:\$Recycle.Bin' -Recurse -Force -Filter '$I*' -ErrorAction SilentlyContinue | ForEach-Object { $b = [IO.File]::ReadAllBytes($_.FullName); "in the Recycle Bin: $([Text.Encoding]::Unicode.GetString($b, 28, $b.Length - 28).Trim([char]0))" } | Select-Object -First 60
