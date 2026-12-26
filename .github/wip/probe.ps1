$ErrorActionPreference = 'Continue'
$p = "$PWD\target\release\examples\trace_probe.exe"
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
Set-Location .github/wip/installers
Copy-Item $p app.exe
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /Q harbor.iss; "iscc $LASTEXITCODE"
& "$env:WIX\bin\candle.exe" -nologo -arch x64 vale.wxs; & "$env:WIX\bin\light.exe" -nologo -sval vale.wixobj; "wix $LASTEXITCODE"
Get-ChildItem . -Recurse -File | Select-Object -Expand Name
"##[group]INNO all users"
& $p all $sid out\harbor-1.0.exe /VERYSILENT /ALLUSERS /SUPPRESSMSGBOXES 2>&1 | Out-String -Width 4000
"##[endgroup]"
"##[group]MSI"
& $p all $sid msiexec.exe /i "$PWD\vale.msi" /qn 2>&1 | Out-String -Width 4000
"##[endgroup]"
"##[group]MSI again, service already running (remove, install without opens)"
& $p noopens $sid cmd.exe /c "msiexec /x `"$PWD\vale.msi`" /qn & msiexec /i `"$PWD\vale.msi`" /qn" 2>&1 | Out-String -Width 4000
"##[endgroup]"
"##[group]LOAD"
$w = "$env:TEMP\ResidueTestLoad"
foreach ($i in 1..3) {
  "plain:   $(& $p work $w 5000)"
  foreach ($m in 'all','noopens','values') { "${m}: $((& $p $m $sid $p work $w 5000 2>$null | Select-String 'WORK|TOOK|KINDS') -join ' | ')" }
}
"idle 10 s: $((& $p all $sid powershell -NoProfile -Command 'Start-Sleep 10' 2>$null | Select-String 'TOOK|KINDS') -join ' | ')"
"##[endgroup]"
"##[group]WATCHER (ReadDirectoryChangesW)"
foreach ($size in 8192, 65536) {
  $fw = New-Object IO.FileSystemWatcher 'C:\'; $fw.IncludeSubdirectories = $true; $fw.InternalBufferSize = $size
  $null = Register-ObjectEvent $fw Created -SourceIdentifier c; $null = Register-ObjectEvent $fw Error -SourceIdentifier e
  $fw.EnableRaisingEvents = $true
  & $p work $w 5000; Start-Sleep 3
  $all = Get-Event
  $made = ($all | Where-Object { $_.SourceIdentifier -eq 'c' -and $_.SourceEventArgs.FullPath -like '*ResidueTestLoad*' }).Count
  $err = ($all | Where-Object SourceIdentifier -eq 'e').Count
  "buffer ${size}: saw $made of 5101 new files and folders, overflows $err"
  $fw.Dispose(); Get-Event | Remove-Event; Unregister-Event c; Unregister-Event e
}
"##[endgroup]"
"##[group]USN journal"
fsutil usn queryjournal C:
$next = ((fsutil usn queryjournal C: | Select-String 'Next Usn') -split ':')[1].Trim().Split(' ')[0]
& $p work $w 5000
$t = Measure-Command { $csv = fsutil usn readjournal C: startusn=$next csv }
"usn: $($csv.Count) lines in $([int]$t.TotalMilliseconds) ms, new files f*.dat: $(($csv | Select-String 'File create' | Select-String 'f\d+\.dat').Count)"
$csv | Select-Object -First 12
"##[endgroup]"
"##[group]LISTING times"
$roots = $env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramData, $env:APPDATA, $env:LOCALAPPDATA
$t = Measure-Command { $a = $roots | ForEach-Object { [IO.Directory]::GetFileSystemEntries($_) } }; "depth 1: $($a.Count) in $([int]$t.TotalMilliseconds) ms"
$t = Measure-Command { $b = foreach ($d in $a) { try { [IO.Directory]::GetFileSystemEntries($d) } catch {} } }; "depth 2: $($b.Count) in $([int]$t.TotalMilliseconds) ms"
$o = [IO.EnumerationOptions]@{ RecurseSubdirectories = $true; IgnoreInaccessible = $true; AttributesToSkip = 'ReparsePoint' }
$t = Measure-Command { $n = 0; foreach ($r in $roots) { foreach ($x in [IO.Directory]::EnumerateFileSystemEntries($r, '*', $o)) { $n++ } } }; "everything: $n in $([int]$t.TotalMilliseconds) ms"
"##[endgroup]"
"##[group]STANDARD USER"
$pw = ConvertTo-SecureString "Rt!$([guid]::NewGuid())" -AsPlainText -Force
New-LocalUser residuetest -Password $pw | Out-Null; Add-LocalGroupMember -SID S-1-5-32-545 -Member residuetest -ErrorAction SilentlyContinue
New-Item C:\rt -ItemType Directory -Force | Out-Null; icacls C:\rt /grant 'Everyone:(OI)(CI)F' | Out-Null
Copy-Item $p C:\rt\probe.exe
$cred = New-Object pscredential "$env:COMPUTERNAME\residuetest", $pw
Start-Process C:\rt\probe.exe -ArgumentList 'all', $sid -Credential $cred -WorkingDirectory C:\rt -RedirectStandardOutput C:\rt\o.txt -RedirectStandardError C:\rt\e.txt -Wait; Get-Content C:\rt\o.txt, C:\rt\e.txt
Start-Process fsutil -ArgumentList 'usn','queryjournal','C:' -Credential $cred -WorkingDirectory C:\rt -RedirectStandardOutput C:\rt\o.txt -Wait; Get-Content C:\rt\o.txt
Start-Process fsutil -ArgumentList 'usn','readjournal','C:' -Credential $cred -WorkingDirectory C:\rt -RedirectStandardOutput C:\rt\o.txt -Wait; Get-Content C:\rt\o.txt -TotalCount 3
"##[endgroup]"
"##[group]Session left behind after a kill"
$x = Start-Process $p -ArgumentList 'all', $sid, 'powershell', '-Command', '"Start-Sleep 30"' -PassThru; Start-Sleep 4; Stop-Process -Id $x.Id -Force; Start-Sleep 1
logman query -ets | Select-String Residue
& $p noopens $sid cmd /c ver 2>$null | Select-String STARTED
"after: $(logman query -ets | Select-String Residue)"
"##[endgroup]"
exit 0
