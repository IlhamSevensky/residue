# Every kind of thing that Residue can move: the made-up app of tests/accuracy leaves 42 of
# them, and GIMP its file extensions. All of it is moved and restored, ended by force at many
# moments of both, restored by another start, and once more after the person signed out.
. "$here\cutting.ps1"
. "$here\..\accuracy\stories.ps1"
$tmp = "$env:RUNNER_TEMP\cloud"   # stories.ps1 has a folder of its own
$base = @(Shown (Scan 'scan-0-before') | ForEach-Object { Show-Target $_.target })
Around-Personal
Part 'Zephyrnote' 'Setup'; Part 'Zephyrnote' 'First'; Part 'Zephyrnote' 'Later'
# Recorded, so its file extensions are known to be its own work.
winget download --id GIMP.GIMP.3 -e --source winget -d "$tmp\gimp" --disable-interactivity --accept-source-agreements | Out-Null
$setupOf = @(Get-ChildItem "$tmp\gimp" -Filter *.exe)[0].FullName
if ($setupOf) {
  $p = Start-Process $cli "record `"$setupOf`" --args `"/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /ALLUSERS`" --until-done" -PassThru -NoNewWindow -RedirectStandardOutput "$Out\record.txt"; $null = $p.Handle
  if (!$p.WaitForExit(600000)) { taskkill.exe /t /f /pid $p.Id | Out-Null }
  Get-ChildItem "$env:ProgramFiles\GIMP*\bin\gimp-3*.exe", "$env:LOCALAPPDATA\Programs\GIMP*\bin\gimp-3*.exe" -ErrorAction SilentlyContinue | Select-Object -First 1 | ForEach-Object { Use $_.FullName 25 | Out-Null }
}
$apps = @(& $cli apps --json | ConvertFrom-Json -Depth 20)
$quiet = @((Get-Process).Id)
foreach ($set in @(@('Zephyrnote', '^Zephyrnote$', 40, 30), @('GIMP', '^GIMP', 25, 20))) {
  $a = @($apps | Where-Object { $_.identity.name -match $set[1] })[0]
  if (!$a) { Note "$($set[0]) is not installed"; continue }
  $file = "$Out\review-$($set[0]).json"
  $p = Start-Process $cli "uninstall `"$($a.identity.id)`" --out `"$file`"" -PassThru -NoNewWindow -RedirectStandardOutput "$Out\uninstall-$($set[0]).txt"; $null = $p.Handle
  Answer-Windows { $p.HasExited } 240 | Out-Null; $p.WaitForExit()
  $r = Read-Report $file
  $offer = @(Offered $r)
  Note "$($set[0]): offered $($offer.Count), kinds: $(($offer | Group-Object { $_.target.kind } | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', '). View only: $(($r.findings | Where-Object view_only | ForEach-Object { Show-Target $_.target }) -join '; ')"
  $offer | ForEach-Object { "$($_.class) $(Show-Target $_.target)" } | Set-Content "$Out\offered-$($set[0]).txt"
  Cut-Off $file $offer $set[0] $set[2] $set[3] @('--app', $a.identity.id)
  # Restored by the window of a Residue that was started again.
  $prints = @{}; foreach ($f in $offer) { $prints[$f.id] = Get-Print $f.target }
  $ids = @($offer.id); & $cli remove $file @ids --app $a.identity.id 2>&1 | Out-Null
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch {}
  Start-App $gui; Press-Fixed 'Quarantine'; Wait 1500; Shot "$($set[0])-quarantine"
  Press 'Restore all'
  for ($i = 0; $i -lt 240 -and @(Quarantined | Where-Object { $_.state -in 'moved', 'restoring', 'partial' }).Count; $i++) { Wait 250 }
  Wait 1000; Shot "$($set[0])-restored"
  Stop-Process -Id $app.Id -Force; $script:app = $null
  $diff = @($offer | Where-Object { (Get-Print $_.target) -cne $prints[$_.id] })
  Check "$($set[0]): Restore all in the window brings all $($offer.Count) back the same" ($offer.Count -and !$diff.Count) (List $diff)
}
$hurt = @($items | Where-Object { $_.trap -and $_.kind -in 'dir', 'file' -and !(Test-Path -LiteralPath $_.path) })
Check 'Nothing next to them changed: personal files and the other app' (!$hurt.Count) (($hurt | ForEach-Object path) -join '; ')

# ---- Another person: moved, signed out, signed in again, restored --------------------------------
# Windows unloads a person's settings when the last program of theirs ends, as at signing out.
$pw = [Convert]::ToBase64String([Security.Cryptography.RandomNumberGenerator]::GetBytes(18)) + 'a1!'
$sec = ConvertTo-SecureString $pw -AsPlainText -Force
New-LocalUser tester -Password $sec -FullName 'Made-up person' | Out-Null
Add-LocalGroupMember Users tester -ErrorAction SilentlyContinue
$cred = [pscredential]::new("$env:COMPUTERNAME\tester", $sec)
$pub = (New-Item -ItemType Directory -Force "$env:PUBLIC\cloud").FullName
icacls $pub /grant 'tester:(OI)(CI)M' | Out-Null
Copy-Item $cli "$pub\residue.exe"; Copy-Item "$here\lib.ps1", "$here\person.ps1" $pub
$sid = (Get-LocalUser tester).SID.Value
function As-Person($step) {
  $p = Start-Process (Get-Command pwsh).Source "-NoProfile -ExecutionPolicy Bypass -File `"$pub\person.ps1`" $step" -Credential $cred -LoadUserProfile -UseNewEnvironment -WorkingDirectory $pub -PassThru -RedirectStandardOutput "$pub\$step.txt" -RedirectStandardError "$pub\$step-errors.txt"
  $null = $p.Handle; if (!$p.WaitForExit(240000)) { taskkill.exe /t /f /pid $p.Id | Out-Null }
  Copy-Item "$pub\$step*.txt", "$pub\*.json" $Out -ErrorAction SilentlyContinue
  for ($i = 0; $i -lt 60 -and (Test-Path "Registry::HKEY_USERS\$sid"); $i++) { Start-Sleep 1 }
  Get-Content "$pub\$step.txt", "$pub\$step-errors.txt" | Where-Object { $_ } | ForEach-Object { Write-Host "  person: $_" }
  $script:signedOut = !(Test-Path "Registry::HKEY_USERS\$sid")
  (Get-Content "$pub\$step.txt" -Raw)
}
# Residue leaves a person's things alone while someone else is at the desktop, as it should.
# So nobody is, for as long as this takes.
$logon = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon'
Set-ItemProperty $logon AutoRestartShell 0 -Type DWord; Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue; Start-Sleep 2
As-Person 'plant' | Out-Null
$said = As-Person 'remove'
$moved = $said -match 'MOVED (\d+) of (\d+)' ? "$($Matches[1]) of $($Matches[2])" : 'nothing'
Check 'In an ordinary account the leftovers of its own app go to Quarantine' ($Matches -and $Matches[1] -eq $Matches[2] -and [int]$Matches[1] -gt 6) "$moved. $(($said -split "`n" | Where-Object { $_ -match '^(Skipped|KIND)' }) -join '; ')"
Check 'That person is signed out: Windows has put the settings away' $signedOut
$said = As-Person 'restore'
Check 'Signed in again, all of it comes back the same' ($said -match 'SAME (\d+) of (\d+)' -and $Matches[1] -eq $Matches[2] -and [int]$Matches[1] -gt 6) (($said -split "`n" | Where-Object { $_ -match '^(SAME|DIFFERENT|Not )' }) -join '; ')
Remove-LocalUser tester -ErrorAction SilentlyContinue
Set-ItemProperty $logon AutoRestartShell 1 -Type DWord; Start-Process explorer.exe
