# The first part: apps removed outside Residue, then scan, Quarantine, restore and
# delete. Loaded by run.ps1.
$made = @(Get-DataFolders | Where-Object { $_ -notin $before })
Write-Host "New folders while installing and first use:`n  $($made -join "`n  ")"

# ---- 2. Everything installed: nothing of these apps may be offered ----------
$r = Scan 'scan-1-installed'
foreach ($a in $apps) {
  $bad = @(Shown $r | Where-Object { Belongs $_ $a })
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
    $bad = @(Shown $set[1] | Where-Object { Belongs $_ $a })
    Check "$($a.name), still installed, is not offered ($($set[0]))" (!$bad.Count) (List $bad)
  }
  Check "No personal folder is offered ($($set[0]))" (!(Touches-Personal $set[1]).Count) (List (Touches-Personal $set[1]))
}
$alive = @(Get-Entries | Where-Object { $_.InstallLocation -and $_.InstallLocation.Trim('" \').Length -gt 3 } | ForEach-Object { $_.InstallLocation.Trim('" ').TrimEnd('\') } | Where-Object { Test-Path $_ })
$bad = @(Shown $r | Where-Object { $_.target.kind -eq 'folder' } | Where-Object { $p = $_.target.path; $alive | Where-Object { "$_\".StartsWith("$p\", 'OrdinalIgnoreCase') } })
Check "No folder with any installed app inside is offered ($($alive.Count) apps checked)" (!$bad.Count) (List $bad)

foreach ($k in (Get-ChildItem HKCU:\Software).PSChildName) {
  if ($gone | Where-Object { $k -match $_.match }) {
    Check "The settings key HKCU\Software\$k of a removed app is found in the same scan" ([bool](Shown $r | Where-Object { $_.target.key -eq "Software\$k" }))
  }
}
$mine = @(Shown $r | Where-Object { $f = $_; $gone | Where-Object { Belongs $f $_ } })
$sc = @($mine | Where-Object { $_.target.kind -eq 'shortcut' -and $_.target.path -match 'WinMerge' })
Check "WinMerge's shortcuts are listed under WinMerge" ($sc.Count -and !@($sc | Where-Object app_guess -ne 'WinMerge').Count) (($sc | ForEach-Object { "$($_.app_guess): $($_.target.path)" }) -join '; ')
$others = @(Shown $r | Where-Object { $_ -notin $mine })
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
$folders = @($mine | Where-Object { $_.target.kind -eq 'folder' -and !$_.view_only })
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
Open-Screen
. "$here\video-remove.ps1"
Stop-Recording
Stop-Process -Id $app.Id -Force; $script:app = $null; Wait 500

# ---- 6. What is still there afterwards ---------------------------------------
$r = Scan 'scan-4-cleaned'
$still = @(Shown $r | Where-Object { $f = $_; $gone | Where-Object { Belongs $f $_ } })
Check 'After cleaning, only settings keys and empty Start menu folders of the removed apps are listed' (!@($still | Where-Object { ($_.target.kind -ne 'reg_key' -or $_.class -ne 'weak') -and $_.evidence.kind -notcontains 'empty_folder' }).Count) (List $still)
foreach ($d in Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu\Programs", "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Directory) {
  if (!(Get-ChildItem $d -Recurse -File -Force) -and ($gone | Where-Object { $d.Name -match $_.match })) {
    $f = @(Offered $r | Where-Object { $_.target.path -eq $d.FullName })[0]
    $menu = @(Get-AppxPackage | Where-Object { $_.Name -match ($gone.match -join '|') } | ForEach-Object Name)
    Check "The empty Start menu folder $($d.Name) is found" ([bool]$f) ($menu.Count ? "still registered with Windows: the Store package $($menu -join ', ')" : 'no Store package of it is left')
    if ($f) {
      & $cli remove "$Out\scan-4-cleaned.json" $f.id | Out-Null
      Check "The empty Start menu folder $($d.Name) can be removed" ($LASTEXITCODE -eq 0 -and !(Test-Path -LiteralPath $d.FullName))
    }
  }
}
