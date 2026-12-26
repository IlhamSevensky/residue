# The third part: record installations of real apps, compare each record with what is
# really new, and see that a later scan knows the folders. Loaded by run.ps1.
foreach ($a in $gone) {
  foreach ($e in Entry $a) { Uninstall $a $e; Await-Gone $a | Out-Null }
  Get-DataFolders | Where-Object { $_ -match $a.match } | ForEach-Object { Remove-Item -LiteralPath $_ -Recurse -Force -ErrorAction SilentlyContinue }
}
# Only the recording may tell the scan later whose the folders were.
Remove-Item "$data\history.json" -ErrorAction SilentlyContinue

function Read-Record($a) {
  @(Get-ChildItem "$data\apps\*.json" -ErrorAction SilentlyContinue | ForEach-Object { Read-Report $_.FullName } |
    Where-Object { $_.app.name -match $a.match -and @($_.installs).Count -and $_.state -eq 'installed' })[0]
}
function Compare-Record($a, $before) {
  $new = @(Get-DataFolders | Where-Object { $_ -notin $before -and $_ -match $a.match })
  $rec = Read-Record $a
  Check "$($a.name): its installation was recorded" ([bool]$rec) $($rec ? "$($rec.items.Count) items, $(@($rec.unconfirmed).Count) not confirmed" : '')
  if (!$rec) { return }
  $rec | ConvertTo-Json -Depth 20 | Set-Content "$Out\record-$($a.id).json"
  $paths = @($rec.items | Where-Object { $_.target.path } | ForEach-Object { $_.target.path })
  $missed = @($new | Where-Object { $d = $_; !($paths | Where-Object { "$_\".StartsWith("$d\", 'OrdinalIgnoreCase') }) })
  Check "$($a.name): every new folder is in its record" ($new.Count -and !$missed.Count) $($missed.Count ? "missed: $($missed -join '; ')" : ($new -join '; '))
  $key = (Entry $a)[0].PSChildName
  Check "$($a.name): its line in Installed apps is in its record" ([bool]($rec.items | Where-Object { $_.target.key -like "*\Uninstall\$key" }))
  $others = @($rec.items | Where-Object { "$(Show-Target $_.target)" -notmatch $a.match })
  Check "$($a.name): nothing of the other apps is in its record" (!@($others | Where-Object { $t = Show-Target $_.target; $apps | Where-Object { $_.id -ne $a.id -and $t -match $_.match } }).Count)
  if ($others.Count) { Note "$($a.name): also recorded: $(($others | Select-Object -First 25 | ForEach-Object { Show-Target $_.target }) -join '; ')" }
}

# ---- 7-Zip, in the real app -----------------------------------------------------
$a = $apps | Where-Object id -eq '7zip'
Open-Screen
Start-Recording $ffmpeg "$Out\residue-record-an-installation.mp4"
$script:quiet = @((Get-Process).Id)
Say 'Record an installation' 'Residue writes down what an installer adds, so nothing has to be guessed later.' 3000
$before = Get-DataFolders
Press-Fixed 'Record'
Wait 1200; Shot 'r-1-start'
Press 'Record' -pick { param($e) $e | Sort-Object { $_.Current.BoundingRectangle.X } | Select-Object -Last 1 }
Await 'Choose setup file' | Out-Null
Wait 1200
Press-Fixed 'Choose setup file'
Wait 3000
[System.Windows.Forms.SendKeys]::SendWait("$tmp\$(Split-Path $a.url -Leaf)"); Wait 700
[System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
Await 'Finish recording' 60 | Out-Null
Say 'The setup runs as usual' '7-Zip asks its own questions. Residue only listens.' 300
$asked = @(Answer-Windows { [bool]@(All 'Setup has finished').Count })
Wait 800; Shot 'r-2-finished'
Say 'First start' 'The app is opened once, so what it creates on first use is recorded too.' 300
Use-Once $a
[W]::SetForegroundWindow($hwnd) | Out-Null
Press-Fixed 'Finish recording'
Await 'View items' 90 | Out-Null
Wait 1500; Shot 'r-3-saved'
Press-Fixed 'View items'
Wait 2500; Shot 'r-4-items'
Compare-Record $a $before
Press-Fixed 'Close'
$bad = @($checks | Where-Object { $_.ok -eq $false }).Count
Say 'Done' "The record was compared with what is really new on this PC. $(@($checks | Where-Object ok).Count) checks passed, $bad failed." 3500
Stop-Recording
Stop-Process -Id $app.Id -Force; $script:app = $null; Wait 500

# ---- The others, from the command line --------------------------------------------
foreach ($a in $gone | Where-Object id -ne '7zip') {
  $before = Get-DataFolders
  $silent = $a.args -eq 'msi' ? '/qn /norestart' : $a.args
  & $cli record "$tmp\$(Split-Path $a.url -Leaf)" --args $silent --until-done | Set-Content "$Out\record-$($a.id).txt"
  Check "$($a.name) was installed while Residue recorded ($($a.installer))" ($LASTEXITCODE -eq 0 -and @(Entry $a).Count)
  Compare-Record $a $before
}

# ---- Gone again: does a scan know whose the folders were? ---------------------------
foreach ($a in $gone) { Use-Once $a; Uninstall $a (Entry $a)[0]; Await-Gone $a | Out-Null }
Start-Sleep 3
$r = Scan 'scan-5-recorded-then-removed'
foreach ($a in $gone) {
  $dirs = @(Get-DataFolders | Where-Object { $_ -match $a.match })
  $found = @(Offered $r | Where-Object { $_.target.path -in $dirs })
  Check "$($a.name), removed after its recording: every folder it left is found" ($found.Count -eq $dirs.Count) (List $found)
  $rec = @(Get-ChildItem "$Out\record-$($a.id).json" -ErrorAction SilentlyContinue | ForEach-Object { Read-Report $_.FullName })[0]
  $sure = @($found | Where-Object { $_.target.path -in @($rec.items.target.path) })
  Check "$($a.name): the folders on its record are at least likely leftovers" (!@($sure | Where-Object class -eq 'weak').Count) (List $sure)
}
$bad = @(Offered $r | Where-Object { Belongs $_ $keep[0] })
Check 'Notepad++ is not offered after the recordings' (!$bad.Count) (List $bad)
