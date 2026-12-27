# Apps with alike names, some installed and some gone. Names are compared by whole
# words since a5cc766, which holds back less, so the last build before that scans
# the same machine too and every difference is listed.
$old = (Resolve-Path "$OldDist\residue-cli-staging.exe").Path
$ids = @((Get-Content "$here\names.json" -Raw | ConvertFrom-Json).groups.$Case)
$n0 = First-Scan 'scan-0-new'; $o0 = First-Scan 'scan-0-old' $old
$names = { param($r) @(Shown $r | ForEach-Object { Show-Target $_.target }) }
$base = & $names $n0; $baseOld = & $names $o0
Note "On the machine as it came, only the new build shows: $(($base | Where-Object { $_ -notin $baseOld }) -join '; ')"
Note "On the machine as it came, only the old build shows: $(($baseOld | Where-Object { $_ -notin $base }) -join '; ')"

# ---- Install and use, noting which app made what ------------------------------
$classes0 = Class-Keys
$start = Snap; $snap = $start; $owner = @{}; $there = @()
$links = { @(Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:APPDATA\Microsoft\Windows\Start Menu" -Recurse -Filter *.lnk -ErrorAction SilentlyContinue | ForEach-Object FullName) }
foreach ($id in $ids) {
  $before = & $links; $entries = @(Get-Entries | ForEach-Object PSPath)
  if (!(Installs $id)) { Note "Could not be installed here: $id"; continue }
  $new = @(& $links | Where-Object { $_ -notin $before })
  $exe = $new | ForEach-Object { $shell.CreateShortcut($_).TargetPath } | Where-Object { $_ -like '*.exe' -and $_ -notmatch 'unins|help|report|update|console|cmd\.exe|safe' -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
  $ran = $exe ? (Use $exe) : 0
  $made = @(Get-Entries | Where-Object { $_.PSPath -notin $entries })
  $now = Snap
  foreach ($x in New-Since $now $snap) { if ($x.path -notmatch 'Residue') { $owner[$x.path] = $id } }
  $snap = $now
  $there += [pscustomobject]@{ id = $id; exe = $exe; entries = @($made.PSPath); name = ($made.DisplayName -join ', ') }
  Write-Host "$id`: $($made.DisplayName -join ', '); started $exe, $ran programs"
}
Check 'Most of the apps were installed' ($there.Count -ge $ids.Count * 0.5) "$($there.Count) of $($ids.Count)"
# The app that made an item, by the longest path that is known.
function Owner-Of($t) {
  $p = Place $t
  while ($p) { if ($owner.ContainsKey($p)) { return $owner[$p] }; $i = $p.LastIndexOf('\'); if ($i -lt 3) { break }; $p = $p.Substring(0, $i) }
}
function Compare-Builds($new, $old, $what) {
  $n = & $names $new; $o = & $names $old
  $more = @(Shown $new | Where-Object { (Show-Target $_.target) -notin $o -and (Show-Target $_.target) -notin $base })
  $less = @(Shown $old | Where-Object { (Show-Target $_.target) -notin $n -and (Show-Target $_.target) -notin $baseOld })
  Note "$what, only the new build shows: $(($more | ForEach-Object { "$($_.class) $(Show-Target $_.target) [made by $(Owner-Of $_.target)] $(($_.evidence | Where-Object kind -eq 'similar_name').detail)" }) -join '; ')"
  Note "$what, only the old build shows: $(($less | ForEach-Object { "$($_.class) $(Show-Target $_.target) [made by $(Owner-Of $_.target)]" }) -join '; ')"
  $more
}
$fresh = { param($r) @(Shown $r | Where-Object { (Show-Target $_.target) -notin $base }) }

# ---- All of them installed -------------------------------------------------------
$n1 = First-Scan 'scan-1-new'; $o1 = First-Scan 'scan-1-old' $old
$bad = & $fresh $n1
Check "With $($there.Count) apps installed, a first scan offers nothing of them" (!$bad.Count) (($bad | ForEach-Object { "$($_.class): $(Show-Target $_.target) [made by $(Owner-Of $_.target)]" }) -join '; ')
Compare-Builds $n1 $o1 'All installed' | Out-Null
$h1 = Scan 'scan-1-remembered'
$bad = & $fresh $h1
Check 'The scan that remembers offers nothing of them either' (!$bad.Count) (List $bad)

# ---- Every second one gone ---------------------------------------------------------
$gone = @(); $kept = @()
for ($i = 0; $i -lt $there.Count; $i++) {
  $a = $there[$i]
  if ($i % 2 -and $a.entries.Count) {
    if (!(Uninstalls $a.id $a.entries)) { Note "$($a.id) is still in Installed apps after its uninstaller"; $kept += $a } else { $gone += $a }
  } else { $kept += $a }
}
Start-Sleep 5
Note "Gone: $($gone.id -join ', '). Still installed: $($kept.id -join ', ')"
$snap2 = Snap
$n2 = First-Scan 'scan-2-new'; $o2 = First-Scan 'scan-2-old' $old
Copy-Item "$data\history.json" "$tmp\history.json"
$h2 = Scan 'scan-2-remembered'
foreach ($set in @(@('a first scan', $n2), @('the scan that remembers', $h2))) {
  $wrong = @(& $fresh $set[1] | Where-Object { (Owner-Of $_.target) -in $kept.id })
  Check "With half of them gone, $($set[0]) offers nothing of the $($kept.Count) others" (!$wrong.Count) (($wrong | ForEach-Object { "$($_.class): $(Show-Target $_.target) [made by $(Owner-Of $_.target)]" }) -join '; ')
  # A folder with the gone app's name in which an installed one keeps its things too.
  $shared = @(& $fresh $set[1] | Where-Object { $p = $_.target.path; $p -and ($owner.Keys | Where-Object { $owner[$_] -in $kept.id -and $_.StartsWith("$p\", 'OrdinalIgnoreCase') }) })
  Check "$($set[0]): no offered folder holds something of an installed app" (!$shared.Count) (($shared | ForEach-Object { $p = $_.target.path; "$($_.class): $p, used by $(($owner.Keys | Where-Object { $owner[$_] -in $kept.id -and $_.StartsWith("$p\", 'OrdinalIgnoreCase') } | ForEach-Object { $owner[$_] } | Select-Object -Unique) -join ', '); reasons to keep it: $(($_.evidence | Where-Object kind -in 'recently_changed', 'similar_name').detail -join ', ')" }) -join '; ')
  $before = @(& $fresh $set[1] | Where-Object { (!(Owner-Of $_.target) -and (Is-In $start $_.target)) -or (Was-Class $classes0 $_.target) })
  Check "$($set[0]): nothing that was there before the apps is newly offered" (!$before.Count) (List $before)
}
$more = Compare-Builds $n2 $o2 'Half gone, first scan'
$unsure = @($more | Where-Object { $_.evidence.kind -contains 'similar_name' })
Check 'What only looks like an installed app is never selected or called safe' (!@(Shown $h2 | Where-Object { $_.evidence.kind -contains 'similar_name' -and ($_.would_preselect -or $_.class -eq 'proof') }).Count) "$($unsure.Count) with a similar name"
# Left, but not shown: held back by whom?
$left = @($owner.Keys | Where-Object { $owner[$_] -in $gone.id } | Where-Object { $p = $_; ($snap2.Keys | Where-Object { $snap2[$_].ContainsKey($p) }) })
$left = @($left | Where-Object { $p = $_; !($left | Where-Object { $_ -ne $p -and $p.StartsWith("$_\", 'OrdinalIgnoreCase') }) })
$hidden = { param($r) $at = @($r.findings | ForEach-Object { Place $_.target }); @($left | Where-Object { $p = $_; !($at | Where-Object { $_ -eq $p -or $_.StartsWith("$p\", 'OrdinalIgnoreCase') -or $p.StartsWith("$_\", 'OrdinalIgnoreCase') }) }) }
Note "Left by the gone apps: $($left.Count). Not in the first scan: $(((& $hidden $n2) | ForEach-Object { "$_ [$($owner[$_])]" }) -join '; ')"
Note "Not in the old build's first scan: $(((& $hidden $o2) | ForEach-Object { "$_ [$($owner[$_])]" }) -join '; ')"
Note "Not in the scan that remembers: $(((& $hidden $h2) | ForEach-Object { "$_ [$($owner[$_])]" }) -join '; ')"

# ---- Take all of it away: do the others still work? ----------------------------------
$items = @(Offered $h2 | Where-Object { (Show-Target $_.target) -notin $base -and (Owner-Of $_.target) -in $gone.id })
$keptPaths = @($owner.Keys | Where-Object { $owner[$_] -in $kept.id })
$script:while_away = {
  $s = Snap
  $lost = @($keptPaths | Where-Object { $p = $_; ($snap2.Keys | Where-Object { $snap2[$_].ContainsKey($p) }) -and !($s.Keys | Where-Object { $s[$_].ContainsKey($p) }) })
  Check 'With that gone, everything the installed apps made is still there' (!$lost.Count) (($lost | ForEach-Object { "$_ [$($owner[$_])]" }) -join '; ')
  $dead = @(foreach ($a in $kept | Where-Object exe) { if (!(Test-Path -LiteralPath $a.exe) -or !(Use $a.exe 7)) { $a.id } })
  Check "With that gone, the installed apps still start ($(@($kept | Where-Object exe).Count))" (!$dead.Count) ($dead -join ', ')
}
if ($items.Count) { Move-And-Back "$Out\scan-2-remembered.json" $items 'What the gone apps left' }

# ---- The loosened part itself: a name that goes on in the middle of a word --------------
# "Kritahub" was held back for Krita before. Now it may be listed, but only as a
# possible leftover that says so and is never selected, however old it is.
$made = @{}
foreach ($a in $kept) {
  $n = ("$($a.name)" -split ',')[0] -replace '\s*[\(\d].*$', '' -replace '[^\p{L}]', ''
  if ($n.Length -lt 4) { continue }
  $p = "$env:LOCALAPPDATA\$($n)hub"
  if (Test-Path $p) { continue }
  New-Item -ItemType Directory $p | Out-Null; Set-Content "$p\state.dat" 'made up'
  foreach ($x in "$p\state.dat", $p) { (Get-Item $x).LastWriteTime = (Get-Date).AddDays(-400); (Get-Item $x).CreationTime = (Get-Date).AddDays(-400) }
  $made[$p] = $a.id
}
foreach ($set in @(@('new', (First-Scan 'scan-3-new')), @('old', (First-Scan 'scan-3-old' $old)))) {
  $got = @($set[1].findings | Where-Object { $_.target.path -and $made.ContainsKey($_.target.path) })
  if ($set[0] -eq 'old') { Note "The old build lists $($got.Count) of the $($made.Count) folders with such a name"; continue }
  $bad = @($got | Where-Object { !$_.protected -and ($_.class -ne 'weak' -or $_.would_preselect -or $_.evidence.kind -notcontains 'similar_name') })
  Check "A name that goes on in the middle of an installed app's word is at most a possible leftover, and says why to keep it" (!$bad.Count) "$($got.Count) of $($made.Count) listed: $(($got | ForEach-Object { "$($_.class) $(Split-Path $_.target.path -Leaf): $(($_.evidence | Where-Object kind -eq 'similar_name').detail)" }) -join '; ')"
}
$made.Keys | ForEach-Object { Remove-Item -LiteralPath $_ -Recurse -Force }
