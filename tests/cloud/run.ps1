# The cloud test: real apps on a throwaway Windows machine, removed the way
# people remove them, then cleaned up with the real Residue app on video.
# See docs/cloud-tests.md. Never run this on a PC you care about.
param([string]$Dist = 'dist', [string]$Out = 'cloud-out')
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This test installs and removes apps. It only runs on a GitHub runner.' }
$here = $PSScriptRoot
. "$here\lib.ps1"
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$shots = (New-Item -ItemType Directory -Force "$Out\shots").FullName
$tmp = (New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\cloud").FullName
$cli = (Resolve-Path "$Dist\residue-cli-staging.exe").Path
$gui = (Resolve-Path "$Dist\residue-staging.exe").Path
$conf = Get-Content "$here\apps.json" -Raw | ConvertFrom-Json
$apps = $conf.apps
$data = "$env:LOCALAPPDATA\Residue Staging"
$version = & $cli --version
Write-Host "Testing $version on $((Get-CimInstance Win32_OperatingSystem).Caption)"

function Scan($name) {
  $t = Get-Date
  & $cli scan --out "$Out\$name.json" | Out-Null
  if ($LASTEXITCODE) { throw "the scan '$name' failed" }
  Write-Host ("scan '{0}' took {1:N1} s" -f $name, ((Get-Date) - $t).TotalSeconds)
  Read-Report "$Out\$name.json"
}
function Offered($report) { @($report.findings | Where-Object { !$_.protected }) }
function Belongs($f, $app) { "$($f.app_guess) $(Show-Target $f.target)" -match $app.match }
function List($items) { ($items | Where-Object { $_ } | ForEach-Object { "$($_.class): $(Show-Target $_.target)" }) -join '; ' }
function Entry($app) { @(Get-Entries | Where-Object { $_.DisplayName -match $app.entry }) }
function Await-Gone($app) { for ($i = 0; $i -lt 120 -and (Entry $app).Count; $i++) { Start-Sleep -Milliseconds 500 }; !(Entry $app).Count }
function Uninstall($app, $entry) {
  if ($entry.PSChildName -match '^\{[0-9A-F-]{36}\}$') { Start-Process msiexec.exe "/x $($entry.PSChildName) /qn /norestart" -Wait }
  else {
    $exe = $entry.UninstallString -match '^"([^"]+)"' ? $Matches[1] : $entry.UninstallString
    Start-Process $exe $app.silent -Wait
  }
}

try {
  # ---- 1. Personal files and real apps ---------------------------------------
  $personal = [ordered]@{}
  foreach ($p in 'Documents\Thesis\chapter 1.txt', 'Documents\VLC notes.txt', 'Pictures\Holiday\beach.jpg', 'Downloads\invoice.pdf', 'Desktop\to do.txt', 'Videos\KeePassXC tutorial.mp4') {
    $f = "$env:USERPROFILE\$p"
    New-Item -ItemType Directory -Force (Split-Path $f) | Out-Null
    Set-Content -LiteralPath $f "A made-up personal file: $p"
    $personal[$f] = (Get-FileHash -LiteralPath $f).Hash
  }
  function Personal-Safe { @($personal.Keys | Where-Object { !(Test-Path -LiteralPath $_) -or (Get-FileHash -LiteralPath $_).Hash -ne $personal[$_] }).Count -eq 0 }
  $home_dirs = 'Documents', 'Pictures', 'Downloads', 'Desktop', 'Videos', 'Music', 'Saved Games' | ForEach-Object { "$env:USERPROFILE\$_\" }
  function Touches-Personal($report) {
    @(Offered $report | Where-Object { $_.target.kind -in 'folder', 'file' } | Where-Object { $p = "$($_.target.path)\"; $home_dirs | Where-Object { $p.StartsWith($_, 'OrdinalIgnoreCase') -or $_.StartsWith($p, 'OrdinalIgnoreCase') } })
  }

  foreach ($a in $apps) {
    foreach ($e in Entry $a) { Note "This machine came with $($e.DisplayName); it was removed first"; Uninstall $a $e; Await-Gone $a | Out-Null }
    if (Test-Path $a.folder) { Remove-Item $a.folder -Recurse -Force }
  }
  $before = Get-DataFolders
  foreach ($a in $apps) {
    $file = "$tmp\$(Split-Path $a.url -Leaf)"
    Get-Pinned $a.url $a.sha256 $file
    if ($a.args -eq 'msi') { Start-Process msiexec.exe "/i `"$file`" /qn /norestart" -Wait } else { Start-Process $file $a.args -Wait }
    Check "Installed $($a.name) $($a.version) ($($a.installer))" ((Entry $a).Count -and (Test-Path "$($a.folder)\$($a.run)")) ((Entry $a).DisplayName -join ', ')
  }
  # Start each app once, like a person would, so it writes its own settings.
  foreach ($a in $apps) {
    $opt = @{ FilePath = "$($a.folder)\$($a.run)"; PassThru = $true }
    if ($a.run_args) { $opt.ArgumentList = $a.run_args }
    $p = Start-Process @opt
    Start-Sleep 5
    $p.Refresh(); $p.CloseMainWindow() | Out-Null
    if (!$p.WaitForExit(4000)) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
  }
  Get-Process explorer -ErrorAction SilentlyContinue | Out-Null
  $made = @(Get-DataFolders | Where-Object { $_ -notin $before })
  Write-Host "New folders while installing and first use:`n  $($made -join "`n  ")"

  # ---- 2. Everything installed: nothing of these apps may be offered ----------
  $r = Scan 'scan-1-installed'
  foreach ($a in $apps) {
    $bad = @(Offered $r | Where-Object { Belongs $_ $a })
    Check "While installed, nothing of $($a.name) is offered" (!$bad.Count) (List $bad)
  }
  Check 'No personal folder is offered (all installed)' (!(Touches-Personal $r).Count) (List (Touches-Personal $r))

  # ---- 3. Remove four of the five ---------------------------------------------
  foreach ($a in $apps | Where-Object leave -eq 'uninstall') {
    Uninstall $a (Entry $a)[0]
    Check "$($a.name) was uninstalled with its own uninstaller" (Await-Gone $a)
  }
  foreach ($a in $apps | Where-Object { $_.leave -like 'delete*' }) {
    # Its Explorer add-on keeps the folder busy, as on a real PC.
    try { Remove-Item $a.folder -Recurse -Force } catch {
      Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue; Start-Sleep 2
      Remove-Item $a.folder -Recurse -Force
      if (!(Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe }
    }
    Check "$($a.name)'s program folder was deleted by hand" (!(Test-Path $a.folder) -and (Entry $a).Count)
  }
  Start-Sleep 3
  $left = @($made | Where-Object { Test-Path $_ })
  Write-Host "Folders still there after that:`n  $($left -join "`n  ")"

  # ---- 4. Scan: with and without Residue having seen the apps before ----------
  $gone = @($apps | Where-Object leave -ne 'keep'); $keep = @($apps | Where-Object leave -eq 'keep')
  Copy-Item "$data\history.json" "$tmp\history.json"
  Remove-Item "$data\history.json"
  $first = Scan 'scan-2-removed-first-scan'
  Copy-Item "$tmp\history.json" "$data\history.json"
  $r = Scan 'scan-3-removed'
  Copy-Item "$tmp\history.json" "$data\history.json"
  foreach ($set in @(@('first scan ever', $first), @('scanned before', $r))) {
    foreach ($a in $gone) {
      $mine = @(Offered $set[1] | Where-Object { Belongs $_ $a })
      $dirs = @($left | Where-Object { $_ -match $a.match })
      $missed = @($dirs | Where-Object { $d = $_; !($mine | Where-Object { $_.target.path -eq $d }) })
      Check "$($a.name): every folder it left is found ($($set[0]))" (!$missed.Count) $($missed.Count ? "missed: $($missed -join ', ')" : (List $mine))
    }
    foreach ($a in $keep) {
      $bad = @(Offered $set[1] | Where-Object { Belongs $_ $a })
      Check "$($a.name), still installed, is not offered ($($set[0]))" (!$bad.Count) (List $bad)
    }
    Check "No personal folder is offered ($($set[0]))" (!(Touches-Personal $set[1]).Count) (List (Touches-Personal $set[1]))
  }
  $alive = @(Get-Entries | Where-Object { $_.InstallLocation -and $_.InstallLocation.Trim('" \').Length -gt 3 } | ForEach-Object { $_.InstallLocation.Trim('" ').TrimEnd('\') } | Where-Object { Test-Path $_ })
  $bad = @(Offered $r | Where-Object { $_.target.kind -eq 'folder' } | Where-Object { $p = $_.target.path; $alive | Where-Object { "$_\".StartsWith("$p\", 'OrdinalIgnoreCase') } })
  Check "No folder with any installed app inside is offered ($($alive.Count) apps checked)" (!$bad.Count) (List $bad)

  foreach ($k in (Get-ChildItem HKCU:\Software).PSChildName) {
    if ($gone | Where-Object { $k -match $_.match }) {
      if (!(Offered $r | Where-Object { $_.target.key -eq "Software\$k" })) { Note "Not offered yet: the settings key HKCU\Software\$k of a removed app" }
    }
  }
  $mine = @(Offered $r | Where-Object { $f = $_; $gone | Where-Object { Belongs $f $_ } })
  $others = @(Offered $r | Where-Object { $_ -notin $mine })
  Note "Also offered, from the machine itself: $(List $others)"

  # Settings keys can only be looked at, and protected items never go.
  foreach ($f in @($mine | Where-Object { $_.target.kind -eq 'reg_key' -and $_.target.hive -eq 'HKCU' -and $_.class -eq 'weak' })[0], @($r.findings | Where-Object protected)[0]) {
    if (!$f) { continue }
    $p = Get-Print $f.target
    if (!$p) { continue }
    & $cli remove "$Out\scan-3-removed.json" $f.id 2>&1 | Out-Null
    Check "Refused to remove $(Show-Target $f.target) ($($f.protected ? 'protected' : 'settings, view only'))" ($LASTEXITCODE -ne 0 -and (Get-Print $f.target) -eq $p)
  }

  # What must come back, taken before anything is touched.
  $prints = @{}
  # Only what this test may move: the apps' items and the machine's preselected ones.
  foreach ($f in Offered $r | Where-Object { $_.class -eq 'proof' -or $_ -in $mine }) { $prints[(Show-Target $f.target)] = Get-Print $f.target }
  Write-Host "Recorded how $($prints.Count) items look now"
  $folders = @($mine | Where-Object { $_.target.kind -eq 'folder' })
  $keepData = @("$env:APPDATA\Notepad++", 'C:\Program Files\Notepad++')
  $keepPrints = $keepData | ForEach-Object { (Get-FolderPrint $_) -join "`n" }

  # An app that came back after the scan: the old report must not remove its data.
  $back = $apps | Where-Object id -eq 'keepassxc'
  $f = @($folders | Where-Object { Belongs $_ $back })[0]
  Start-Process msiexec.exe "/i `"$tmp\$(Split-Path $back.url -Leaf)`" /qn /norestart" -Wait
  $said = & $cli remove "$Out\scan-3-removed.json" $f.id 2>&1
  Check "$($back.name) was installed again after the scan: its folder is refused" ($LASTEXITCODE -ne 0 -and (Get-Print $f.target) -eq $prints[(Show-Target $f.target)]) ($said -match 'Skipped|refused|removed' -join '; ')
  Uninstall $back (Entry $back)[0]; Await-Gone $back | Out-Null
  Copy-Item "$tmp\history.json" "$data\history.json"

  # ---- 5. The real app, on video ----------------------------------------------
  Expand-Archive -Path $(Get-Pinned $conf.recorder.url $conf.recorder.sha256 "$tmp\ffmpeg.zip"; "$tmp\ffmpeg.zip") -DestinationPath "$tmp\ff"
  $ffmpeg = (Get-ChildItem "$tmp\ff" -Recurse -Filter ffmpeg.exe)[0].FullName
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch { Write-Host "resolution: $_" }
  (New-Object -ComObject Shell.Application).MinimizeAll()
  Start-Caption
  Start-App $gui
  . "$here\video-remove.ps1"

  # ---- 6. What is still there afterwards ---------------------------------------
  $r = Scan 'scan-4-cleaned'
  $still = @(Offered $r | Where-Object { $f = $_; $gone | Where-Object { Belongs $f $_ } })
  Check 'After cleaning, only settings keys of the removed apps are still listed' (!@($still | Where-Object { $_.target.kind -ne 'reg_key' -or $_.class -ne 'weak' }).Count) (List $still)
  foreach ($d in Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu\Programs", "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Directory) {
    if (!(Get-ChildItem $d -Recurse -File -Force) -and ($gone | Where-Object { $d.Name -match $_.match })) { Note "An empty Start menu folder is left: $($d.FullName)" }
  }
} catch {
  Check 'The test ran to its end' $false "$_ at $($_.InvocationInfo.PositionMessage -replace '\s+', ' ')"
  try { Shot 'where-it-stopped' } catch {}
} finally {
  Stop-Recording
  if ($script:app -and !$app.HasExited) { Stop-Process -Id $app.Id -Force }
  elseif ($script:app) { Check 'The app stayed open' $false "it ended with code $($app.ExitCode)" }
  $real = @($checks | Where-Object { $null -ne $_.ok })
  $failed = @($real | Where-Object { !$_.ok })
  [ordered]@{ version = "$version"; passed = $real.Count - $failed.Count; failed = $failed.Count; checks = $checks } | ConvertTo-Json -Depth 5 | Set-Content "$Out\results.json"
  $md = @("## Cloud test of $version", '', "$($real.Count - $failed.Count) passed, $($failed.Count) failed", '', '| | Check | Detail |', '|---|---|---|')
  $md += $checks | ForEach-Object { "| $($null -eq $_.ok ? 'note' : $_.ok ? 'pass' : '**FAIL**') | $($_.name -replace '\|', '\|') | $($_.detail -replace '\|', '\|' -replace "`n", ' ') |" }
  $md | Set-Content "$Out\results.md"
  if ($env:GITHUB_STEP_SUMMARY) { $md | Add-Content $env:GITHUB_STEP_SUMMARY }
}
if ($failed.Count) { Write-Host "::error::$($failed.Count) checks failed"; exit 1 }
