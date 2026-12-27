# One new feature of Residue at a time, with real apps on a throwaway Windows
# machine: alike names, sounds and firewall rules, Steam folders, setup files,
# caches, Residue's own setup, limited mode, work that is cut off, folders that two
# apps share, an update over an older Residue, and the app in Indonesian.
# See docs/cloud-tests.md. Never run this on a PC you care about.
param([Parameter(Mandatory)][string]$Case, [string]$Dist = 'dist', [string]$OldDist = 'dist-old', [string]$Out = 'cloud-out')
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This test installs and removes apps. It only runs on a GitHub runner.' }
$here = $PSScriptRoot
. "$here\lib.ps1"
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$shots = (New-Item -ItemType Directory -Force "$Out\shots").FullName
$tmp = (New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\cloud").FullName
$cli = (Resolve-Path "$Dist\residue-cli-staging.exe").Path
$gui = (Resolve-Path "$Dist\Residue-Staging-Portable.exe").Path
$setupExe = (Resolve-Path "$Dist\Residue-Staging-Setup.exe").Path
$home1 = "$env:ProgramFiles\Residue Staging"   # where setup puts it
$homeKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Residue Staging'
$data = "$env:LOCALAPPDATA\Residue Staging"
$shell = New-Object -ComObject WScript.Shell

function Shown($report) { @($report.findings | Where-Object { !$_.protected }) }
function Offered($report) { @($report.findings | Where-Object { !$_.protected -and !$_.view_only }) }
function List($items) { (@($items) | Where-Object { $_ } | ForEach-Object { "$($_.class): $(Show-Target $_.target)" }) -join '; ' }
function Scan($name, $exe = $cli) {
  & $exe scan --out "$Out\$name.json" | Out-Null
  if ($LASTEXITCODE) { throw "the scan '$name' failed" }
  Read-Report "$Out\$name.json"
}
# A scan by someone who never used Residue before: nothing is remembered.
function First-Scan($name, $exe = $cli) {
  if (Test-Path $data) { Move-Item $data "$tmp\residue-data" }
  try { Scan $name $exe } finally {
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path "$tmp\residue-data") { Move-Item "$tmp\residue-data" $data }
  }
}
function Installs($id, $more = @()) {
  foreach ($try in 1..2) {
    $said = winget install --id $id -e --source winget --silent --accept-package-agreements --accept-source-agreements --disable-interactivity @more 2>&1
    if (!$LASTEXITCODE -or "$said" -match 'existing package already installed') { return $true }
    Start-Sleep 5; winget source update --name winget --disable-interactivity | Out-Null
  }
  Write-Host "winget could not install $id`: $(($said | Select-Object -Last 3) -join ' ')"
  $false
}
# Runs the app's own uninstaller without questions, after closing the app. Gives up
# after a while, so one that waits for something never holds up the run.
function Uninstalls($name, $entries = $null) {
  if (!$entries) { $entries = @(Get-Entries | Where-Object { $_.DisplayName -match $name } | ForEach-Object PSPath) }
  foreach ($at in $entries) {
    $e = Get-ItemProperty -LiteralPath $at -ErrorAction SilentlyContinue
    if (!$e.UninstallString) { continue }
    $dirs = @($e.InstallLocation, ($e.UninstallString -match '^"?([^"]+\.exe)' ? (Split-Path $Matches[1]) : $null) | Where-Object { $_ -and $_.Trim('" \').Length -gt 12 -and $_ -notlike '*\Package Cache\*' -and $_ -notlike "$env:windir*" } | ForEach-Object { $_.Trim('" ').TrimEnd('\') })
    Close-In $dirs
    try {
      if ($e.PSChildName -match '^\{[0-9A-F-]{36}\}$' -and $e.UninstallString -match 'msiexec') { Run-Setup msiexec.exe "/x $($e.PSChildName) /qn /norestart" 180 }
      else {
        $cmd = $e.QuietUninstallString ? $e.QuietUninstallString : $e.UninstallString
        $exe, $rest = $cmd -match '^"([^"]+)"\s*(.*)$' ? ($Matches[1], $Matches[2]) : $cmd -match '^(.+?\.exe)\s*(.*)$' ? ($Matches[1], $Matches[2]) : ($cmd, '')
        if ($exe -match 'unins\d+\.exe$') { $rest = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' } elseif (!$e.QuietUninstallString) { $rest = "$rest /S" }
        Run-Setup $exe $rest.Trim() 180
      }
    } catch { Note "The uninstaller of $($e.DisplayName) was stopped: $_" }
  }
  for ($w = 0; $w -lt 60 -and ($entries | Where-Object { Test-Path -LiteralPath $_ }); $w++) { Start-Sleep 1 }
  $entries.Count -and !@($entries | Where-Object { Test-Path -LiteralPath $_ }).Count
}
# Where an app is: for everyone or only for this person, as its setup chose.
function Find-App($a) {
  foreach ($r in $env:ProgramFiles, "$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}) { if (Test-Path -LiteralPath "$r\$($a.at)\$($a.exe)") { $a.dir = "$r\$($a.at)"; return $true } }
  Note "Not tested, it is not where it was looked for: $($a.id)"; $false
}
function Close-In($dirs) { Get-Process | Where-Object { $p = $_.Path; $p -and ($dirs | Where-Object { $p.StartsWith("$_\", 'OrdinalIgnoreCase') }) } | Stop-Process -Force -ErrorAction SilentlyContinue }
# Starts a program like a person would and closes it again.
function Use($exe, $seconds = 12, $arguments = $null) {
  $was = @((Get-Process).Id)
  $opt = @{ FilePath = $exe; WorkingDirectory = (Split-Path $exe) }
  if ($arguments) { $opt.ArgumentList = $arguments }
  Start-Process @opt
  Start-Sleep $seconds
  $mine = @(Get-Process | Where-Object { $_.Id -notin $was -and $_.Path -and $_.Path -notlike "$env:windir\*" -and $_.Path -notlike '*\WindowsApps\Microsoft.Windows*' })
  $mine | ForEach-Object { try { $_.CloseMainWindow() | Out-Null } catch {} }
  Start-Sleep 3
  $mine | Where-Object { !$_.HasExited } | Stop-Process -Force -ErrorAction SilentlyContinue
  Close-In @(Split-Path $exe)
  $mine.Count
}
# Moves these items with the command line, compares, restores and compares again.
function Move-And-Back($file, $items, $name, $more = @()) {
  $prints = @{}; foreach ($f in $items) { $prints[$f.id] = Get-Print $f.target }
  $ids = @($items.id)
  $said = (& $cli remove $file @ids @more 2>&1) -join "`n"
  $said | Set-Content "$Out\$($name -replace '\W+', '-').txt"
  $stay = @($items | Where-Object { $null -ne (Get-Print $_.target) })
  Check "$name`: all $($items.Count) moved to Quarantine" ($items.Count -and !$stay.Count) "$(List $stay) $(($said -split "`n" | Where-Object { $_ -match '^Skipped' }) -join '; ')"
  if ($said -notmatch 'In quarantine as (\S+)') { return }
  if ($script:while_away) { & $script:while_away }
  $said = (& $cli restore $Matches[1] 2>&1) -join ' '
  $diff = @($items | Where-Object { (Get-Print $_.target) -cne $prints[$_.id] })
  foreach ($d in $diff | Select-Object -First 3) { $prints[$d.id] | Set-Content "$Out\diff-$($d.id)-before.txt"; Get-Print $d.target | Set-Content "$Out\diff-$($d.id)-after.txt" }
  Check "$name`: all came back the same" ($items.Count -and !$diff.Count) "$(List $diff) $($diff.Count ? $said : '')"
}
function Restart-Explorer { Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue; Start-Sleep 2; if (!(Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe } }
function Delete-By-Hand($dir) {
  Close-In @($dir)
  Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue
  for ($i = 0; $i -lt 6 -and (Test-Path -LiteralPath $dir); $i++) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue; Start-Sleep 1 }
  if (!(Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe }
  !(Test-Path -LiteralPath $dir)
}
function Open-Video($name) {
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch { Write-Host "resolution: $_" }
  (New-Object -ComObject Shell.Application).MinimizeAll()
  $rec = (Get-Content "$here\apps.json" -Raw | ConvertFrom-Json).recorder
  Get-Pinned $rec.url $rec.sha256 "$tmp\ffmpeg.zip"
  Expand-Archive "$tmp\ffmpeg.zip" "$tmp\ff" -Force
  Start-Caption
  Start-Recording (Get-ChildItem "$tmp\ff" -Recurse -Filter ffmpeg.exe)[0].FullName "$Out\$name.mp4"
}
function Press-Scan {
  Press 'Scan' -pick { param($a) $a | Sort-Object { $_.Current.BoundingRectangle.X } | Select-Object -Last 1 }
  Await 'Export report' 180 | Out-Null; Wait 1200
}
# A small window of Residue's setup, wherever its process is.
function Find-Window($title, $seconds = 30) {
  $c = New-Object System.Windows.Automation.PropertyCondition $AE::NameProperty, $title
  for ($i = 0; $i -lt $seconds * 4; $i++) {
    $w = $AE::RootElement.FindFirst($TS::Children, $c)
    if ($w) {
      $script:win = $w; $script:hwnd = [IntPtr]$w.Current.NativeWindowHandle
      [W]::SetWindowPos($hwnd, [IntPtr]::Zero, 60, 160, 0, 0, 0x0041) | Out-Null
      [W]::SetForegroundWindow($hwnd) | Out-Null
      Wait 1000; return
    }
    Wait 250
  }
  throw "no window '$title'"
}
function Has($pattern) { [bool](Names | Where-Object { $_ -match $pattern }) }

try {
  Write-Host "Testing $(& $cli --version), case $Case"
  . "$here\feature-$($Case -replace '-.*$', '').ps1"
} catch {
  Check 'The test ran to its end' $false "$_ at $($_.InvocationInfo.PositionMessage -replace '\s+', ' ')"
  try { Shot 'where-it-stopped' } catch {}
} finally {
  Stop-Recording
  if ($script:app -and !$app.HasExited) { Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue }
  $real = @($checks | Where-Object { $null -ne $_.ok }); $failed = @($real | Where-Object { !$_.ok })
  [ordered]@{ case = $Case; residue = "$(& $cli --version)"; passed = $real.Count - $failed.Count; failed = $failed.Count; checks = $checks } | ConvertTo-Json -Depth 5 | Set-Content "$Out\results.json"
  $md = @("## $Case`: $($real.Count - $failed.Count) passed, $($failed.Count) failed", '', '| | Check | Detail |', '|---|---|---|')
  $md += $checks | ForEach-Object { "| $($null -eq $_.ok ? 'note' : $_.ok ? 'pass' : '**FAIL**') | $($_.name -replace '\|', '\|') | $($_.detail -replace '\|', '\|' -replace "`n", ' ') |" }
  $md | Set-Content "$Out\results.md"
  if ($env:GITHUB_STEP_SUMMARY) { $md | Add-Content $env:GITHUB_STEP_SUMMARY }
}
if ($failed.Count) { Write-Host "::error::$Case`: $($failed.Count) checks failed"; exit 1 }
