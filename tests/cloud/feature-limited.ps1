# With whose rights: an administrator's, a program without them, and another person's
# ordinary account on the same PC.
$lua = (Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System).EnableLUA
Note "User Account Control on this machine: $($lua ? 'on' : 'off'). Its question can't be shown or answered here."
$base = Scan 'scan-0-before'
$start = Snap
foreach ($id in 'VSCodium.VSCodium', 'Discord.Discord', 'WinMerge.WinMerge', 'Audacity.Audacity', 'Telegram.TelegramDesktop') {
  if (!(Installs $id @($id -eq 'WinMerge.WinMerge' ? ('--scope', 'machine') : @()))) { Note "Could not be installed here: $id" }
}
Get-ChildItem "$env:LOCALAPPDATA\Discord\app-*\Discord.exe", "$env:LOCALAPPDATA\Programs\VSCodium\VSCodium.exe", "$env:ProgramFiles\Audacity\Audacity.exe" -ErrorAction SilentlyContinue | ForEach-Object { Use $_.FullName 12 | Out-Null }
$mine = First-Scan 'scan-1-administrator'
$was = @(Shown $base | ForEach-Object { Show-Target $_.target })
$bad = @(Shown $mine | Where-Object { (Show-Target $_.target) -notin $was })
Check 'As administrator nothing of the installed apps is offered' (!$bad.Count) (List $bad)

# ---- Another person's ordinary account -------------------------------------------------
$pw = [Convert]::ToBase64String([Security.Cryptography.RandomNumberGenerator]::GetBytes(18)) + 'a1!'
$sec = ConvertTo-SecureString $pw -AsPlainText -Force
New-LocalUser tester -Password $sec -FullName 'Made-up person' | Out-Null
Add-LocalGroupMember Users tester -ErrorAction SilentlyContinue
$cred = [pscredential]::new("$env:COMPUTERNAME\tester", $sec)
$pub = (New-Item -ItemType Directory -Force "$env:PUBLIC\cloud").FullName
icacls $pub /grant 'tester:(OI)(CI)M' | Out-Null
Copy-Item $cli "$pub\residue.exe"
function As-Tester($line, $name, $seconds = 180) {
  $p = Start-Process "$pub\residue.exe" $line -Credential $cred -LoadUserProfile -UseNewEnvironment -WorkingDirectory $pub -PassThru -RedirectStandardOutput "$pub\$name.txt" -RedirectStandardError "$pub\$name-errors.txt"
  $null = $p.Handle
  $ended = $p.WaitForExit($seconds * 1000)
  if (!$ended) { taskkill.exe /t /f /pid $p.Id | Out-Null }
  Copy-Item "$pub\$name*.txt" $Out
  $ended ? $p.ExitCode : 'did not end'
}
$code = As-Tester "scan --out `"$pub\scan.json`"" 'tester-scan'
Check 'A scan works in an ordinary account' ($code -eq 0) "$code $(Get-Content "$pub\tester-scan-errors.txt" -Raw)"
if ($code -eq 0) {
  Copy-Item "$pub\scan.json" "$Out\scan-2-other-person.json"
  $r = Read-Report "$Out\scan-2-other-person.json"
  $asMe = @(Shown $mine | ForEach-Object { Show-Target $_.target })
  $extra = @(Shown $r | Where-Object { (Show-Target $_.target) -notin $asMe -and "$(Show-Target $_.target)" -notmatch '\\Users\\tester|^HKCU' })
  # What the machine came with is not another person's app.
  $machine = @($extra | Where-Object { Is-In $start $_.target }); $extra = @($extra | Where-Object { $_ -notin $machine })
  if ($machine.Count) { Note "From the machine itself, only that account sees: $(List $machine). As administrator: $(($mine.findings | Where-Object { (Show-Target $_.target) -in @($machine | ForEach-Object { Show-Target $_.target }) } | ForEach-Object { "$($_.class) $($_.protected)" }) -join '; ')" }
  Check "Nothing for everyone is offered that only another person's app uses" (!$extra.Count) (($extra | ForEach-Object { "$($_.class): $(Show-Target $_.target) ($($_.would_preselect ? 'selected' : 'not selected')) $($_.evidence.detail -join ' ')" }) -join '; ')
  $foreign = @($r.findings | Where-Object { $_.target.path -match '\\Users\\(?!tester|Public|Default)' })
  Check "Nothing in another person's folders is listed" (!$foreign.Count) (List $foreign)
  foreach ($x in $extra | Where-Object { $_.target.kind -eq 'folder' }) { Note "$($x.target.path) holds: $((Get-ChildItem -LiteralPath $x.target.path -Recurse -Force -ErrorAction SilentlyContinue | Select-Object -First 8 | ForEach-Object { "$($_.FullName.Substring($x.target.path.Length)) $($_.CreationTime.ToString('HH:mm:ss'))" }) -join '; '), owner $((Get-Acl -LiteralPath $x.target.path).Owner)" }
  Note "What that account could not read: $(($r.coverage | Where-Object status -ne 'read' | ForEach-Object { "$($_.source) $($_.status): $($_.reason)" }) -join '; ')"
}
# ---- The window without administrator rights --------------------------------------------
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch {}
(New-Object -ComObject Shell.Application).MinimizeAll()
Start-Caption; Say 'Limited mode' 'Residue without administrator rights' 300
function Take-Window($exe) {
  for ($i = 0; $i -lt 60; $i++) { $p = @(Get-Process | Where-Object { $_.Path -eq $exe -and $_.MainWindowHandle -ne 0 })[0]; if ($p) { break }; Wait 500 }
  if (!$p) { throw 'the window did not open' }
  $script:app = $p; $script:hwnd = $p.MainWindowHandle
  [W]::SetWindowPos($hwnd, [IntPtr]::Zero, -7, $CAP, $W0 + 14, $H0 - $CAP + 7, 0x0040) | Out-Null
  [W]::SetForegroundWindow($hwnd) | Out-Null; Wait 1500
  $script:win = $AE::FromHandle($hwnd)
}
$copy = "$pub\Residue-Staging-Portable.exe"; Copy-Item $gui $copy
Start-Process $copy -Credential $cred -LoadUserProfile -UseNewEnvironment -WorkingDirectory $pub
Take-Window $copy; Shot '1-limited'
Check 'Without the rights it says Limited mode and offers to ask' ((All 'Limited mode').Count -and (All 'Run as administrator').Count)
Press-Scan; Shot '2-limited-results'
Check 'It scans, and says that places could not be read' (Has "couldn't be read") ((Names | Where-Object { $_ -match "couldn't be read|\d+ items? selected|leftovers? found" }) -join ' | ')
Press-Fixed 'Settings'; Wait 500; Shot '3-about'
$sw = @($win.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.Name -like 'Always start as administrator*' })
Check 'Settings has the switch' ([bool]$sw.Count) (($sw | ForEach-Object { "$($_.Current.Name) $($_.Current.ControlType.ProgrammaticName)" }) -join '; ')
$box = @($sw | Where-Object { $x = $null; $_.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$x) })[0]
if ($box) {
  $x = $null; $box.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$x) | Out-Null
  Check 'It is on at first' ($x.Current.ToggleState -eq 'On')
  Click-At $box; Wait 500
  $file = @(Get-ChildItem 'C:\Users\tester*\AppData\Local\Residue Staging\settings.json' -Force -ErrorAction SilentlyContinue)[0]
  $set = $file ? (Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json) : $null
  Check 'Switched off, it is remembered' ($set -and $set.start_as_admin -eq $false) "$($file.FullName) start_as_admin: $($set.start_as_admin)"
}
Shot '4-switched-off'
Stop-Process -Id $app.Id -Force; $script:app = $null; Wait 500
Start-App $gui
Check 'With the rights there is no Limited mode' (!(All 'Limited mode').Count)
Shot '5-administrator'
Stop-Process -Id $app.Id -Force; $script:app = $null

# Something for everyone that is really dead: may this person take it?
Check "WinMerge's folder was deleted by hand" (Delete-By-Hand "$env:ProgramFiles\WinMerge")
$code = As-Tester "scan --out `"$pub\scan-dead.json`"" 'tester-scan-dead'
$r = Read-Report "$pub\scan-dead.json"
$f = @(Offered $r | Where-Object { $_.class -eq 'proof' -and (Show-Target $_.target) -match 'WinMerge' -and "$(Show-Target $_.target)" -notmatch 'tester|^HKCU' })[0]
if ($f) {
  $p0 = Get-Print $f.target
  $code = As-Tester "remove `"$pub\scan-dead.json`" $($f.id)" 'tester-remove' 45
  Check 'An ordinary account can not take something of everyone by itself' ((Get-Print $f.target) -ceq $p0 -and $code -ne 0) "$(Show-Target $f.target): $code $(Get-Content "$pub\tester-remove.txt" -Raw) $(Get-Content "$pub\tester-remove-errors.txt" -Raw)"
} else { Note 'WinMerge left nothing for everyone that this account sees' }

Remove-LocalUser tester -ErrorAction SilentlyContinue
