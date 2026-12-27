# Apps with alike names or makers next to each other, and Residue uninstalls every second
# one. A review offers more than a scan, so whatever it offers is looked up: which app made
# it? Nothing of an app that stays, and nothing from before, may be ticked or likely.
. "$here\every.ps1"
$ids = @((Get-Content "$here\names.json" -Raw | ConvertFrom-Json).groups.($Case -replace '^review', 'names'))
$apps = { @(& $cli apps --json | ConvertFrom-Json -Depth 20) }
$base = @(Shown (Scan 'scan-0-before') | ForEach-Object { Show-Target $_.target })
$start = Read-Everything; $snap = $start
$owner = [System.Collections.Generic.Dictionary[string, string]]::new([StringComparer]::OrdinalIgnoreCase)
$there = @()
$links = { @(Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:APPDATA\Microsoft\Windows\Start Menu" -Recurse -Filter *.lnk -ErrorAction SilentlyContinue | ForEach-Object FullName) }

# ---- Install and use, noting which app made what ------------------------------
foreach ($id in $ids) {
  $before = & $links; $had = @((& $apps).identity.id)
  if (!(Installs $id)) { Note "Could not be installed here: $id"; continue }
  $new = @(& $links | Where-Object { $_ -notin $before })
  $exe = $new | ForEach-Object { $shell.CreateShortcut($_).TargetPath } | Where-Object { $_ -like '*.exe' -and $_ -notmatch 'unins|help|report|update|console|cmd\.exe|safe' -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
  $ran = $exe ? (Use $exe) : 0
  $made = @((& $apps) | Where-Object { $_.identity.id -notin $had })
  $now = Read-Everything
  foreach ($p in [Every]::Since($now, $snap)) { if ($p -notmatch 'Residue') { $owner[$p] = $id } }
  $snap = $now
  $there += [pscustomobject]@{ id = $id; exe = $exe; ran = $ran; made = $made }
  Write-Host "$id`: $($made.identity.name -join ', '); started $exe, $ran programs"
}
Check 'Most of the apps were installed' ($there.Count -ge $ids.Count * 0.5) "$($there.Count) of $($ids.Count)"
# The app that made an item, by the longest path that is known.
function Owner-Of($t) {
  foreach ($p in Places-Of $t) {
    if ($start.Contains($p)) { return 'before' }
    $q = ($p -split ' > ')[0]
    if ($owner.ContainsKey($p)) { return $owner[$p] }
    while ($q) { if ($owner.ContainsKey($q)) { return $owner[$q] }; if ($start.Contains($q)) { break }; $i = $q.LastIndexOf('\'); if ($i -lt 3) { break }; $q = $q.Substring(0, $i) }
  }
  if ($t.kind -in 'shortcut', 'file') { $i = "$($t.path)"; foreach ($a in $there) { if ($a.exe -and $i -match [regex]::Escape((Split-Path $a.exe -Leaf))) { return $a.id } } }
  '?'
}
# ---- Residue uninstalls every second one ------------------------------------------
$quiet = @((Get-Process).Id)
$gone = @(); $plan = @(for ($i = 1; $i -lt $there.Count; $i += 2) { $there[$i] }); $n = 0
$kept = @($there | Where-Object { $_.id -notin $plan.id })
foreach ($a in $plan) {
  $n++
  # The line with the app's name, when its setup made more than one.
  $word = ($a.id -split '\.')[-1] -replace '\W', ''
  $main = @($a.made | Where-Object { ($_.identity.name -replace '\W', '') -match [regex]::Escape($word) })[0]; if (!$main) { $main = $a.made[0] }
  if (!$main) { Note "$($a.id) has no line in Installed apps"; $kept += $a; continue }
  if ($a.exe) { Close-In @(Split-Path $a.exe) }
  $p = Start-Process $cli "uninstall `"$($main.identity.id)`" --out `"$Out\review-$n.json`"" -PassThru -NoNewWindow -RedirectStandardOutput "$Out\uninstall-$n.txt" -RedirectStandardError "$Out\uninstall-$n-errors.txt"
  $null = $p.Handle
  try { $asked = @(Answer-Windows { $p.HasExited } 240) } catch { Note "$($a.id): $_"; taskkill.exe /t /f /pid $p.Id | Out-Null }
  $p.WaitForExit()
  if ($p.ExitCode -eq 0 -and (Test-Path "$Out\review-$n.json")) { $gone += [pscustomobject]@{ id = $a.id; name = $main.identity.name; key = $main.identity.id; file = "$Out\review-$n.json" } }
  else { Note "$($a.id) was not uninstalled: $((Get-Content "$Out\uninstall-$n.txt", "$Out\uninstall-$n-errors.txt" | Select-Object -Last 3) -join ' ')"; $kept += $a }
}
Start-Sleep 4
Note "Gone: $($gone.id -join ', '). Still installed: $($kept.id -join ', ')"
Check 'Residue could uninstall most of them' ($gone.Count -ge $plan.Count * 0.6) "$($gone.Count) of $($plan.Count)"

# ---- Whose is what the reviews offer? -------------------------------------------------
# Asked again now that all of them are gone, as the app does when a review is opened later.
$now2 = Read-Everything
$theirs = [string[]]@($owner.Keys | Where-Object { $owner[$_] -in $kept.id -and $now2.Contains($_) })
Note "The apps that stay made $($theirs.Count) things that are looked after here"
$all = @()
foreach ($g in $gone) {
  & $cli leftovers $g.key --out $g.file *> "$Out\leftovers.txt"
  $r = Read-Report $g.file
  Save-Offers $r.findings $start "$($g.file -replace '\.json$', '-offers.json')"
  foreach ($f in $r.findings) { $all += [pscustomobject]@{ app = $g.id; f = $f; item = Show-Target $f.target; by = Owner-Of $f.target; say = $f.protected ? 'protected' : $f.view_only ? 'view only' : $f.would_preselect ? 'ticked' : $f.class -eq 'weak' ? 'possible' : 'likely' } }
}
$all | ForEach-Object { [ordered]@{ app = $_.app; item = $_.item; by = $_.by; say = $_.say; why = @($_.f.evidence.detail); protected = "$($_.f.protected)" } } | ConvertTo-Json -Depth 5 | Set-Content "$Out\whose.json"
$show = { param($x) (@($x) | Where-Object { $_ } | ForEach-Object { "$($_.say): $($_.item) [reviewed for $($_.app), made by $($_.by)]" }) -join '; ' }
Note "Offered: $(($all | Group-Object say | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
$bad = @($all | Where-Object { $_.say -in 'ticked', 'likely' -and ($_.by -eq 'before' -or $_.by -in $kept.id) })
Check "Nothing ticked or likely is of the $($kept.Count) apps that stay, or from before" (!$bad.Count) (& $show $bad)
$bad = @($all | Where-Object { $_.say -eq 'possible' -and ($_.by -eq 'before' -or $_.by -in $kept.id) })
Note "Possible leftovers of apps that stay, or from before: $(& $show $bad)"
Note "Offered, and who made it isn't known: $(& $show @($all | Where-Object { $_.say -in 'ticked', 'likely', 'possible' -and $_.by -eq '?' }))"
Note "Offered for one removed app and made by another: $(& $show @($all | Where-Object { $_.say -in 'ticked', 'likely', 'possible' -and $_.by -in $gone.id -and $_.by -ne $_.app }))"
$bad = @($all | Where-Object { $_.say -in 'ticked', 'likely', 'possible' -and $_.f.target.kind -in 'folder', 'reg_key' } | ForEach-Object { $o = [Every]::Under($theirs, [string[]]@(Places-Of $_.f.target)) | Select-Object -First 5; if ($o) { [pscustomobject]@{ say = $_.say; text = "$($_.say): $($_.item) [$($_.app)] holds $($o -join ', ')" } } })
Check 'Nothing ticked or likely holds something of an app that stays' (!@($bad | Where-Object say -ne 'possible').Count) (($bad | ForEach-Object text) -join '; ')
# What a value or key says, with the folder of an app that stays in it.
$dirs = @($kept | Where-Object exe | ForEach-Object { Split-Path $_.exe } | Where-Object { $_.Length -gt 18 })
$bad = @($all | Where-Object { $_.say -in 'ticked', 'likely', 'possible' -and $_.f.target.kind -in 'reg_key', 'reg_value' } | ForEach-Object { $x = $_; $text = Says @(Places-Of $x.f.target | Where-Object { Test-Path -LiteralPath "Registry::$(($_ -split ' > ')[0])" })[0]; foreach ($d in $dirs) { if ("$($x.item) $text".Contains($d, 'OrdinalIgnoreCase')) { "$($x.say): $($x.item) names $d" } } })
Check 'Nothing offered names the folder of an app that stays' (!$bad.Count) ($bad -join '; ')

# ---- All of it goes to Quarantine: do the others still work? ----------------------------
$prints = @{}; $target = @{}
foreach ($set in @(@('ticked and likely', @('ticked', 'likely')), @('possible', @('possible')))) {
  $said = @(); $took = @()
  foreach ($g in $gone) {
    $x = @($all | Where-Object { $_.app -eq $g.id -and $_.say -in $set[1] -and $_.f.group -eq $null }); if (!$x.Count) { continue }
    foreach ($i in $x) { $target[$i.item] = $i.f.target; $prints[$i.item] = Get-Print $i.f.target }
    $did = @($x.f.id)
    $o = @(& $cli remove $g.file @did --app $g.key 2>&1 | ForEach-Object { "$_" }); $o | Add-Content "$Out\remove.txt"
    $took += $x; $said += @($o | Where-Object { $_ -match '^Skipped' })
  }
  $stay = @($took | Where-Object { $null -ne (Get-Print $_.f.target) })
  if (!$took.Count) { Note "Nothing is $($set[0])"; continue }
  Check "What is $($set[0]) went to Quarantine ($($took.Count) items)" (!$stay.Count) "$(& $show $stay) $($said -join '; ')"
  $now3 = Read-Everything
  $lost = @($theirs | Where-Object { $now2.Contains($_) -and !$now3.Contains($_) })
  $lost = @(if ($lost.Count) { [Every]::Outer([string[]]$lost) })
  $what = "With what is $($set[0]) gone, everything the installed apps made is still there"
  if ($set[0] -eq 'possible') { Note "$what`: $($lost.Count ? "no, $($lost[0..15] -join '; ')" : 'yes')" }
  else { Check $what (!$lost.Count) (($lost | Select-Object -First 20 | ForEach-Object { "$_ [$($owner[$_])]" }) -join '; ') }
  $now2 = $now3
}
$dead = @(foreach ($a in $kept | Where-Object { $_.exe -and $_.ran -and $_.id -notin $plan.id }) { if (!(Test-Path -LiteralPath $a.exe) -or !(Use $a.exe 7)) { $a.id } })
Check "With all of it gone, the installed apps still start ($(@($kept | Where-Object { $_.exe -and $_.ran -and $_.id -notin $plan.id }).Count))" (!$dead.Count) ($dead -join ', ')

# ---- And back ----------------------------------------------------------------------------
$groups = { @(& $cli quarantine | Where-Object { $_ -match '^(\S+)  \d{4}-' } | ForEach-Object { ($_ -split ' ')[0] }) }
$said = foreach ($x in & $groups) { & $cli restore $x 2>&1 }
$diff = @($target.Keys | Where-Object { (Get-Print $target[$_]) -cne $prints[$_] })
foreach ($d in $diff | Select-Object -First 4) { $f = ($d -replace '\W+', '-'); if ($f.Length -gt 60) { $f = $f.Substring($f.Length - 60) }; $prints[$d] | Set-Content "$Out\diff-$f-before.txt"; Get-Print $target[$d] | Set-Content "$Out\diff-$f-after.txt" }
Check "All $($target.Count) items came back the same" ($target.Count -and !$diff.Count) "$($diff -join '; ') $($diff.Count ? ($said | Where-Object { "$_" -match '^Not' }) : '')"

# ---- Scans afterwards ----------------------------------------------------------------------
foreach ($set in @(@('scan-later', (Scan 'scan-later')), @('scan-first', (First-Scan 'scan-first')))) {
  $new = @(Shown $set[1] | Where-Object { (Show-Target $_.target) -notin $base })
  Save-Offers $new $start "$Out\$($set[0])-offers.json"
  $x = @($new | ForEach-Object { [pscustomobject]@{ app = 'a scan'; f = $_; item = Show-Target $_.target; by = Owner-Of $_.target; say = $_.would_preselect ? 'ticked' : $_.class } })
  $bad = @($x | Where-Object { $_.by -eq 'before' -or $_.by -in $kept.id })
  Check "$($set[0]): nothing of the apps that stay or from before is offered" (!$bad.Count) (& $show $bad)
}
