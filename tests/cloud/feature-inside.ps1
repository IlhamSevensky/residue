# What is inside a folder, and moving only its cache, with a real app: VSCodium is
# used, uninstalled, cleaned of its cache alone and then installed again.
$dir = "$env:APPDATA\VSCodium"
if (!(Installs 'VSCodium.VSCodium')) { throw 'VSCodium could not be installed' }
$exe = @("$env:LOCALAPPDATA\Programs\VSCodium\VSCodium.exe", "$env:ProgramFiles\VSCodium\VSCodium.exe" | Where-Object { Test-Path $_ })[0]
New-Item -ItemType Directory -Force "$dir\User" | Out-Null
$mine = '{ "workbench.colorTheme": "Abyss", "editor.fontSize": 19 }'
Set-Content "$dir\User\settings.json" $mine -NoNewline
$doc = "$env:USERPROFILE\Documents\story.md"; New-Item -ItemType Directory -Force (Split-Path $doc) | Out-Null; Set-Content $doc '# A made-up story'
foreach ($i in 1..2) { Use $exe 20 "`"$doc`"" | Out-Null }
Scan 'scan-0-installed' | Out-Null
Check 'VSCodium was uninstalled' (Uninstalls 'VSCodium.VSCodium')
Start-Sleep 4
# A document inside one of its caches: that cache must not be offered.
$odd = @(Get-ChildItem $dir -Directory | Where-Object Name -match '^(CachedData|CachedProfilesData|Code Cache)$')[0]
if ($odd) { Set-Content "$($odd.FullName)\letter.docx" 'a made-up letter'; Note "Put a document into $($odd.Name)" }
$r = Scan 'scan-1-gone'
$f = @(Shown $r | Where-Object { $_.target.path -eq $dir })[0]
Check 'Its data folder is found' ([bool]$f) "$($f.class), $($f.size_bytes) bytes"
$in = $f.contents.inside
$cache = @($in.cache_folders)
Note "Inside: cache $($in.cache), settings and sign-in $($in.settings), personal $($in.personal), all $($f.size_bytes) bytes. Caches: $(($cache.path | ForEach-Object { $_.Substring($dir.Length + 1) }) -join ', ')"
Check 'It has caches, and settings beside them' ($cache.Count -gt 1 -and $in.settings -gt 0)
$sum = { param($p) (Get-ChildItem -LiteralPath $p -Recurse -File -Force | Measure-Object Length -Sum).Sum }
Check 'The sizes are true' ($f.size_bytes -eq (& $sum $dir) -and !@($cache | Where-Object { $_.bytes -ne (& $sum $_.path) }).Count) "$($f.size_bytes) and $(& $sum $dir)"
if ($odd) { Check 'The cache with a document in it is not offered as a cache' ($odd.FullName -notin $cache.path) }
$names = '^(settings\.json|state\.vscdb.*|Cookies.*|Preferences|Local State|storage\.json|.*\.md)$'
$risky = @($cache | ForEach-Object { Get-ChildItem -LiteralPath $_.path -Recurse -File -Force } | Where-Object Name -match $names)
Check 'No settings, sign-in or notes are in what is called a cache' (!$risky.Count) ($risky.FullName -join '; ')

# ---- In the app -------------------------------------------------------------------
$prints = @{}; foreach ($c in $cache) { $prints[$c.path] = (Get-FolderPrint $c.path) -join "`n" }
$rest = { @(Get-ChildItem -LiteralPath $dir -Recurse -File -Force | Where-Object { $p = $_.FullName; !($cache | Where-Object { $p.StartsWith("$($_.path)\", 'OrdinalIgnoreCase') }) } | Sort-Object FullName | ForEach-Object { "$($_.FullName) $((Get-FileHash -LiteralPath $_.FullName).Hash)" }) -join "`n" }
$was = & $rest
Open-Video 'residue-only-the-cache'
Say 'An app that is gone' 'VSCodium was used and uninstalled. Its settings and its cache are still here.' 3000
Start-App $gui
Press-Scan
Say 'What is inside' 'Cache, settings and sign-in, personal files, other data.' 800
if ($f.class -eq 'weak') { Press-Near (($f.size_bytes ?? 0) -lt 1MB ? 'Other possible leftovers' : 'Possible leftovers') 'Show' }
$same = @(Offered $r | Where-Object { $_.class -eq $f.class -and $_.app_guess -eq $f.app_guess })
$pill = @{ strong = 'Likely leftover'; weak = 'Possible leftover' }[$f.class]
if ($same.Count -gt 1) { Press-Near $f.app_guess 'Show details' -pill $pill; Press-Near $dir 'View details' } else { Press-Near $f.app_guess 'View details' -pill $pill }
Await "What's inside" | Out-Null
Wait 1500; Shot '1-inside'
Check 'The app names the kinds' ((Has '^Cache') -and (Has '^Settings and sign-in')) ((Names | Where-Object { $_ -match 'B$|cache|ettings' } | Select-Object -Unique) -join ' | ')
Say 'Only the cache' 'The rest stays where it is.' 500
$c = @($win.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.Name -like 'Only the cache*' })[0]
Click-At $c; Shot '2-only-the-cache'; Wait 1200
Press-Fixed 'Select for removal'
Tick-All @()
# Whatever else was selected at first stays out of this.
$n = Review-Button
Note "Review button after that: $n"
Move-Them '3'
$left = @($cache | Where-Object { Test-Path -LiteralPath $_.path })
Check "All $($cache.Count) caches are in Quarantine" (!$left.Count) ($left.path -join '; ')
Check 'Everything else in the folder is still there, unchanged' ((& $rest) -ceq $was)
Say 'Undo' 'It goes back the same.' 300
Press-Fixed 'Undo'
for ($i = 0; $i -lt 80 -and @(Quarantined | Where-Object state -eq 'moved').Count; $i++) { Wait 250 }
Wait 1500; Shot '4-undone'
$diff = @($cache | Where-Object { ((Get-FolderPrint $_.path) -join "`n") -cne $prints[$_.path] })
Check 'After Undo every cache is back the same' (!$diff.Count) ($diff.path -join '; ')
Say 'Done' 'The settings were never touched.' 1500
Stop-Recording; Stop-Process -Id $app.Id -Force; $script:app = $null; Wait 500

# ---- The command line, then the app comes back ---------------------------------------
$said = (& $cli remove "$Out\scan-1-gone.json" $f.id --only-cache 2>&1) -join "`n"
Check 'The command line moves only the cache too' (!@($cache | Where-Object { Test-Path -LiteralPath $_.path }).Count -and (& $rest) -ceq $was) (($said -split "`n" | Where-Object { $_ -match 'Skipped' }) -join '; ')
Check 'VSCodium was installed again' (Installs 'VSCodium.VSCodium')
Use $exe 20 "`"$doc`"" | Out-Null
Check 'It still has its settings' ((Get-Content "$dir\User\settings.json" -Raw) -eq $mine)
Check 'It made new caches' (@($cache | Where-Object { Test-Path -LiteralPath $_.path }).Count -gt 0)
$g = $said -match 'In quarantine as (\S+)' ? $Matches[1] : ''
$new = @{}; foreach ($c in $cache) { if (Test-Path -LiteralPath $c.path) { $new[$c.path] = @(Get-ChildItem -LiteralPath $c.path -Recurse -File -Force).Count } }
$said = (& $cli restore $g 2>&1) -join '; '
Check 'Old caches never replace the new ones of the installed app' (!@($new.Keys | Where-Object { @(Get-ChildItem -LiteralPath $_ -Recurse -File -Force).Count -lt $new[$_] }).Count) $said
