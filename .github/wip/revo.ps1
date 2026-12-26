param([string]$Mode = 'Moderate')
$Mode, $Story, $How = $Mode -split '-'; $app = $Story -eq 'b' ? 'Orbit' : 'Zephyrnote'
. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
Clean-Desk; if ($Story -eq 'b') { PlantB } else { Plant }; $s0 = State
$own = '^Revo'; Install-Revo; Start-Process $revo
$end = (Get-Date).AddSeconds(240); do { Start-Sleep 8; See 'list' } while ((Find-Text 'Loading') -and (Get-Date) -lt $end)
[U]::Click(300, 200, $false, $false); Start-Sleep 1; Keys '{END}'; Start-Sleep 1; See 'end'
if ($Story -eq 'b') { for ($i = 0; $i -lt 12 -and !($script:seen | Where-Object { $_.text -cmatch "^$app$" }); $i++) { Keys '{PGUP}'; Start-Sleep 1; See 'up' } }
Click-Text "^$app$" -double; Start-Sleep 3; Keys '{ENTER}'
"modes asked: $(Until-Text 'Advanced' 150 'wait-modes')"; Show-Buttons 'modes'
$s1 = State; "gone by its own uninstaller: $(($s1.Keys | Where-Object { $s0[$_] -and !$s1[$_] }) -join '; ')"
Press-It "^.{0,3}$Mode"; Start-Sleep 1; See-Front 'mode-chosen'
$t = Get-Date; Press-It '^Scan$'
for ($i = 0; $i -lt 60; $i++) { Start-Sleep 3; if (Front-Buttons | Where-Object { $_.text -match '^(Select All|Finish|Delete)$' }) { break } }
"results after $([int]((Get-Date) - $t).TotalSeconds) s"
foreach ($page in 'page1', 'page2', 'page3') {
  Start-Sleep 2; See-Front $page; Show-Buttons $page; Read-Tree $page
  if (!(Front-Buttons | Where-Object { $_.text -match '^Select All$' })) { break }
  if ($How -ne 'default') { Press-It '^Select All$'; Start-Sleep 2 }; See "$page-selected"
  Press-It '^Delete$'; Start-Sleep 3; See-Front "$page-sure"; Show-Buttons "$page-sure"
  Press-It '^Yes$'; Start-Sleep 5
  See-Front "$page-deleted"; Show-Buttons "$page-deleted"
  $s2 = State; "PAGE $page removed: $(($s2.Keys | Where-Object { $s1[$_] -and !$s2[$_] }) -join '; ')"; $s1 = $s2
  if (Front-Buttons | Where-Object { $_.text -match '^Next' }) { Press-It '^Next'; Start-Sleep 4 }
}
Show-Gone $s0 (State) "Revo Free, $Mode, $app, in total $How"
Get-ChildItem "$env:APPDATA\VS Revo Group", "$env:LOCALAPPDATA\VS Revo Group", "$env:ProgramData\VS Revo Group" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { "its files: $($_.FullName) $($_.Length)" } | Select-Object -First 40
Get-ChildItem $env:LOCALAPPDATA, $env:APPDATA, $env:ProgramData, "$env:ProgramFiles\VS Revo Group", $env:USERPROFILE -Recurse -File -Force -Include *.reg, *.vsb, *.bak, *.hiv -ErrorAction SilentlyContinue | Where-Object LastWriteTime -gt (Get-Date).AddMinutes(-15) | ForEach-Object { "maybe a backup: $($_.FullName) $($_.Length)" }
Get-ChildItem 'C:\$Recycle.Bin' -Recurse -Force -Filter '$I*' -ErrorAction SilentlyContinue | ForEach-Object { $b = [IO.File]::ReadAllBytes($_.FullName); "in the Recycle Bin: $([Text.Encoding]::Unicode.GetString($b, 28, $b.Length - 28).Trim([char]0))" } | Select-Object -First 60
