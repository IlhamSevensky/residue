# The caches of developer tools: listed apart, never selected, and the tools work
# without them. The tools come with the machine.
$work = (New-Item -ItemType Directory -Force "$tmp\projects\node", "$tmp\projects\rust\src", "$tmp\projects\dotnet", "$tmp\projects\go", "$tmp\projects\maven")[0].Parent.FullName
$u = $env:USERPROFILE; $l = $env:LOCALAPPDATA
# The runner points some tools at other places than a person's PC does.
foreach ($v in 'npm_config_cache', 'NPM_CONFIG_CACHE', 'PIP_CACHE_DIR', 'CARGO_HOME', 'GOMODCACHE', 'GOCACHE', 'GOPATH', 'NUGET_PACKAGES', 'GRADLE_USER_HOME') { if (Test-Path "env:$v") { Note "$v was set to another folder; unset for this test"; Remove-Item "env:$v" } }
npm config set cache "$l\npm-cache" --location=user 2>&1 | Out-Null
$tools = @(
  @{ name = 'npm'; at = "$l\npm-cache"; run = { Set-Location "$work\node"; Remove-Item node_modules -Recurse -Force -ErrorAction SilentlyContinue; Set-Content package.json '{"name":"tidepool","version":"1.0.0","dependencies":{"typescript":"5.6.3"}}'; npm install --no-audit --no-fund 2>&1 | Out-Null; Test-Path 'node_modules\typescript\package.json' } }
  @{ name = 'pip'; at = "$l\pip\cache"; run = { Set-Location $work; Remove-Item wheels -Recurse -Force -ErrorAction SilentlyContinue; python -m pip download --no-deps -d wheels numpy 2>&1 | Out-Null; [bool](Get-ChildItem wheels -Filter *.whl -ErrorAction SilentlyContinue) } }
  @{ name = 'Cargo'; at = "$u\.cargo\registry"; run = { Set-Location "$work\rust"; Set-Content Cargo.toml "[package]`nname = `"tidepool`"`nversion = `"0.1.0`"`nedition = `"2021`"`n[dependencies]`nwindows-sys = `"0.59`""; Set-Content src\main.rs 'fn main() {}'; cargo fetch 2>&1 | Out-Null; $LASTEXITCODE -eq 0 } }
  @{ name = 'NuGet packages'; at = "$u\.nuget\packages"; run = { Set-Location "$work\dotnet"; if (!(Test-Path tidepool.csproj)) { dotnet new console -n tidepool -o . 2>&1 | Out-Null; dotnet add package Humanizer.Core 2>&1 | Out-Null }; Remove-Item obj -Recurse -Force -ErrorAction SilentlyContinue; dotnet restore 2>&1 | Out-Null; $LASTEXITCODE -eq 0 -and (Test-Path "$u\.nuget\packages\humanizer.core") } }
  @{ name = 'Go modules'; at = "$u\go\pkg\mod"; run = { Set-Location "$work\go"; Set-Content go.mod "module tidepool`n`ngo 1.21`n"; Set-Content main.go "package main`nimport `"rsc.io/quote`"`nfunc main() { println(quote.Hello()) }"; go mod tidy 2>&1 | Out-Null; go build -o t.exe . 2>&1 | Out-Null; Test-Path t.exe } }
)
$used = @(foreach ($t in $tools) { $ok = & $t.run; Set-Location $here; if ($ok -and (Test-Path -LiteralPath $t.at)) { $t } else { Note "Not tested, $($t.name) did not work here or keeps its cache elsewhere" } })
# What must not be called a cache: Maven's repository and downloaded models.
foreach ($d in "$u\.m2\repository\org\tidepool", "$u\.ollama\models\blobs", "$u\.cargo\git\checkouts") { New-Item -ItemType Directory -Force $d | Out-Null; Set-Content "$d\own work.jar" 'made up' }
$r = Scan 'scan-1'
$group = @($r.findings | Where-Object { $_.group })
Note "Listed as developer caches: $(($group | ForEach-Object { "$($_.app_guess) $($_.target.path) $([math]::Round($_.size_bytes / 1MB)) MB" }) -join '; ')"
Check "The caches of $($used.name -join ', ') are in the group" ($used.Count -ge 3 -and !@($used | Where-Object { $_.at -notin $group.target.path }).Count) (($used | Where-Object { $_.at -notin $group.target.path } | ForEach-Object at) -join '; ')
Check 'Nothing in the group is selected' (!@($group | Where-Object would_preselect).Count)
$bad = @(Shown $r | Where-Object { $_.target.path -match '\\\.m2|\\\.ollama|\\\.cargo\\git|\\\.cargo$' })
Check "Maven's repository, models and Cargo's git copies are not offered" (!$bad.Count) (List $bad)
$bad = @(Shown $r | Where-Object { !$_.group -and ($p = $_.target.path) -and ($used.at | Where-Object { $_.StartsWith($p, 'OrdinalIgnoreCase') }) })
Check 'No cache is also called a leftover' (!$bad.Count) (List $bad)

# ---- In the app: a group of its own, nothing ticked -----------------------------
Open-Video 'residue-developer-caches'
Say 'Developer caches' 'npm, pip, Cargo and others keep copies of what they download. They are not leftovers.' 1500
Start-App $gui
Press-Scan; Shot '1-results'
Say 'A group of their own' 'With their size. Nothing in it is selected for you.' 500
Into-View { All 'Developer caches' | Select-Object -First 1 } 'the group' | Out-Null
Wait 1500; Shot '2-group'
try { Press-Near 'Developer caches' 'Show' } catch { Note "The group has no Show button: $_" }
Wait 1500; Shot '3-group-open'
Check 'The app shows the group' ([bool](All 'Developer caches').Count)
Stop-Recording; Stop-Process -Id $app.Id -Force; $script:app = $null; Wait 500

# ---- Away: the tools fill them again; then what does a restore do? ------------------
$items = @($group | Where-Object { $_.target.path -in $used.at })
$prints = @{}; foreach ($f in $items) { $prints[$f.target.path] = Get-Print $f.target }
$ids = @($items.id)
$said = (& $cli remove "$Out\scan-1.json" @ids 2>&1) -join "`n"
$stay = @($items | Where-Object { Test-Path -LiteralPath $_.target.path })
Check "All $($items.Count) caches moved to Quarantine" ($items.Count -and !$stay.Count) "$(List $stay) $(($said -split "`n" | Where-Object { $_ -match '^Skipped' }) -join '; ')"
$g = $said -match 'In quarantine as (\S+)' ? $Matches[1] : ''
foreach ($t in $used) { $ok = & $t.run; Set-Location $here; Check "Without its cache, $($t.name) works and fills it again" ($ok -and (Test-Path -LiteralPath $t.at)) }
$filled = @{}; foreach ($t in $used) { $filled[$t.at] = @(Get-ChildItem -LiteralPath $t.at -Recurse -File -Force).Count }
$said = (& $cli restore $g 2>&1) -join "`n"
$code = $LASTEXITCODE
$hurt = @($used | Where-Object { @(Get-ChildItem -LiteralPath $_.at -Recurse -File -Force).Count -lt $filled[$_.at] })
Check 'Restoring over the new caches loses nothing and says so' ($code -ne 0 -and !$hurt.Count -and $said -match 'Not restored') $said
foreach ($t in $used) { Remove-Item -LiteralPath $t.at -Recurse -Force }
$said = (& $cli restore $g 2>&1) -join "`n"
$diff = @($items | Where-Object { (Get-Print $_.target) -cne $prints[$_.target.path] })
Check 'With the new ones out of the way, the old caches come back the same' (!$diff.Count) "$(List $diff) $($diff.Count ? $said : '')"
