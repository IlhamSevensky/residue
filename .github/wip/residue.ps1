param([string]$Story = 'a')
. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
gh run download $env:CI_RUN --name residue-staging-windows --dir "$tmp\dist"; $cli = (Get-ChildItem "$tmp\dist" -Recurse -Filter residue-cli-staging.exe)[0].FullName; & $cli --version
$app = $Story -in 'b', 'd' ? 'Orbit' : 'Zephyrnote'
if ($Story -in 'b', 'd') { PlantB } else { Plant }; if ($Story -eq 'c') { Without-Zephyr }; if ($Story -eq 'e') { Without-Zephyr; Without-Reader }; if ($Story -eq 'd') { Without-Service }; "STORY $Story"; $s0 = State
$id = (& $cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -eq $app }).identity.id; "app: $id"
$t = Get-Date; & $cli uninstall $id --out "$out\left.json" 2>&1 | Select-Object -Last 12; "review after $([int]((Get-Date) - $t).TotalSeconds) s"
$r = Get-Content "$out\left.json" -Raw | ConvertFrom-Json -Depth 30
foreach ($f in $r.findings) { $k = $f.target; "FOUND $($f.class)$($f.would_preselect ? ' SELECTED' : '')$($f.protected ? " PROTECTED($($f.protected))" : '')$($f.view_only ? " VIEW-ONLY($($f.view_only))" : '') $($k.kind) $($k.path)$($k.hive)\$($k.key) $($k.name) $($k.view)" }
$s1 = State
$pre = @($r.findings | Where-Object { $_.would_preselect -and !$_.protected -and !$_.view_only }); $all = @($r.findings | Where-Object { !$_.protected -and !$_.view_only })
if ($pre) { & $cli remove "$out\left.json" @($pre.id) --app $id 2>&1 | Select-Object -Last 6 }; $s2 = State; Show-Gone $s0 $s2 "Residue, $app, only what it preselects ($($pre.Count) items)"
$rest = @($all | Where-Object { $_.id -notin $pre.id }); if ($rest) { & $cli remove "$out\left.json" @($rest.id) --app $id 2>&1 | Select-Object -Last 6 }; Show-Gone $s0 (State) "Residue, $app, everything it offers ($($all.Count) items)"
& $cli scan --out "$out\scan.json" | Out-Null; (Get-Content "$out\scan.json" -Raw | ConvertFrom-Json -Depth 30).findings | Where-Object { "$($_.target.path)$($_.target.key)$($_.target.name)" -match 'zephyr|quillmark|orbit|fernhill|tarnwick' } | ForEach-Object { $k = $_.target; "LATER SCAN $($_.class)$($_.would_preselect ? ' SELECTED' : '')$($_.protected ? " PROTECTED($($_.protected))" : '')$($_.view_only ? " VIEW-ONLY" : '') $($k.kind) $($k.path)$($k.hive)\$($k.key) $($k.name)" }
