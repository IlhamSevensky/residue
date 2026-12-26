param([string]$Mode = 'Moderate')
$Mode, $Story, $How = $Mode -split '-'; $isReal = $Story -notin 'a', 'b'; $app = $Story -eq 'b' ? 'Orbit' : 'Zephyrnote'
. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
Clean-Desk; $own = '^Revo'
if ($isReal) { . "$PSScriptRoot\real.ps1"; Install-Real $Story; $app = @{ obs = 'OBS Studio'; vscode = 'Visual Studio Code'; githubdesktop = 'GitHub Desktop'; epic = 'Epic Games Launcher'; firefox = 'Firefox'; libreoffice = 'LibreOffice' }[$Story] } elseif ($Story -eq 'b') { PlantB } else { Plant }
$s0 = $isReal ? @{} : (State)
function Row { @($script:seen | Where-Object { ($isReal ? ($_.text -replace '\W' -match ($app -replace '\W')) : ($_.text -cmatch "^$app$")) -and $_.x -lt 380 -and $_.y -gt 160 -and $_.y -lt 625 } | Sort-Object y) }
$own = '^Revo'; Install-Revo; Start-Process $revo
$end = (Get-Date).AddSeconds(240); do { Start-Sleep 8; See 'list' } while ((Find-Text 'Loading') -and (Get-Date) -lt $end)
[U]::Click(300, 200, $false, $false); Start-Sleep 1; Keys '{END}'; Start-Sleep 1; See 'end'
for ($i = 0; $i -lt 14 -and !(Row); $i++) { Keys '{PGUP}'; Start-Sleep 1; See 'up' }
$e = (Row)[0]; if (!$e) { 'not in the list'; exit 1 }; "ROW '$($e.text)' $($e.x),$($e.y)"; [U]::Click($e.x + 20, [int](($e.y + $e.y2) / 2), $true, $false); Start-Sleep 3; Keys '{ENTER}'
"modes asked: $(Until-Text 'Advanced' 150 'wait-modes')"; Show-Buttons 'modes'
if ($isReal) { Wait-Gone }
$s1 = $isReal ? @{} : (State); "gone by its own uninstaller: $(($s1.Keys | Where-Object { $s0[$_] -and !$s1[$_] }) -join '; ')"
Press-It "^.{0,3}$Mode"; Start-Sleep 1; See-Front 'mode-chosen'
$t = Get-Date; Press-It '^Scan$'
for ($i = 0; $i -lt 60; $i++) { Start-Sleep 3; if (Front-Buttons | Where-Object { $_.text -match '^(Select All|Finish|Delete)$' }) { break } }
"results after $([int]((Get-Date) - $t).TotalSeconds) s"
if ($isReal) { Start-Sleep 2; See-Front 'before-delete'; $mid = Snap }
foreach ($page in 'page1', 'page2', 'page3') {
  Start-Sleep 2; See-Front $page; Show-Buttons $page; Read-Tree $page
  if (!(Front-Buttons | Where-Object { $_.text -match '^Select All$' })) { break }
  if ($How -ne 'default') { Press-It '^Select All$'; Start-Sleep 2 }; See "$page-selected"
  Press-It '^Delete$'; Start-Sleep 3; See-Front "$page-sure"; Show-Buttons "$page-sure"
  Press-It '^Yes$'; Start-Sleep 5
  See-Front "$page-deleted"; Show-Buttons "$page-deleted"
  $s2 = $isReal ? @{} : (State); "PAGE $page removed: $(($s2.Keys | Where-Object { $s1[$_] -and !$s2[$_] }) -join '; ')"; $s1 = $s2
  if (Front-Buttons | Where-Object { $_.text -match '^Next' }) { Press-It '^Next'; Start-Sleep 4 }
}
if ($isReal) { Say-Real $mid (Snap) "Revo $Mode"; exit 0 }
Show-Gone $s0 (State) "Revo Free, $Mode, $app, in total $How"
Get-ChildItem "$env:APPDATA\VS Revo Group", "$env:LOCALAPPDATA\VS Revo Group", "$env:ProgramData\VS Revo Group" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { "its files: $($_.FullName) $($_.Length)" } | Select-Object -First 40
Get-ChildItem $env:LOCALAPPDATA, $env:APPDATA, $env:ProgramData, "$env:ProgramFiles\VS Revo Group", $env:USERPROFILE -Recurse -File -Force -Include *.reg, *.vsb, *.bak, *.hiv -ErrorAction SilentlyContinue | Where-Object LastWriteTime -gt (Get-Date).AddMinutes(-15) | ForEach-Object { "maybe a backup: $($_.FullName) $($_.Length)" }
Get-ChildItem 'C:\$Recycle.Bin' -Recurse -Force -Filter '$I*' -ErrorAction SilentlyContinue | ForEach-Object { $b = [IO.File]::ReadAllBytes($_.FullName); "in the Recycle Bin: $([Text.Encoding]::Unicode.GetString($b, 28, $b.Length - 28).Trim([char]0))" } | Select-Object -First 60
