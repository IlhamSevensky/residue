param([string]$What = 'new-a')
$Build, $Story = $What -split '-'
. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
$run = @{ old = '51995177411'; new = '52019786551'; again = '52019786551' }[$Build]
gh run download $run --name residue-staging-windows --dir "$tmp\dist"; $cli = (Get-ChildItem "$tmp\dist" -Recurse -Filter residue-cli-staging.exe)[0].FullName; "BUILD $(& $cli --version)"
$names = 'zephyr|quillmark|orbit|fernhill|tarnwick|northfold'
function Say($tag, $f) { $k = $f.target; "$tag $($f.class)$($f.would_preselect ? ' SELECTED' : '')$($f.protected ? " PROTECTED($($f.protected))" : '')$($f.view_only ? " VIEW-ONLY($($f.view_only))" : '') $($k.kind) $($k.path)$($k.hive)\$($k.key) $($k.name) {$(($f.evidence | ForEach-Object kind) -join ',')}" }
if ($Story -in 'obs', 'vscode', 'githubdesktop', 'epic') {
  $own = '^residue'; Clean-Desk; . "$PSScriptRoot\real.ps1"; Install-Real $Story
  $id = @(& $cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -match $a.main })[0].identity.id; "app: $id"
  $p = Start-Process $cli "uninstall `"$id`" --out `"$out\left.json`"" -PassThru -NoNewWindow -RedirectStandardOutput "$out\u.txt" -RedirectStandardError "$out\u-err.txt"
  $null = $p.Handle; $end = (Get-Date).AddSeconds(360); while (!$p.HasExited -and (Get-Date) -lt $end) { Answer-One | Out-Null; Start-Sleep 2 }
  Get-Content "$out\u.txt", "$out\u-err.txt" | Select-Object -Last 8
  $r = Get-Content "$out\left.json" -Raw | ConvertFrom-Json -Depth 30; foreach ($f in $r.findings) { Say 'FOUND' $f }
  $all = @($r.findings | Where-Object { !$_.protected -and !$_.view_only })
  $mid = Snap; if ($all) { & $cli remove "$out\left.json" @($all.id) --app $id 2>&1 | Select-Object -Last 6 }
  Say-Real $mid (Snap) "Residue $Build, everything it offers"; exit 0
}
if ($Story -eq 'h') {
  PlantH; & $cli scan --out "$out\before.json" | Out-Null
  $f = (Get-Content "$out\before.json" -Raw | ConvertFrom-Json -Depth 30).findings | Where-Object { "$($_.target.path)$($_.target.key)$($_.target.name)" -match $names }
  $f | ForEach-Object { Say 'INSTALLED' $_ }; "RESULT Residue $Build, story h: $(@($f | Where-Object { !$_.protected -and !$_.view_only }).Count) of $($items.Count) can be removed, $(@($f | Where-Object { $_.would_preselect }).Count) ticked"; exit 0
}
$app = $Story -in 'b', 'd' ? 'Orbit' : $Story -eq 'f' ? 'Zephyr' : 'Zephyrnote'
if ($Story -eq 'f') { PlantF } elseif ($Story -in 'b', 'd') { PlantB } else { Plant }
if ($Story -eq 'c') { Without-Zephyr }; if ($Story -eq 'g') { Without-Reader }; if ($Story -eq 'e') { Without-Zephyr; Without-Reader }; if ($Story -eq 'd') { Without-Service }
"STORY $Story"; $s0 = State
$id = @(& $cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -eq $app })[0].identity.id; "app: $id"
# A normal scan while the app is still installed: nothing of any of them may be offered.
& $cli scan --out "$out\before.json" | Out-Null; $b0 = (Get-Content "$out\before.json" -Raw | ConvertFrom-Json -Depth 30).findings
$b0 | Where-Object { !$_.protected -and "$($_.target.path)$($_.target.key)$($_.target.name)" -match $names } | ForEach-Object { Say 'WHILE INSTALLED' $_ }
$t = Get-Date; & $cli uninstall $id --out "$out\left.json" 2>&1 | Select-Object -Last 8; "review after $([int]((Get-Date) - $t).TotalSeconds) s"
$r = Get-Content "$out\left.json" -Raw | ConvertFrom-Json -Depth 30; foreach ($f in $r.findings) { Say 'FOUND' $f }
$s1 = State; $lost = @($s1.Keys | Where-Object { $s0[$_] -and !$s1[$_] }); "gone before any removal: $($lost -join '; ')"
$pre = @($r.findings | Where-Object { $_.would_preselect -and !$_.protected -and !$_.view_only }); $all = @($r.findings | Where-Object { !$_.protected -and !$_.view_only })
if ($pre) { & $cli remove "$out\left.json" @($pre.id) --app $id 2>&1 | Select-Object -Last 4 }; Show-Gone $s0 (State) "Residue $Build, story $Story, only what it preselects ($($pre.Count) items)"
$rest = @($all | Where-Object { $_.id -notin $pre.id }); if ($rest) { & $cli remove "$out\left.json" @($rest.id) --app $id 2>&1 | Select-Object -Last 6 }; Show-Gone $s0 (State) "Residue $Build, story $Story, everything it offers ($($all.Count) items)"
if ($Story -in 'b', 'd') { "Documents\Family now holds: $((Get-ChildItem "$env:USERPROFILE\Documents\Family" -Force).Name -join ', ')" }
& $cli scan --out "$out\scan.json" | Out-Null; $l = (Get-Content "$out\scan.json" -Raw | ConvertFrom-Json -Depth 30).findings
$l | Where-Object { "$($_.target.path)$($_.target.key)$($_.target.name)" -match $names } | ForEach-Object { Say 'LATER' $_ }
if ($Story -eq 'a') { $l | Where-Object { !$_.protected -and "$($_.target.path)$($_.target.key)$($_.target.name)" -notmatch $names } | ForEach-Object { Say "MACHINE" $_ } }
