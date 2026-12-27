# Residue's own setup, portable program and removal, next to a real app's leftovers
# that wait in Quarantine.
$app7 = @{ id = 'WinMerge.WinMerge'; at = 'WinMerge'; exe = 'WinMergeU.exe' }
if (!((Installs $app7.id @('--scope', 'machine')) -or (Installs $app7.id)) -or !(Find-App $app7)) { throw 'WinMerge could not be installed' }
Use "$($app7.dir)\WinMergeU.exe" 8 | Out-Null
Check "WinMerge's folder was deleted by hand" (Delete-By-Hand $app7.dir)
Start-Sleep 2
$home0 = Snap
$menu0 = @(Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:APPDATA\Microsoft\Windows\Start Menu", "$env:USERPROFILE\Desktop", "$env:PUBLIC\Desktop" -Recurse -File -Force -ErrorAction SilentlyContinue | ForEach-Object FullName)
$dir = "$env:ProgramFiles\Residue Staging"
$key = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Residue Staging'
$service = 'ResidueStagingRecorder'
function Recorder { "$((Get-Service $service -ErrorAction SilentlyContinue).Status)" }
# What Residue left on the machine.
function Traces {
  $now = Snap
  $t = @(New-Since $now $home0 | Where-Object { $_.path -match 'Residue' } | ForEach-Object path)
  $t += @(Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:APPDATA\Microsoft\Windows\Start Menu", "$env:USERPROFILE\Desktop", "$env:PUBLIC\Desktop" -Recurse -File -Force -ErrorAction SilentlyContinue | ForEach-Object FullName | Where-Object { $_ -notin $menu0 })
  foreach ($k in 'HKLM:\SOFTWARE\Residue Staging', 'HKCU:\Software\Residue Staging', $key) { if (Test-Path $k) { $t += $k } }
  foreach ($d in $dir, $data, "$env:ProgramData\Residue Staging", "C:\Users\$service") { if (Test-Path $d) { $t += $d } }
  if (Recorder) { $t += "service $service" }
  @($t | Select-Object -Unique)
}
function Leftovers-To-Quarantine($name) {
  $r = Scan $name
  $script:items = @(Offered $r | Where-Object { "$($_.app_guess) $(Show-Target $_.target)" -match 'WinMerge' })
  $script:prints = @{}; foreach ($f in $items) { $prints[$f.id] = Get-Print $f.target }
  $ids = @($items.id); & $cli remove "$Out\$name.json" @ids 2>&1 | Out-Null
  @($items | Where-Object { $null -eq (Get-Print $_.target) }).Count
}

Open-Video 'residue-setup-and-removal'
Say 'Install' 'Residue goes to a folder that only administrators can change.' 500
Start-Process $setupExe
Find-Window 'Residue Staging Setup'; Shot '1-setup'; Wait 1500
Check 'Setup says where it goes' ([bool](All $dir).Count) $dir
Check 'The box for recording new apps is empty at first' ((Switch-It 'Record new apps automatically') -eq 'On'); Shot '1-setup-ticked'
Press-Fixed 'Install'
Await 'Open Residue Staging' 60 | Out-Null; Wait 800; Shot '2-installed'
$e = Get-ItemProperty $key -ErrorAction SilentlyContinue
Check 'It is in Installed apps' ($e.DisplayName -like 'Residue Staging*') "$($e.DisplayName) $($e.DisplayVersion), $($e.EstimatedSize) KB, $($e.InstallLocation)"
$exe = @(Get-ChildItem $dir -Filter residue-staging.exe)[0].FullName
$acl = (Get-Acl $dir).Access
$weak = @($acl | Where-Object { $_.AccessControlType -eq 'Allow' -and $_.IdentityReference -notmatch 'Administrators|SYSTEM|TrustedInstaller|CREATOR OWNER' -and "$($_.FileSystemRights)" -match 'Write|Modify|FullControl|Delete|ChangePermissions|TakeOwnership' })
Check 'Only administrators can change its folder' (!$weak.Count) (($acl | ForEach-Object { "$($_.IdentityReference): $($_.FileSystemRights)" }) -join '; ')
Check 'The installed program is the portable one, byte for byte' ((Get-FileHash $exe).Hash -eq (Get-FileHash $gui).Hash)
Press-Fixed 'Open Residue Staging'
Start-Sleep 4
$p = @(Get-Process | Where-Object Path -eq $exe)[0]
Check 'It opens from there' ([bool]$p)
Check 'The service that records apps runs' ((Recorder) -eq 'Running') (Recorder)
Find-Window 'Residue Staging'; [W]::SetWindowPos($hwnd, [IntPtr]::Zero, -7, $CAP, $W0 + 14, $H0 - $CAP + 7, 0x0040) | Out-Null; Wait 1500; Shot '3-open'
Press-Fixed 'Settings'
Switch-It 'Record new apps automatically' | Out-Null
for ($i = 0; $i -lt 60 -and (Recorder); $i++) { Wait 500 }
Shot '3-settings-off'
Check 'Switched off in Settings, the service is gone' (!(Recorder)) (Recorder)
Switch-It 'Record new apps automatically' | Out-Null
for ($i = 0; $i -lt 60 -and (Recorder) -ne 'Running'; $i++) { Wait 500 }
Wait 1500; Shot '3-settings-on'
Note "Settings says: $((Names | Where-Object { $_ -match 'service|recorder|setups' }) -join ' | ')"
Check 'Switched on again, it runs' ((Recorder) -eq 'Running') (Recorder)
Close-Dialog; Press-Fixed 'Record'; Wait 1000; Shot '3-record'
Check 'The Record screen says so' ([bool](All 'Recording new apps automatically').Count)
Stop-Process -Id $p.Id -Force; Wait 800
$n = Leftovers-To-Quarantine 'scan-1'
Check 'Its scan lists nothing of Residue itself' (!@(Shown (Read-Report "$Out\scan-1.json") | Where-Object { (Show-Target $_.target) -match 'Residue' }).Count)
Check "What WinMerge left is in Quarantine ($n items)" ($n -and $n -eq $items.Count)

# ---- Uninstall, with something in the way of one item --------------------------------
Say 'Uninstall' 'From Installed apps. Quarantine is not empty, so Residue asks first.' 500
$block = @($items | Where-Object { $_.target.kind -eq 'shortcut' })[0]
if ($block) { New-Item -ItemType Directory -Force (Split-Path $block.target.path) | Out-Null; Set-Content -LiteralPath $block.target.path 'made after the removal' }
function Start-Uninstall { $u = (Get-ItemProperty $key).UninstallString -match '^"([^"]+)"\s*(.*)$'; Start-Process $Matches[1] $Matches[2]; Find-Window 'Uninstall Residue Staging' }
Start-Uninstall; Shot '4-uninstall'; Wait 1200
Press-Fixed 'Uninstall'
Await "Quarantine isn't empty" 30 | Out-Null; Wait 600; Shot '5-quarantine-not-empty'; Wait 1500
Press-Fixed 'Restore and uninstall'
if ($block) {
  Await 'Try again' 60 | Out-Null; Wait 500; Shot '6-one-in-the-way'
  Check 'With one item in the way Residue stays, and says which' ((Test-Path $exe) -and [bool](Names | Where-Object { $_ -match 'WinMerge|could|can.t' })) ((Names | Where-Object { $_.Length -gt 25 }) -join ' | ')
  Check 'The new file there is untouched' ((Get-Content -LiteralPath $block.target.path) -eq 'made after the removal')
  Remove-Item -LiteralPath $block.target.path -Force
  # Try again starts over with the question, so nothing goes without an answer.
  Press-Fixed 'Try again'; Wait 800; Shot '6-asked-again'
  if (All 'Uninstall') { Press-Fixed 'Uninstall'; Wait 800 }
  if (All 'Restore and uninstall') { Press-Fixed 'Restore and uninstall' }
}
Await 'Residue Staging is uninstalled' 60 | Out-Null; Wait 500; Shot '7-uninstalled'
Press-Fixed 'Close'
for ($i = 0; $i -lt 40 -and (Traces).Count; $i++) { Wait 500 }
$t = Traces
Check 'Nothing of Residue is left' (!$t.Count) ($t -join '; ')
$diff = @($items | Where-Object { (Get-Print $_.target) -cne $prints[$_.id] })
Check "What was in Quarantine is back the same ($($items.Count))" (!$diff.Count) (List $diff)

# ---- Portable: Remove in Settings, deleting what is in Quarantine -------------------------
Say 'Portable' 'The portable program removes itself from Settings.' 300
$n = Leftovers-To-Quarantine 'scan-2'
$copy = "$env:USERPROFILE\Downloads\Residue-Staging-Portable.exe"
New-Item -ItemType Directory -Force (Split-Path $copy) | Out-Null
Copy-Item $gui $copy
Start-App $copy
Press-Fixed 'Settings'
Shot '8-about'
try { Press-Fixed 'Remove…' } catch { Press-Fixed 'Remove Residue from this PC' }
Await 'Remove' | Out-Null; Shot '9-remove'
Press-Fixed 'Remove'
Await "Quarantine isn't empty" 30 | Out-Null
$c = @($win.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.Name -like 'Delete them permanently*' })[0]
Click-At $c; Shot '10-delete-them'
Press-Fixed 'Delete and remove'
Await 'Residue Staging is removed' 60 | Out-Null; Shot '11-removed'
Press-Fixed 'Close'
for ($i = 0; $i -lt 40 -and ((Traces).Count -or (Test-Path $copy)); $i++) { Wait 500 }
$t = Traces
Check 'Nothing of the portable one is left' (!$t.Count -and !(Test-Path $copy)) (($t + @($copy | Where-Object { Test-Path $_ })) -join '; ')
Check 'What was in Quarantine is gone, as asked' ($n -and !@($items | Where-Object { $null -ne (Get-Print $_.target) }).Count)
$others = @(Get-ChildItem "$env:USERPROFILE\Downloads" -File).Count
Note "Other files in Downloads: $others"
$script:app = $null
$now = Snap
$lost = @(New-Since $home0 $now | Where-Object { $_.path -notmatch 'WinMerge|Temp' })
Check 'Nothing else on the machine went away' (!$lost.Count) (($lost | Select-Object -First 15).path -join '; ')
Say 'Done' 'Residue is gone, and so is everything it kept.' 2000
