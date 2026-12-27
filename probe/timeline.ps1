# Writes down everything one installation does, with times, to work out afterwards what
# a listener that starts late would miss. Throwaway machines only.
param([Parameter(Mandatory)][string]$App, [string]$Exe = 'dist\probe.exe', [string]$Out = 'out')
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Only on a GitHub runner.' }
$Exe = (Resolve-Path $Exe).Path
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
. "$PSScriptRoot\..\tests\cloud\lib.ps1"
$marks = "$Out\marks.txt"
function Mark($what) { "$([DateTime]::UtcNow.ToFileTimeUtc())`t$what" | Tee-Object -Append $marks }
$id, $how = $App -split '\+'
$a = (Get-Content "$PSScriptRoot\..\tests\cloud\popular.json" -Raw | ConvertFrom-Json).apps | Where-Object id -eq $id
function Get-Setup {
  $dir = (New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\get").FullName
  $opt = @('download', '--id', $a.winget, '-e', '--source', 'winget', '-d', $dir, '--disable-interactivity')
  if ($a.scope) { $opt += '--scope', $a.scope }
  if ($a.type) { $opt += '--installer-type', $a.type }
  if ($a.licence) { $opt += '--accept-package-agreements' }
  if ($how -match '^old=(.+)$') { $opt += '--version', $Matches[1] }
  foreach ($try in 1..3) {
    $said = winget @opt 2>&1; $code = $LASTEXITCODE
    $yaml = @(Get-ChildItem $dir -Filter *.yaml)[0]
    if (!$code -and $yaml) { break }
    Start-Sleep 10; winget source update --name winget --disable-interactivity | Out-Null
  }
  if ($code -or !$yaml) { throw "winget could not get $($a.name): $(($said | Select-Object -Last 4) -join ' ')" }
  $text = Get-Content $yaml.FullName -Raw
  $read = { param($n) if ($text -match "(?m)^\s*(?:- )?$n\s*:\s*(.+?)\s*$") { $Matches[1].Trim("'", '"') } }
  $type = & $read 'NestedInstallerType'; if (!$type) { $type = & $read 'InstallerType' }
  $silent = & $read 'Silent'
  if (!$silent) { $silent = switch ($type) { 'inno' { '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-' } 'nullsoft' { '/S' } 'burn' { '/quiet /norestart' } { $_ -in 'msi', 'wix' } { '/qn /norestart' } } }
  $file = @(Get-ChildItem $dir -File | Where-Object Extension -in '.exe', '.msi', '.msix', '.msixbundle', '.appx', '.appxbundle')[0]
  $to = "$env:USERPROFILE\Downloads"; New-Item -ItemType Directory -Force $to | Out-Null
  @{ file = (Move-Item $file.FullName $to -Force -PassThru).FullName; type = $type; version = (& $read 'PackageVersion'); args = "$silent $(& $read 'Custom')".Trim(); more = @(Get-ChildItem "$dir\Dependencies" -File -ErrorAction SilentlyContinue | ForEach-Object FullName) }
}
function Entries { Get-Entries | ForEach-Object { "$($_.PSPath -replace '^.*::', '')`t$($_.DisplayName)`t$($_.DisplayVersion)" } }
if ($id -ne 'everyday') { $setup = Get-Setup; Write-Host "Setup: $(Split-Path $setup.file -Leaf), $($setup.type), $($setup.version), '$($setup.args)'"; "$($setup.type)`t$(Split-Path $setup.file -Leaf)`t$($setup.version)`t$((Get-Item $setup.file).Length)" | Set-Content "$Out\setup.txt" }
# Some apps come with the machine; the setup would only repair them.
foreach ($e in Get-Entries | Where-Object { $a -and $_.DisplayName -match $a.main }) {
  Write-Host "came with the machine: $($e.DisplayName)"
  if ($e.PSChildName -match '^\{[0-9A-F-]{36}\}$') { Run-Setup msiexec.exe "/x $($e.PSChildName) /qn /norestart" }
  else { $u = $e.UninstallString -match '^"([^"]+)"' ? $Matches[1] : $e.UninstallString; Run-Setup $u '/S' }
  Start-Sleep 8
}
Entries | Sort-Object | Set-Content "$Out\before.txt"
$stop = "$env:RUNNER_TEMP\stop-timeline"
$p = Start-Process $Exe "timeline full $sid `"$Out\timeline.tsv`" `"$stop`"" -PassThru -NoNewWindow
$null = $p.Handle
Start-Sleep 6
if ($id -eq 'everyday') {
  # Things people do that are not installations.
  Mark 'browser'; $e = Start-Process msedge.exe 'about:blank' -PassThru; Start-Sleep 25
  Mark 'windows apps'; Start-Process notepad.exe; Start-Process explorer.exe 'C:\Program Files'; Start-Sleep 10
  Mark 'git'; git clone -q --depth 1 https://github.com/IlhamSevensky/residue "$env:RUNNER_TEMP\copy"
  Mark 'compiler'; cargo build --release --manifest-path probe\Cargo.toml --target-dir "$env:RUNNER_TEMP\again" 2>&1 | Select-Object -Last 1
  Mark 'archive'; Compress-Archive "$env:RUNNER_TEMP\copy" "$env:RUNNER_TEMP\copy.zip"; Expand-Archive "$env:RUNNER_TEMP\copy.zip" "$env:LOCALAPPDATA\Zephyr portable"
  Mark 'portable app'; Copy-Item $Exe "$env:LOCALAPPDATA\Zephyr portable\zephyr.exe"; & "$env:LOCALAPPDATA\Zephyr portable\zephyr.exe" work "$env:LOCALAPPDATA\Zephyr portable" | Out-Null
  Mark 'dotnet'; dotnet new console -o "$env:RUNNER_TEMP\hello" | Out-Null; dotnet build "$env:RUNNER_TEMP\hello" | Select-Object -Last 2
  Mark 'rest'; Start-Sleep 60
} else {
  Mark 'setup starts'
  try {
    if ($how -eq 'winget') { winget install --id $a.winget -e --source winget --disable-interactivity --silent | Select-Object -Last 2 }
    elseif ($setup.file -match '\.(msix|appx)(bundle)?$') { if ($setup.more) { Add-AppxPackage -Path $setup.file -DependencyPath $setup.more } else { Add-AppxPackage -Path $setup.file } }
    elseif ($setup.file -match '\.msi$') { Run-Setup msiexec.exe "/i `"$($setup.file)`" $($setup.args)" 600 }
    else { Run-Setup $setup.file $setup.args 600 }
  } catch { Mark "problem: $_" }
  Mark 'setup ended'
  Start-Sleep 25
  Entries | Sort-Object | Set-Content "$Out\after.txt"
  $prog = @($a.run | ForEach-Object { Get-Item ([Environment]::ExpandEnvironmentVariables($_)) -ErrorAction SilentlyContinue })[0]
  if ($prog) { Mark "opened $($prog.Name)"; Start-Process $prog.FullName; Start-Sleep ($how -match 'old' ? 240 : 45) }
  Entries | Sort-Object | Set-Content "$Out\later.txt"
}
Mark 'end'
New-Item $stop -Force | Out-Null
if (!$p.WaitForExit(60000)) { throw 'the listener did not end' }
"{0:N1} MB" -f ((Get-Item "$Out\timeline.tsv").Length / 1MB)
Get-Content "$Out\timeline.tsv" -Tail 1

# The log is where the results are read from.
$zip = "$env:RUNNER_TEMP\out.zip"
Compress-Archive "$Out\*" $zip -CompressionLevel Optimal
$b = [Convert]::ToBase64String([IO.File]::ReadAllBytes($zip))
for ($i = 0; $i -lt $b.Length; $i += 4000) { "DATA:" + $b.Substring($i, [Math]::Min(4000, $b.Length - $i)) }
