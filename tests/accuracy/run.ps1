# One made-up story on a throwaway Windows machine: what Residue says about everything that
# was planted, at five moments. See docs/accuracy.md. It changes the machine, so it only runs
# on GitHub's.
#
# Fails when a trap is offered as more than a possible leftover, when anything is offered while
# nothing was uninstalled, when something nobody planted is offered, when a trap goes with a
# removal, when something doesn't come back the same, and when any answer differs from expected/.
param(
  [Parameter(Mandatory)][string]$Cli,
  [Parameter(Mandatory)][string]$Story,
  # plain: installed before Residue. recorded: Residue recorded the setup.
  [ValidateSet('plain', 'recorded')][string]$How = 'plain')
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This changes the machine. It only runs on a GitHub runner.' }
. "$PSScriptRoot\stories.ps1"
$PSNativeCommandUseErrorActionPreference = $false
$s = $stories[$Story]; if (!$s) { throw "no story $Story" }
$app = $s.app
$faults = [System.Collections.Generic.List[string]]::new()
function Fault($text) { $faults.Add($text); Write-Host "FAULT  $text" }

# ---- Reports -------------------------------------------------------------------------
# How each thing is known to a report: kind|path, in small letters.
function Id($kind, $path, $name) { ("$kind|$path" + ($name -or $kind -eq 'val' ? "|$name" : '')).ToLower() -replace '^key\|hk..\\software\\wow6432node\\classes', 'key|hklm\software\classes' }
function Id-OfFinding($f) {
  $t = $f.target
  switch ($t.kind) {
    { $_ -in 'folder', 'file', 'shortcut' } { Id 'path' $t.path }
    'reg_key' { Id 'key' "$($t.hive)\$($t.key)" } 'reg_value' { Id 'val' "$($t.hive)\$($t.key)" $t.name }
    'service' { Id 'svc' $t.name } 'task' { Id 'task' $t.path.TrimStart('\') }
    default { throw "a kind of thing this test doesn't know: $($t.kind)" }
  }
}
$rules = 'HKLM\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules'
$machine = 'HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
function Id-OfItem($i) {
  switch ($i.kind) {
    { $_ -in 'dir', 'file' } { Id 'path' $i.path } 'key' { Id 'key' $i.path } 'val' { Id 'val' $i.path $i.name }
    'fw' { Id 'val' $rules $i.path } 'path' { Id 'val' $machine 'Path' } default { Id $i.kind $i.path }
  }
}
$rank = @{ ticked = 5; likely = 4; possible = 3; view = 2; held = 1; none = 0 }
function Answer($f) { $f.protected ? 'held' : $f.view_only ? 'view' : $f.would_preselect ? 'ticked' : $f.class -eq 'weak' ? 'possible' : 'likely' }
# A thing in a folder or key that is offered is offered as well.
function Covers($id, $me) { $id -eq $me -or $me.StartsWith("$id\") -or $me.StartsWith("$id|") -or $me.StartsWith(($id -replace '^key', 'val') + '|') }
function Read-Report($file) { (Get-Content $file -Raw | ConvertFrom-Json -Depth 40).findings }
function Scan($name) {
  & $Cli scan --out "$tmp\$name.json" | Out-Null; if ($LASTEXITCODE) { throw "the scan failed: $name" }
  Read-Report "$tmp\$name.json"
}
$answers = [ordered]@{}
function Judge($moment, $findings) {
  $found = foreach ($f in $findings) { [pscustomobject]@{ id = Id-OfFinding $f; say = Answer $f; f = $f } }
  $offered = @($found | Where-Object { $rank[$_.say] -ge $rank.possible -and !$_.f.group })
  $planted = @(foreach ($i in $items) {
    $me = Id-OfItem $i; $me
    $hit = $found | Where-Object { Covers $_.id $me } | Sort-Object { -$rank[$_.say] } | Select-Object -First 1
    $say = $hit ? $hit.say : 'none'
    $why = $hit ? (($hit.f.evidence.detail + @("$($hit.f.protected)$($hit.f.view_only)")) -join ' / ') : ''
    if ($moment -eq 'installed') { if ($rank[$say] -ge $rank.possible) { Fault "While it is installed, '$($i.id)' is $($say): $why" }; continue }
    $line = "$($i.trap ? 'trap' : 'left')`t$($i.id)"
    if (!$answers.Contains($line)) { $answers[$line] = [ordered]@{} }
    $answers[$line][$moment] = $say
    if ($i.trap -and $rank[$say] -gt $rank.possible) { Fault "$($moment): the trap '$($i.id)' is $($say): $why" }
    Write-Host "SAID   $moment`t$say`t$line`t$why"
  })
  foreach ($x in $offered) {
    if ($x.id -notin $own -and !($planted | Where-Object { Covers $x.id $_ })) { Fault "$($moment): nobody planted $($x.id), and it is $($x.say)" }
  }
}

# ---- Moving and putting back ---------------------------------------------------------
# What a planted thing holds, as text.
function Holds($i) {
  switch ($i.kind) {
    { $_ -in 'dir', 'file' } { if (Test-Path -LiteralPath $i.path) { 'there'; Get-ChildItem -LiteralPath $i.path -Recurse -Force -File -ErrorAction SilentlyContinue | Sort-Object FullName | ForEach-Object { "$($_.FullName) $((Get-FileHash -LiteralPath $_.FullName).Hash)" } } }
    'key' { $f = "$tmp\key.reg"; Remove-Item $f -ErrorAction SilentlyContinue; reg.exe export (Long $i.path) $f /y 2>&1 | Out-Null; if (Test-Path $f) { Get-Content $f } }
    'val' { $v = [Microsoft.Win32.Registry]::GetValue((Long $i.path), $i.name, $null); if ($null -ne $v) { "value $v" } }
    'fw' { [Microsoft.Win32.Registry]::GetValue((Long $rules), $i.path, $null) }
    'svc' { Get-Service $i.path -ErrorAction SilentlyContinue | ForEach-Object { "$($_.DisplayName) $($_.BinaryPathName) $($_.StartType)" } }
    # Windows writes the permissions of a task that comes back out in full.
    'task' { (Export-ScheduledTask $i.path -ErrorAction SilentlyContinue) -split "`r?`n" -notmatch '<SecurityDescriptor>' }
    'path' { [Microsoft.Win32.Registry]::GetValue((Long $machine), 'Path', $null) }
  }
}
function Look { $all = @{}; foreach ($n in 0..($items.Count - 1)) { $all[$n] = @(Holds $items[$n]) -join "`n" }; $all }
# Moves everything that is ticked or likely to Quarantine, and puts it back.
function Move-AndBack($report, $id) {
  $take = @(Read-Report $report | Where-Object { $rank[(Answer $_)] -gt $rank.possible })
  if (!$take) { return }
  $before = Look
  $out = @(& $Cli remove $report @($take.id) --app $id 2>&1 | ForEach-Object { "$_" })
  $out | Where-Object { $_ -match '^Skipped' } | ForEach-Object { Fault "Not moved: $_" }
  $group = "$($out -match '^In quarantine as ')" -replace '^In quarantine as ', ''
  if (!$group) { Fault "Nothing was moved: $($out -join ' / ')"; return }
  $during = Look; $moved = 0
  foreach ($n in $before.Keys) { if ($before[$n] -and $before[$n] -ne $during[$n]) { $moved++; if ($items[$n].trap) { Fault "The trap '$($items[$n].id)' changed with the removal" } } }
  & $Cli restore $group 2>&1 | Where-Object { "$_" -match '^Not restored' } | ForEach-Object { Fault "$_" }
  $after = Look
  foreach ($n in $before.Keys) {
    if ($before[$n] -eq $after[$n]) { continue }
    Fault "'$($items[$n].id)' is different after it was restored"
    Compare-Object ($before[$n] -split "`n") ($after[$n] -split "`n") | Select-Object -First 6 | ForEach-Object { Write-Host "         $($_.SideIndicator) $($_.InputObject)" }
  }
  Write-Host "MOVED  $($take.Count) lines, $moved planted things, and restored them"
}

# ---- The story -----------------------------------------------------------------------
# What the machine itself left behind before anything was planted.
$own = @(Scan 'before' | ForEach-Object { Id-OfFinding $_ })
& $s.around
if ($app) {
  if ($How -eq 'plain') { Part $app 'Setup'; Part $app 'First' }
  else {
    $exe = "$up\Downloads\setup-of-the-story.exe"
    Build $exe "class P { static int Main() { var i = new System.Diagnostics.ProcessStartInfo(@`"$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe`", @`"-NoProfile -ExecutionPolicy Bypass -File `"`"$PSScriptRoot\plant.ps1`"`" `"`"$app`"`" Setup,First`"); i.UseShellExecute = false; i.CreateNoWindow = true; var p = System.Diagnostics.Process.Start(i); p.WaitForExit(); return p.ExitCode; } }"
    & $Cli record $exe --until-done 2>&1 | ForEach-Object { Write-Host "RECORD $_" }
    $script:dry = $true; Part $app 'Setup'; Part $app 'First'; $script:dry = $false
  }
  Part $app 'Later'
  if ($s.used) { foreach ($i in $items) { if ($i.when -eq 'first') { $i.trap = $true } } }
}
Judge 'installed' (Scan 'installed')
if ($app) {
  $id = @(& $Cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -eq $app })[0].identity.id
  $review = "$tmp\review.json"
  & $Cli uninstall $id --out $review 2>&1 | Select-Object -Last 3 | ForEach-Object { Write-Host "UNINST $_" }
  Judge 'review' (Read-Report $review)
  Judge 'later' (Scan 'later')
  Move-AndBack $review $id
  # Someone takes what is ticked and nothing more, and scans again.
  $ticked = @(Read-Report $review | Where-Object would_preselect)
  if ($ticked) { & $Cli remove $review @($ticked.id) --app $id 2>&1 | Select-Object -Last 2 | ForEach-Object { Write-Host "REMOVE $_" } }
  Judge 'cleaned' (Scan 'cleaned')
  # Someone gets Residue only now: it never saw the app.
  Remove-Item "$la\Residue*" -Recurse -Force
  Judge 'first' (Scan 'first')
}

# ---- Next to what is expected --------------------------------------------------------
if ($app) {
  $name = $How -eq 'plain' ? $Story : "$Story-recorded"
  $moments = 'review', 'later', 'cleaned', 'first'
  $table = @("whose`titem`t$($moments -join "`t")") + @($answers.Keys | Sort-Object | ForEach-Object { $k = $_; "$k`t$(($moments | ForEach-Object { $answers[$k][$_] }) -join "`t")" })
  $table | ForEach-Object { Write-Host "TABLE`t$name`t$_" }
  $file = "$PSScriptRoot\expected\$name.tsv"
  if (!(Test-Path $file)) { Fault "There is no expected\$name.tsv yet" }
  else { Compare-Object (Get-Content $file) $table | Sort-Object { ($_.InputObject -split "`t")[1] } | ForEach-Object { Fault "$($_.SideIndicator -eq '=>' ? 'is      ' : 'expected') $($_.InputObject -replace "`t", ' | ')" } }
}
if ($faults.Count) {
  "### $Story, $($How): $($faults.Count) faults", '```', $faults, '```' | Out-File $env:GITHUB_STEP_SUMMARY -Append
  throw "$($faults.Count) faults"
}
Write-Host 'Every answer is as expected.'
