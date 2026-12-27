# One made-up story on a throwaway machine: what a build of Residue says about everything
# that was planted, at four moments. Nothing is removed. Prints one line per item.
param([string]$Cli, [string]$Name, [string]$Story, [ValidateSet('plain', 'rec', 'recsetup')][string]$How = 'plain')
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Only on a GitHub runner.' }
. "$PSScriptRoot\stories.ps1"
$ErrorActionPreference = 'Stop'; $PSNativeCommandUseErrorActionPreference = $false
$s = $stories[$Story]; $app = $s.app; "BUILD $(& $Cli --version) $Name, story $Story, $How"
& $s.around
if ($app) {
  if ($How -eq 'plain') { Part $app 'Setup'; Part $app 'First' }
  else {
    $parts = $How -eq 'rec' ? 'Setup,First' : 'Setup'
    $exe = "$env:USERPROFILE\Downloads\wip-setup.exe"; $script:now = 'around'
    Build $exe "class P { static int Main() { var i = new System.Diagnostics.ProcessStartInfo(@`"$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe`", @`"-NoProfile -ExecutionPolicy Bypass -File `"`"$PSScriptRoot\part.ps1`"`" $app $parts`"); i.UseShellExecute = false; i.CreateNoWindow = true; var p = System.Diagnostics.Process.Start(i); p.WaitForExit(); return p.ExitCode; } }"
    & $Cli record $exe --until-done 2>&1 | ForEach-Object { "REC $_" }
    $script:dry = $true; Part $app 'Setup'; if ($How -eq 'rec') { Part $app 'First' }; $script:dry = $false
    if ($How -ne 'rec') { Part $app 'First' }
  }
  Part $app 'Later'; Mark-Used $Story
}
# How each thing is known to a report: kind|path, in small letters.
function Id($kind, $path, $name) { ("$kind|$path" + ($name -or $kind -eq 'val' ? "|$name" : '')).ToLower() -replace '^key\|hk..\\software\\wow6432node\\classes', 'key|hklm\software\classes' }
function Of-Finding($f) {
  $t = $f.target
  switch ($t.kind) {
    'folder' { Id 'path' $t.path } 'file' { Id 'path' $t.path } 'shortcut' { Id 'path' $t.path }
    'reg_key' { Id 'key' "$($t.hive)\$($t.key)" } 'reg_value' { Id 'val' "$($t.hive)\$($t.key)" $t.name }
    'service' { Id 'svc' $t.name } 'task' { Id 'task' $t.path.TrimStart('\') }
  }
}
function Of-Item($i) {
  switch ($i.kind) {
    { $_ -in 'dir', 'file' } { Id 'path' $i.path } 'key' { Id 'key' $i.path } 'val' { Id 'val' $i.path $i.name }
    'fw' { Id 'val' 'HKLM\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules' $i.path }
    'path' { Id 'val' 'HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment' 'Path' } default { Id $i.kind $i.path }
  }
}
$rank = @{ ticked = 5; likely = 4; possible = 3; view = 2; protected = 1; none = 0 }
function Judge($moment, $report) {
  $found = foreach ($f in $report.findings) {
    $say = $f.protected ? 'protected' : $f.view_only ? 'view' : $f.would_preselect ? 'ticked' : $f.class -eq 'weak' ? 'possible' : 'likely'
    [pscustomobject]@{ id = Of-Finding $f; say = $say; why = "$($f.protected)$($f.view_only)"; f = $f }
  }
  $n = @{}
  foreach ($i in $items) {
    $me = Of-Item $i
    # The same thing, or a folder or key that holds it.
    $hit = @($found | Where-Object { $_.id -eq $me -or $me.StartsWith("$($_.id)\") -or $me.StartsWith("$($_.id)|") -or ($i.kind -eq 'val' -and $me.StartsWith(($_.id -replace '^key', 'val') + '|')) } | Sort-Object { -$rank[$_.say] })
    $say = $hit ? $hit[0].say : 'none'
    if ($moment -eq 'installed') { $wrong = $true } else { $wrong = $i.trap }
    $group = ($wrong ? 'WRONG' : 'right') + ($i.id.StartsWith('+') ? '+' : ''); $n["$group $say"]++
    $why = $hit ? (($hit[0].why ? $hit[0].why : ($hit[0].f.evidence.detail -join ' / ')) -replace '\s+', ' ') : ''
    if ($moment -ne 'installed' -or $say -in 'ticked', 'likely', 'possible') { "J`t$Name`t$Story`t$How`t$moment`t$($wrong ? 'trap' : 'left')`t$say`t$($i.id)`t$why" }
  }
  # Anything offered that nobody planted.
  $planted = @($items | ForEach-Object { Of-Item $_ })
  foreach ($x in $found | Where-Object { $_.say -in 'ticked', 'likely', 'possible' -and !$_.f.group }) {
    if (!($planted | Where-Object { $_ -eq $x.id -or $_.StartsWith("$($x.id)\") -or $_.StartsWith("$($x.id)|") })) { "X`t$Name`t$Story`t$How`t$moment`t$($x.say)`t$($x.id)" }
  }
  "N`t$Name`t$Story`t$How`t$moment`t" + (($n.Keys | Sort-Object | ForEach-Object { "$_=$($n[$_])" }) -join ', ')
}
function Scan($to) { & $Cli scan --out "$tmp\$to.json" | Out-Null; Get-Content "$tmp\$to.json" -Raw | ConvertFrom-Json -Depth 40 }
# What each planted thing holds, to compare before a move and after putting it back.
function Holds($i) {
  switch ($i.kind) {
    { $_ -in 'dir', 'file' } { if (Test-Path -LiteralPath $i.path) { (Get-ChildItem -LiteralPath $i.path -Recurse -Force -File -ErrorAction SilentlyContinue | Sort-Object FullName | ForEach-Object { "$($_.FullName) $((Get-FileHash -LiteralPath $_.FullName).Hash)" }) -join "`n" | ForEach-Object { "there $_" } } }
    'key' { $f = "$tmp\key.reg"; Remove-Item $f -ErrorAction SilentlyContinue; reg.exe export (Long $i.path) $f /y 2>&1 | Out-Null; if (Test-Path $f) { Get-Content $f -Raw } }
    'val' { $v = [Microsoft.Win32.Registry]::GetValue((Long $i.path), $i.name, $null); if ($null -ne $v) { "value $v" } }
    'fw' { [Microsoft.Win32.Registry]::GetValue('HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules', $i.path, $null) }
    'svc' { (Get-Service $i.path -ErrorAction SilentlyContinue).DisplayName } 'task' { Export-ScheduledTask $i.path -ErrorAction SilentlyContinue }
  }
}
# Moves everything likely or ticked to Quarantine and puts it back.
function Move-AndBack($from, $id) {
  $before = @{}; foreach ($n in 0..($items.Count - 1)) { $before[$n] = "$(Holds $items[$n])" }
  $r = Get-Content $from -Raw | ConvertFrom-Json -Depth 40
  $take = @($r.findings | Where-Object { !$_.protected -and !$_.view_only -and $_.class -ne 'weak' })
  if (!$take) { return }
  $out = @(& $Cli remove $from @($take.id) --app $id 2>&1 | ForEach-Object { "$_" })
  $out | Where-Object { $_ -match '^Skipped|^error' } | ForEach-Object { "M`t$Name`t$Story`t$How`tNOT MOVED`t$_" }
  $gone = 0
  foreach ($n in 0..($items.Count - 1)) {
    if (!$before[$n] -or (Holds $items[$n])) { continue }
    $gone++; if ($items[$n].trap) { "M`t$Name`t$Story`t$How`tTRAP GONE`t$($items[$n].id)" }
  }
  $group = ($out -match '^In quarantine as ') -replace '^In quarantine as ', ''
  & $Cli restore "$group" 2>&1 | Where-Object { "$_" -match '^Not restored|^Error' } | ForEach-Object { "M`t$Name`t$Story`t$How`tNOT BACK`t$_" }
  $other = 0
  foreach ($n in 0..($items.Count - 1)) { $now = "$(Holds $items[$n])"; if ($before[$n] -ne $now) { $other++; "M`t$Name`t$Story`t$How`tDIFFERENT`t$($items[$n].id)"; Compare-Object ($before[$n] -split "`r?`n") ($now -split "`r?`n") | Select-Object -First 6 | ForEach-Object { "M`t$Name`t$Story`t$How`t  $($_.SideIndicator)`t$($_.InputObject)" } } }
  "M`t$Name`t$Story`t$How`tTOTAL`tasked $($take.Count), planted things gone $gone, different after restoring $other"
}
Judge 'installed' (Scan 'installed')
if ($app) {
  $id = @(& $Cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -eq $app })[0].identity.id
  & $Cli uninstall $id --out "$tmp\review.json" 2>&1 | Select-Object -Last 3 | ForEach-Object { "U $_" }
  Judge 'review' (Get-Content "$tmp\review.json" -Raw | ConvertFrom-Json -Depth 40)
  Judge 'later' (Scan 'later')
  Move-AndBack "$tmp\review.json" $id
  # The person keeps what was ticked and nothing more, and scans again later.
  $t = @((Get-Content "$tmp\review.json" -Raw | ConvertFrom-Json -Depth 40).findings | Where-Object would_preselect)
  if ($t) { & $Cli remove "$tmp\review.json" @($t.id) --app $id 2>&1 | Select-Object -Last 2 | ForEach-Object { "U $_" } }
  Judge 'cleaned' (Scan 'cleaned')
  # Someone who gets Residue only now: no history and no record.
  Remove-Item "$la\Residue*" -Recurse -Force
  Judge 'first' (Scan 'first')
}
