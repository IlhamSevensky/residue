# Two apps that use one folder: Betterbird keeps its mail in Thunderbird's. Then a
# restore that is refused because something new is in the old place, and Save a copy.
$old = (Resolve-Path "$OldDist\residue-cli-staging.exe").Path
$tb = @{ id = 'Mozilla.Thunderbird'; at = 'Mozilla Thunderbird'; exe = 'thunderbird.exe' }
$bb = @{ id = 'Betterbird.Betterbird'; at = 'Betterbird'; exe = 'betterbird.exe' }
$code = "$env:LOCALAPPDATA\Programs\VSCodium\VSCodium.exe"; $codeData = "$env:APPDATA\VSCodium"
$base = @(Shown (Scan 'scan-0-before') | ForEach-Object { Show-Target $_.target })
foreach ($a in $tb, $bb) { if (!(Installs $a.id @('--scope', 'machine')) -and !(Installs $a.id)) { throw "$($a.id) could not be installed" }; if (!(Find-App $a)) { throw "$($a.id) is not where it should be" } }
Note "Betterbird's application.ini: $((Get-Content "$($bb.dir)\application.ini" -ErrorAction SilentlyContinue | Where-Object { $_ -match '^(Vendor|Name|Profile)=' }) -join ', ')"
$roam = "$env:APPDATA\Thunderbird"; $local = "$env:LOCALAPPDATA\Thunderbird"
Use "$($tb.dir)\$($tb.exe)" 18 | Out-Null
$files = { @(Get-ChildItem -LiteralPath $roam, $local -Recurse -File -Force -ErrorAction SilentlyContinue) }
$n0 = (& $files).Count; $t0 = Get-Date
Use "$($bb.dir)\$($bb.exe)" 18 | Out-Null
$wrote = @(& $files | Where-Object { $_.LastWriteTime -gt $t0 }).Count
Check 'Betterbird really writes in the folder of Thunderbird' ($wrote -gt 0) "$n0 files of Thunderbird, then Betterbird wrote $wrote"
# A made-up mail in every profile, as something that must not get lost.
foreach ($p in Get-ChildItem "$roam\Profiles" -Directory) { New-Item -ItemType Directory -Force "$($p.FullName)\Mail\Local Folders" | Out-Null; Set-Content "$($p.FullName)\Mail\Local Folders\Inbox" "From - made up`nSubject: Hello`n`nA made-up mail.`n" }
$theirs = { param($r) @(Shown $r | Where-Object { (Show-Target $_.target) -notin $base -and "$(Show-Target $_.target) $($_.app_guess)" -match 'thunderbird|betterbird' }) }
$why = { param($r) (@($r.findings | Where-Object { $_.target.path -in $roam, $local }) | ForEach-Object { "$($_.target.path): $($_.protected ? "protected, $($_.protected)" : "$($_.class), $($_.verdict)")" }) -join ' | ' }
$r1 = Scan 'scan-1-both'
Check 'With both installed, nothing of them is offered' (!(& $theirs $r1).Count) (List (& $theirs $r1))

# ---- Thunderbird goes, Betterbird stays ----------------------------------------------
# With Residue itself, so that its review after an uninstall is seen too.
$app1 = @(& $cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -like 'Mozilla Thunderbird*' })[0].identity
$p = Start-Process $cli "uninstall `"$($app1.id)`" --out `"$Out\left.json`"" -PassThru -NoNewWindow -RedirectStandardOutput "$tmp\u.txt" -RedirectStandardError "$tmp\u2.txt"
$null = $p.Handle; $script:quiet = @((Get-Process | Where-Object Id -ne $p.Id).Id)
try { Answer-Windows { $p.HasExited } 150 | Out-Null } catch { Note "The uninstaller of Thunderbird: $_"; if (!$p.HasExited) { $p.Kill() } }
if (Test-Path "$($tb.dir)\$($tb.exe)") { Uninstalls '^Mozilla Thunderbird' | Out-Null }
Check 'Thunderbird was uninstalled, Betterbird is there' (!(Test-Path "$($tb.dir)\$($tb.exe)") -and (Test-Path "$($bb.dir)\$($bb.exe)"))
if (Test-Path "$Out\left.json") {
  $left = Read-Report "$Out\left.json"
  $bad = @(Shown $left | Where-Object { $_.target.path -in $roam, $local })
  Check 'The review after the uninstall does not offer the folder that Betterbird uses' (!$bad.Count) "$(& $why $left)"
} else { Note "No review was written: $((Get-Content "$tmp\u.txt", "$tmp\u2.txt") -join ' ')" }
foreach ($set in @(@('The scan that remembers', (Scan 'scan-2-remembered')), @('A first scan', (First-Scan 'scan-2-first')))) {
  $bad = @(Shown $set[1] | Where-Object { $_.target.path -in $roam, $local })
  Check "$($set[0]) does not offer the folder that Betterbird uses" (!$bad.Count) "$(& $why $set[1])"
  Note "$($set[0]) lists of the two apps: $(List (& $theirs $set[1]))"
}
# What the older build did wrong, and how this one helps someone it happened to.
$ro = Scan 'scan-2-old' $old
$mine = @(Offered $ro | Where-Object { $_.target.path -in $roam, $local })
Note "The older build offers $($mine.Count) of the two folders: $(List $mine)"
$prints = @{}
foreach ($f in $mine) { $prints[$f.id] = Get-Print $f.target }
$ids = @($mine.id)
if ($mine.Count) {
  & $old remove "$Out\scan-2-old.json" @ids 2>&1 | Out-Null
  Check 'The older build moved them to Quarantine' (!@($mine | Where-Object { $null -ne (Get-Print $_.target) }).Count)
  Use "$($bb.dir)\$($bb.exe)" 18 | Out-Null
  Check 'Betterbird then made a new, empty folder' ((Test-Path $roam) -and !(Get-ChildItem $roam -Recurse -Filter Inbox -File | Where-Object { (Get-Content $_.FullName -Raw) -match 'made-up mail' }))
  $new = Get-Print @{ kind = 'folder'; path = $roam }

  # ---- The window: Restore is refused, Save a copy ------------------------------------
  Open-Video 'residue-save-a-copy'
  Say 'Another app uses the folder now' "An older Residue moved Thunderbird's folder. Betterbird, which uses it too, made a new one." 400
  Start-App $gui
  Press-Fixed 'Quarantine'; Wait 1500; Shot '1-quarantine'
  Say 'Restore' 'Something new is in the old place. Residue never writes over it.' 400
  Press 'Restore all'
  Await 'Save a copy…' 60 | Out-Null; Wait 800; Shot '2-refused'; Wait 2500
  Note "Residue says: $((Names | Where-Object { $_ -match 'restore|overwrite|exists|copy' }) -join ' | ')"
  Check 'The new folder is untouched by the refused restore' ((Get-Print @{ kind = 'folder'; path = $roam }) -ceq $new)
  # Windows' own window to choose a folder. Without a folder, what it starts with is taken.
  function Save-Copy($to, $shot) {
    Press-Fixed 'Save a copy…'
    $dlg = $null
    $c = New-Object System.Windows.Automation.AndCondition (New-Object System.Windows.Automation.PropertyCondition $AE::ClassNameProperty, '#32770'), (New-Object System.Windows.Automation.PropertyCondition $AE::ProcessIdProperty, $app.Id)
    for ($i = 0; $i -lt 60 -and !$dlg; $i++) { Wait 250; $dlg = $AE::RootElement.FindFirst($TS::Descendants, $c) }
    if (!$dlg) { Shot 'no-folder-window'; throw 'the window to choose a folder did not open' }
    [W]::SetWindowPos([IntPtr]$dlg.Current.NativeWindowHandle, [IntPtr]::new(-1), 20, 240, 0, 0, 0x0041) | Out-Null
    Wait 800; Shot "$shot-choose"
    Note "The window to choose a folder is called: $($dlg.Current.Name)"
    $edit = $dlg.FindFirst($TS::Descendants, (New-Object System.Windows.Automation.AndCondition (New-Object System.Windows.Automation.PropertyCondition $AE::AutomationIdProperty, '1152'), (New-Object System.Windows.Automation.PropertyCondition $AE::ClassNameProperty, 'Edit')))
    if ($to) { Click-At $edit; [System.Windows.Forms.SendKeys]::SendWait('^a'); [System.Windows.Forms.SendKeys]::SendWait($to) }
    Wait 900; Shot "$shot-chosen"
    $ok = $dlg.FindFirst($TS::Descendants, (New-Object System.Windows.Automation.AndCondition (New-Object System.Windows.Automation.PropertyCondition $AE::AutomationIdProperty, '1'), (New-Object System.Windows.Automation.PropertyCondition $AE::ClassNameProperty, 'Button')))
    Click-At $ok
    for ($i = 0; $i -lt 120 -and !(Names | Where-Object { $_ -match 'copied to|Couldn.t save' }); $i++) { Wait 250 }
    Wait ($to ? 1000 : 4000); Shot "$shot-saved"
    Note "Residue says: $((Names | Where-Object { $_ -match 'cop' }) -join ' | ')"
  }
  $to = "$env:USERPROFILE\Documents\Old mail"; New-Item -ItemType Directory -Force $to | Out-Null
  Say 'Save a copy' 'The old files go to a folder of your choice, next to what is there now.' 400
  Save-Copy $to '3'
  # Every old file is in the copy with the same contents, by the paths inside the folder.
  $lines = { param($p) @($p -split "`n" | Where-Object { $_ -match '^F ' } | ForEach-Object { ($_ -replace '^F (.*) (\d+) \d+ .* ([0-9A-F]{64})$', '$1 $2 $3') } | Sort-Object) }
  $want = @($mine | ForEach-Object { & $lines $prints[$_.id] } | Sort-Object)
  $got = @(Get-ChildItem $to -Directory | ForEach-Object { Get-ChildItem $_.FullName -Directory } | ForEach-Object { & $lines ((Get-FolderPrint $_.FullName) -join "`n") } | Sort-Object)
  $miss = @($want | Where-Object { $_ -notin $got })
  Check "Every old file is in the copy, the same ($($want.Count))" ($want.Count -and !$miss.Count) (($miss | Select-Object -First 5) -join '; ')
  Check 'The made-up mail is in the copy' ([bool](Get-ChildItem $to -Recurse -File -Filter Inbox | Where-Object { (Get-Content $_.FullName -Raw) -match 'made-up mail' }))
  Check 'The new folder of Betterbird is still untouched' ((Get-Print @{ kind = 'folder'; path = $roam }) -ceq $new)
  Check 'The old files are still in Quarantine too' (@(Quarantined | Where-Object state -eq 'moved').Count -ge 1) "$(@(Quarantined | Group-Object state | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
  # Once more, in the folder that the window starts with.
  Close-Dialog
  $had = @(Get-ChildItem "$env:USERPROFILE", $data -Directory -Recurse -Force -Filter 'Residue 2*' -ErrorAction SilentlyContinue | ForEach-Object FullName)
  Press-Fixed 'Quarantine'; Press 'Restore all'; Await 'Save a copy…' 60 | Out-Null
  Save-Copy $null '4'
  $second = @(Get-ChildItem "$env:USERPROFILE" -Directory -Recurse -Force -Filter 'Residue 2*' -ErrorAction SilentlyContinue | ForEach-Object FullName | Where-Object { $_ -notin $had })[0]
  Note "Without choosing a folder the copy goes to: $second"
  # Out of the way, the restore works after all.
  Rename-Item $roam 'Thunderbird new'; if (Test-Path $local) { Rename-Item $local 'Thunderbird new' }
  Close-Dialog
  Say 'Restore again' 'With the new folder renamed, everything goes back where it was.' 400
  Press-Fixed 'Quarantine'; Press 'Restore all'
  for ($i = 0; $i -lt 160 -and @(Quarantined | Where-Object state -in 'moved', 'restoring').Count; $i++) { Wait 250 }
  Wait 1200; Shot '5-restored'
  $diff = @($mine | Where-Object { (Get-Print $_.target) -cne $prints[$_.id] })
  Check 'With the new folder out of the way, all of it comes back the same' (!$diff.Count) (List $diff)
  Say 'Done' 'The old mail is back.' 1500
  Stop-Recording; Stop-Process -Id $app.Id -Force
  if ($second) {
    # Residue is removed now. What the person saved has to stay.
    $copy = "$env:USERPROFILE\Downloads\Residue-Staging-Portable.exe"
    New-Item -ItemType Directory -Force (Split-Path $copy) | Out-Null; Copy-Item $gui $copy; Copy-Item $data "$tmp\data" -Recurse
    Start-App $copy; Press-Fixed 'Settings'; Press-Fixed 'Remove…'; Await 'Remove' | Out-Null; Shot '6-remove'
    Press-Fixed 'Remove'; Await 'Residue Staging is removed' 60 | Out-Null; Shot '7-removed'; Press-Fixed 'Close'; Start-Sleep 5
    Check 'A copy that the person saved is still there after Residue is removed' (Test-Path $second) $second
    Check 'and so is the one in Documents' ([bool](Get-ChildItem $to -Recurse -File -Filter Inbox))
    New-Item -ItemType Directory -Force $data | Out-Null; Copy-Item "$tmp\data\history.json" $data -ErrorAction SilentlyContinue
  }
  Remove-Item "$env:APPDATA\Thunderbird new", "$env:LOCALAPPDATA\Thunderbird new" -Recurse -Force -ErrorAction SilentlyContinue
}
# Both gone: nobody holds the folder any more.
Uninstalls '^Betterbird' | Out-Null
$r3 = Scan 'scan-3-both-gone'
Check 'With both gone the folder is offered again, but never selected' ((@(Offered $r3 | Where-Object { $_.target.path -eq $roam }).Count -eq 1) -and !@($r3.findings | Where-Object { $_.target.path -in $roam, $local -and $_.would_preselect }).Count) "$(& $why $r3)"

# ---- Any other app that uses the folder of a removed one --------------------------------
if ((Installs 'VSCodium.VSCodium') -and (Test-Path $code)) {
  Use $code 15 | Out-Null
  Scan 'scan-4-codium' | Out-Null
  Uninstalls '^VSCodium' | Out-Null; Start-Sleep 3
  $one = { param($r) @($r.findings | Where-Object { $_.target.path -eq $codeData })[0] }
  $f = & $one (Scan 'scan-5-codium-gone')
  Check 'A folder that nobody uses is a likely leftover' ($f -and !$f.protected -and $f.class -eq 'strong') "$($f.class) $($f.protected) $($f.verdict)"
  $file = (Get-ChildItem $codeData -Recurse -File | Where-Object Length)[0].FullName
  $h = Start-Process pwsh "-NoProfile -Command `"`$f = [IO.File]::Open('$file', 'Open', 'ReadWrite', 'ReadWrite'); `$f.WriteByte(32); `$f.Flush(); Start-Sleep 60`"" -PassThru
  Start-Sleep 5
  $f = & $one (Scan 'scan-6-open')
  Check 'With a file of it open in a program it is only a possible leftover, and says which' ($f -and ($f.protected -or ($f.class -eq 'weak' -and "$($f.evidence.detail)" -match 'open'))) "$($f.class) $($f.protected) $($f.evidence.detail -join '; ')"
  Stop-Process -Id $h.Id -Force; Start-Sleep 1
  # Residue last saw the app two days ago, and something wrote to the folder just now.
  $hist = "$data\history.json"; $j = Get-Content $hist -Raw | ConvertFrom-Json -Depth 10
  $day = (Get-Date).ToUniversalTime().AddDays(-2)
  foreach ($o in $j.owners) { if ($o.path -like '*VSCodium*') { $o.last_seen = $day.ToString('yyyy-MM-dd'); if ($o.PSObject.Properties['seen_at']) { $o.seen_at = $day.ToString('yyyy-MM-ddTHH:mm:ssZ') } } }
  $j | ConvertTo-Json -Depth 10 | Set-Content $hist
  Set-Content "$codeData\written-later.txt" 'by something else'
  $f = & $one (Scan 'scan-7-written-later')
  Check 'Written to after its app was last seen, it is only a possible leftover, and says so' ($f -and ($f.protected -or ($f.class -eq 'weak' -and "$($f.evidence.detail)" -match 'after'))) "$($f.class) $($f.protected) $($f.evidence.detail -join '; ')"
}
