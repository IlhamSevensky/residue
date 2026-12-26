param([string]$Tool)
$Tool, $Story = $Tool -split '-'; $isReal = $Story -notin 'a', 'b'; $app = $Story -eq 'b' ? 'Orbit' : 'Zephyrnote'
# The maintainer said yes to these licences for this test (Dec 26, 2026). Nothing else their setups offer is taken.
. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
$x86 = ${env:ProgramFiles(x86)}
$T = @{
  geek  = @{ own = '^geek'; src = 'https://geekuninstaller.com/geek.zip', 'EC3AC0EB12AE9D744DE10D3D220EAC83E6F6435D963B6373AE674405AAF85ACA'
    find = 'type'; rules = @(@('^(Yes)$', 3), @('^Finish', 2), @('^(Close|OK)$', 2)) }
  hibit = @{ own = '^HiBit'; src = 'https://www.hibitsoft.ir/HiBitUninstaller/HiBitUninstaller-setup-4.0.10.exe', 'EF4F82968D2AB81E574D8CDDD433C66190947BA5D28CA83BEC8034D124A007DC'
    exe = "$x86\HiBit Uninstaller\HiBitUninstaller.exe"; find = 'search'; rules = @(@('^(Yes)$', 3), @('^Uninstall$', 1), @('^(Next|Scan)', 2), @('^Select All$', 1), @('^Delete', 2), @('^Finish$', 1), @('^(Close|OK)$', 2)) }
  wise  = @{ own = '^WiseProg'; src = 'https://downloads.wisecleaner.com/soft/WPUSetup_3.2.7.271.exe', '38EB4C58EAC53AF4232702B77F4AE0F0D3BA6C2E179560E1F8853DCBCE43F2E1'
    exe = "$x86\Wise\Wise Program Uninstaller\WiseProgramUninstaller.exe"; find = 'search'; rules = @(@('Safe Uninstall', 1), @('^Yes$', 2), @('^(Next|Scan)', 2), @('^(Remove|Delete)( All)?$', 2), @('^(OK|Finish|Close)$', 2)) }
  iobit = @{ own = '^IObit|^Uninst'; src = 'https://cdn.iobit.com/dl/iobituninstaller.exe', 'EFFE8EEA77153B3CF544DFDD6F8C056B3E1FD726E7E067E1735E947963BBFEC7'
    exe = "$x86\IObit\IObit Uninstaller\IObitUninstaler.exe"; find = 'search'; rules = @(@('^Uninstall$', 2), @('^(Yes|Continue)$', 2), @('^Delete$', 2), @('^(OK|Finish|Close|Done)$', 2)) }
}[$Tool]
Clean-Desk; $own = $T.own
if ($isReal) { . "$PSScriptRoot\real.ps1"; Install-Real $Story; $app = @{ obs = 'OBS Studio'; vscode = 'Visual Studio Code'; githubdesktop = 'GitHub Desktop'; epic = 'Epic Games Launcher'; firefox = 'Firefox'; libreoffice = 'LibreOffice' }[$Story] } elseif ($Story -eq 'b') { PlantB } else { Plant }; if ($Tool -eq 'hibit') {
  # It measures every app before it can be used, and Visual Studio on this machine takes it many minutes.
  foreach ($k in 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall') { Get-ChildItem $k | Where-Object { (Get-ItemProperty $_.PSPath).DisplayName -match '^Visual Studio|Cosmos|LLVM|Service Fabric' } | Remove-Item -Recurse -Force }
}
$s0 = $isReal ? @{} : (State)
$file = "$tmp\$Tool-setup$([IO.Path]::GetExtension($T.src[0]))"; curl.exe -fsSL --ssl-revoke-best-effort --retry 3 --max-time 120 -o $file $T.src[0]
if ((Get-FileHash $file).Hash -ne $T.src[1]) { throw 'another file than the one looked at' }
if ($Tool -eq 'geek') { Expand-Archive $file "$tmp\geek"; $exe = "$tmp\geek\geek.exe" } else {
  $exe = $T.exe
  if ($Tool -eq 'iobit') {
    # Its own setup window: turn both extra programs off, make sure they are, then install only the uninstaller.
    Start-Process $file; Start-Sleep 15; See 'setup'
    foreach ($re in 'Advanced SystemCare', 'Driver Booster') {
      $e = (Find-Text $re)[0]; $y = [int](($e.y + $e.y2) / 2)
      if ((Look-At ($e.x - 34) ($y - 10) 34).colour) { "extra program ticked beforehand: $re"; [U]::Click($e.x - 18, $y, $false, $false); Start-Sleep 1; [U]::SetCursorPos(600, 200) | Out-Null; Start-Sleep 1 }
      if ((Look-At ($e.x - 34) ($y - 10) 34).colour) { throw "$re is still ticked" }
    }
    See 'setup-off'; Click-Text '^Install$'
    for ($i = 0; $i -lt 16; $i++) { Start-Sleep 5; See 'installing' -print:($i % 4 -eq 3); if (Find-Text '^(Finish|Done|Start|Launch|Run)|No, thanks|^Skip') { See 'installed' -print; if (Find-Text '^Skip This') { Click-Text '^Skip This'; Start-Sleep 3; See 'skipped' -print }; break } }
    $p = [pscustomobject]@{ HasExited = $true }
  } else { $p = Start-Process $file '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-' -PassThru }
  for ($i = 0; $i -lt 90 -and !($p.HasExited -and (Test-Path $exe)); $i++) { Start-Sleep 1 }
  if (!(Test-Path $exe)) { 'program not found'; See 'no-program' -print; exit 1 }
}
$own = $T.own
Start-Sleep 3; if (!(Get-Process | Where-Object Path -eq $exe)) { Start-Process $exe }; Start-Sleep 25
$h = Own-Window; [U]::SetForegroundWindow($h) | Out-Null
for ($i = 0; $i -lt 14; $i++) { See 'list'; if (!(Find-Text '^Scanning|^Loading')) { break }; Start-Sleep 8 }
"list read after $i more looks"; See-Front 'start'; Show-Buttons 'start'
if ($T.find -eq 'search') {
  $e = @(Front-Buttons | Where-Object { $_.cls -match 'Edit' -and $_.w -gt 60 })[0]
  if ($e) { [U]::Click($e.x, $e.y, $false, $false) } else { Click-Text 'Search' }
  Start-Sleep 1
} else { $r = New-Object U+RECT; [U]::GetWindowRect($h, [ref]$r) | Out-Null; [U]::Click([int](($r.L + $r.R) / 2), [int](($r.T + $r.B) / 2), $false, $false) }
Keys $app.ToLower(); Start-Sleep 3; See-Front 'found'
$row = $isReal ? @($script:seen | Where-Object { $_.text -replace '\W' -match ($app -replace '\W') -and $_.y -gt 150 -and $_.x -lt 620 -and $_.y -lt 600 } | Sort-Object y) : @($script:seen | Where-Object { $_.text -cmatch "^(.{1,3} )?$app( \(x64\).*)?$" -and $_.x -gt 10 -and $_.y -gt 150 } | Sort-Object y); "rows: $(($row | ForEach-Object { "$($_.text)@$($_.x),$($_.y)" }) -join '; ')"
if (!$row -and ($Tool -eq 'hibit' -or $isReal)) { $f = @(Find-Text 'days ago|Today|\d+/202\d|, 2026|\d (MB|GB|KB)$' | Where-Object { $_.y -gt 160 })[0]; if ($f) { $x = @{ geek = 340; hibit = 80; iobit = 240; wise = 320 }[$Tool]; $row = @([pscustomobject]@{ x = $x; x2 = $x + 60; y = $f.y; y2 = $f.y2; text = 'first row' }) } }
if (!$row) { exit 1 }
[U]::Click([int](($row[0].x + $row[0].x2) / 2), [int](($row[0].y + $row[0].y2) / 2), ($Tool -ne 'wise'), $false)
if ($Tool -eq 'geek') { Start-Sleep 3; See-Front 'opened' }
$used = @{}; $prev = $isReal ? @{} : (State); $same = 0; $mid = $null
for ($step = 1; $step -le ($isReal ? 34 : 14); $step++) {
  Start-Sleep ($step -lt 3 ? 4 : 8)
  See-Front "step-$step"; Show-Buttons "step-$step"; if ($step -gt 0 -and $step -lt 9) { Read-Tree "step-$step" }
  $now = $isReal ? @{} : (State); $gone = @($now.Keys | Where-Object { $prev[$_] -and !$now[$_] }); if ($gone) { "GONE at step $step`: $($gone -join '; ')" }; $prev = $now
  $did = $false
  if ($isReal -and (Answer-One)) { $same = 0; continue }
  foreach ($rule in $T.rules) {
    if (($used[$rule[0]] ?? 0) -ge $rule[1]) { continue }
    if ((Front-Buttons | Where-Object { $_.text -match $rule[0] -and $_.on }) -or (Find-Text $rule[0])) {
      if ($isReal -and $rule[0] -match 'Scan|Finish|Remove|Delete' -and $rule[0] -notmatch '^\^\(OK|^\^\(Close') { if (Entries-Of $a) { Wait-Gone }; if ($rule[0] -match 'Finish|Remove|Delete') { Start-Sleep 5; See-Front 'before-delete'; $mid = Snap } }
      Press-It $rule[0]; $used[$rule[0]]++; $did = $true; break
    }
  }
  if (!$did -and $isReal -and $step -gt 1 -and (Entries-Of $a)) { 'still uninstalling'; continue }
  if (!$did) { $same++; 'nothing to press'; if ($same -ge ($isReal ? 14 : 3)) { break } }
}
if ($isReal) { if (!$mid) { 'nothing was offered for deleting'; $mid = Snap }; Say-Real $mid (Snap) $Tool; exit 0 }
Show-Gone $s0 (State) "$Tool, $app, in total"
Get-ChildItem 'C:\$Recycle.Bin' -Recurse -Force -Filter '$I*' -ErrorAction SilentlyContinue | ForEach-Object { $b = [IO.File]::ReadAllBytes($_.FullName); "in the Recycle Bin: $([Text.Encoding]::Unicode.GetString($b, 28, $b.Length - 28).Trim([char]0))" } | Select-Object -First 60

if ($Story -eq 'b') { "Documents\Family now holds: $((Get-ChildItem "$env:USERPROFILE\Documents\Family" -Force -ErrorAction SilentlyContinue).Name -join ', ') (folder there: $(Test-Path "$env:USERPROFILE\Documents\Family"))" }
exit 0
