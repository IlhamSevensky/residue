# The cloud test: real apps on a throwaway Windows machine, removed the way
# people remove them, then cleaned up with the real Residue app on video.
# See docs/cloud-tests.md. Never run this on a PC you care about.
param([string]$Dist = 'dist', [string]$Out = 'cloud-out', [ValidateSet('all', 'remove', 'uninstall', 'record')][string]$Part = 'all')
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This test installs and removes apps. It only runs on a GitHub runner.' }
$here = $PSScriptRoot
. "$here\lib.ps1"
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$shots = (New-Item -ItemType Directory -Force "$Out\shots").FullName
$tmp = (New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\cloud").FullName
$cli = (Resolve-Path "$Dist\residue-cli-staging.exe").Path
$gui = (Resolve-Path "$Dist\Residue-Staging-Portable.exe").Path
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
# Listed as something that is or may be a leftover, also when it can only be viewed.
function Shown($report) { @($report.findings | Where-Object { !$_.protected }) }
function Offered($report) { @($report.findings | Where-Object { !$_.protected -and !$_.view_only }) }
function Belongs($f, $app) { "$($f.app_guess) $(Show-Target $f.target)" -match $app.match }
function List($items) { ($items | Where-Object { $_ } | ForEach-Object { "$($_.class): $(Show-Target $_.target)" }) -join '; ' }
function Entry($app) { @(Get-Entries | Where-Object { $_.DisplayName -match $app.entry }) }
function Await-Gone($app) { for ($i = 0; $i -lt 120 -and (Entry $app).Count; $i++) { Start-Sleep -Milliseconds 500 }; !(Entry $app).Count }
function Uninstall($app, $entry) {
  if ($entry.PSChildName -match '^\{[0-9A-F-]{36}\}$') { Run-Setup msiexec.exe "/x $($entry.PSChildName) /qn /norestart" }
  else {
    $exe = $entry.UninstallString -match '^"([^"]+)"' ? $Matches[1] : $entry.UninstallString
    Run-Setup $exe $app.silent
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
  function Install($a) {
    $file = "$tmp\$(Split-Path $a.url -Leaf)"
    if (!(Test-Path $file)) { Get-Pinned $a.url $a.sha256 $file }
    if ($a.args -eq 'msi') { Run-Setup msiexec.exe "/i `"$file`" /qn /norestart" } else { Run-Setup $file $a.args }
  }
  # The machine's own copies came from Chocolatey, which still lists them; Residue takes
  # that for an installed app.
  foreach ($d in Get-ChildItem "$env:ProgramData\chocolatey\lib" -Directory -ErrorAction SilentlyContinue | Where-Object { $n = $_.Name; $apps | Where-Object { $n -match $_.match } }) { Note "Chocolatey's record of $($d.Name) was removed first"; Remove-Item $d.FullName -Recurse -Force }
  $before = Get-DataFolders
  $classes0 = Class-Keys
  foreach ($a in $apps) {
    Install $a
    Check "Installed $($a.name) $($a.version) ($($a.installer))" ((Entry $a).Count -and (Test-Path "$($a.folder)\$($a.run)")) ((Entry $a).DisplayName -join ', ')
  }
  # Start each app once, like a person would, so it writes its own settings.
  function Use-Once($a) {
    $opt = @{ FilePath = "$($a.folder)\$($a.run)"; PassThru = $true }
    if ($a.run_args) { $opt.ArgumentList = $a.run_args }
    $p = Start-Process @opt
    Start-Sleep 5
    $p.Refresh(); $p.CloseMainWindow() | Out-Null
    if (!$p.WaitForExit(4000)) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
  }
  foreach ($a in $apps) { Use-Once $a }
  $keepData = @("$env:APPDATA\Notepad++", 'C:\Program Files\Notepad++')
  $gone = @($apps | Where-Object leave -ne 'keep'); $keep = @($apps | Where-Object leave -eq 'keep')
  Expand-Archive -Path $(Get-Pinned $conf.recorder.url $conf.recorder.sha256 "$tmp\ffmpeg.zip"; "$tmp\ffmpeg.zip") -DestinationPath "$tmp\ff"
  $ffmpeg = (Get-ChildItem "$tmp\ff" -Recurse -Filter ffmpeg.exe)[0].FullName
  function Open-Screen {
    try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch { Write-Host "resolution: $_" }
    (New-Object -ComObject Shell.Application).MinimizeAll()
    if (!$script:capForm) { Start-Caption }
    Start-App $gui
  }

  if ($Part -in 'all', 'remove') { . "$here\part-remove.ps1" }
  if ($Part -eq 'all') { foreach ($a in $gone) { Install $a; Use-Once $a } }
  if ($Part -in 'all', 'uninstall') { . "$here\part-uninstall.ps1"; Stop-Recording; Stop-Process -Id $app.Id -Force; $script:app = $null; Wait 500 }
  if ($Part -in 'all', 'record') { . "$here\part-record.ps1" }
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
