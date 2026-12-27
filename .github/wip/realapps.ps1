# A real app next to others: what its own uninstaller leaves, and what a build says about it.
param([string]$Cli, [string]$Name, [string]$Id, [string]$With)
. "$PSScriptRoot\ui.ps1"; $script:own = '^residue'
$src = (Get-Content tests/cloud/lib.ps1 -Raw) -replace "`r", ''
Invoke-Expression ([regex]::Match($src, '(?s)function Snap \{.*?\n\}\n').Value)
$src = (Get-Content tests/cloud/popular.ps1 -Raw) -replace "`r", ''
Invoke-Expression ([regex]::Match($src, '(?s)function Get-Setup \{.*?\n\}\n').Value)
$src = (Get-Content "$PSScriptRoot\real.ps1" -Raw) -replace "`r", ''
foreach ($f in 'Minus', 'Top', 'Entries-Of') { Invoke-Expression ([regex]::Match($src, "(?m)^function $f\b.*$").Value) }
Invoke-Expression ([regex]::Match($src, '(?s)function Answer-One \{.*?\n\}\n').Value)
$script:real = (Get-Content tests/cloud/popular.json -Raw | ConvertFrom-Json).apps
"BUILD $(& $Cli --version) $Name, $Id with $With"
# The places of the new rules as well.
function Snap2 {
  $s = Snap
  $cl = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey('SOFTWARE\Classes'); foreach ($n in $cl.GetSubKeyNames()) { $s.reg_key["HKEY_LOCAL_MACHINE\SOFTWARE\Classes\$n"] = 1 }
  foreach ($n in $cl.OpenSubKey('Applications').GetSubKeyNames()) { $s.reg_key["HKEY_LOCAL_MACHINE\SOFTWARE\Classes\Applications\$n"] = 1 }
  foreach ($n in $cl.OpenSubKey('CLSID').GetSubKeyNames()) { $s.reg_key["HKEY_LOCAL_MACHINE\SOFTWARE\Classes\CLSID\$n"] = 1 }
  $cu = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Classes'); if ($cu) { foreach ($n in $cu.GetSubKeyNames()) { $s.reg_key["HKEY_CURRENT_USER\Software\Classes\$n"] = 1 } }
  foreach ($n in [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey('SYSTEM\CurrentControlSet\Services\EventLog\Application').GetSubKeyNames()) { $s.reg_key["HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\EventLog\Application\$n"] = 1 }
  foreach ($p in @('LocalMachine', 'HKEY_LOCAL_MACHINE'), @('CurrentUser', 'HKEY_CURRENT_USER')) {
    foreach ($k in 'SOFTWARE\RegisteredApplications', 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers') { $o = [Microsoft.Win32.Registry]::($p[0]).OpenSubKey($k); if ($o) { foreach ($n in $o.GetValueNames()) { $s.reg_value["$($p[1])\$k > $n"] = 1 } } }
  }
  foreach ($d in Get-ChildItem $env:USERPROFILE -Directory -Force -Filter '.*') { $s.folder[$d.FullName] = 1 }
  foreach ($d in Get-ChildItem "$env:LOCALAPPDATA\Temp" -Directory -Force) { $s.folder[$d.FullName] = 1 }
  foreach ($c in $env:CommonProgramFiles, ${env:CommonProgramFiles(x86)}) { foreach ($d in Get-ChildItem $c -Directory) { Get-ChildItem $d.FullName -Directory | ForEach-Object { $s.folder[$_.FullName] = 1 } } }
  $s
}
function Install-One($id) {
  $script:a = $real | Where-Object id -eq $id; $setup = Get-Setup; "installing $($a.name) $($setup.version) ($($setup.type))"
  $p = $setup.file -match '\.msi$' ? (Start-Process msiexec.exe "/i `"$($setup.file)`" $($setup.args)" -PassThru) : (Start-Process $setup.file $setup.args -PassThru)
  $p.WaitForExit(200000) | Out-Null; for ($i = 0; $i -lt 30 -and !(Entries-Of $a); $i++) { Start-Sleep 2 }
  $exe = @($a.run | ForEach-Object { Get-Item ([Environment]::ExpandEnvironmentVariables($_)) -ErrorAction SilentlyContinue })[0]
  if ($exe) { Start-Process $exe.FullName -WorkingDirectory $exe.DirectoryName; Start-Sleep 18 }
  foreach ($r in 1, 2) { Get-Process | Where-Object { $_.Path -and $_.Path -match $a.match -and $_.Path -notlike "$tmp*" } | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 2 }
  Remove-Item (Split-Path $setup.file) -Recurse -Force -ErrorAction SilentlyContinue
}
function Say-Of($f) { $f.protected ? 'protected' : $f.view_only ? 'view' : $f.would_preselect ? 'ticked' : $f.class -eq 'weak' ? 'possible' : 'likely' }
function Where-Is($t) { switch ($t.kind) { 'reg_key' { "$($t.hive -replace 'HKLM', 'HKEY_LOCAL_MACHINE' -replace 'HKCU', 'HKEY_CURRENT_USER')\$($t.key)" } 'reg_value' { "$($t.hive -replace 'HKLM', 'HKEY_LOCAL_MACHINE' -replace 'HKCU', 'HKEY_CURRENT_USER')\$($t.key) > $($t.name)" } 'service' { "service $($t.name)" } 'task' { "task $($t.path)" } default { $t.path } } }
function Scan($to) { & $Cli scan --out "$out\$to.json" | Out-Null; (Get-Content "$out\$to.json" -Raw | ConvertFrom-Json -Depth 40).findings | Where-Object { (Say-Of $_) -in 'ticked', 'likely', 'possible' -and !$_.group } }
$first = @(Scan 'machine' | ForEach-Object { Where-Is $_.target }); "machine: $($first.Count) offered before anything"
foreach ($w in $With -split ',' | Where-Object { $_ }) { Install-One $w }
$snap0 = Snap2; Install-One $Id
$busy = @(Scan 'installed' | Where-Object { (Where-Is $_.target) -notin $first }); foreach ($f in $busy) { "WHILE`t$Name`t$Id`t$(Say-Of $f)`t$(Where-Is $f.target)" }
$script:known = @([U]::Tops())
$app = @(& $Cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -match $a.main })[0].identity.id; "app: $app"
$snap1 = Snap2
$p = Start-Process $Cli "uninstall `"$app`" --out `"$out\left.json`"" -PassThru -NoNewWindow -RedirectStandardOutput "$out\u.txt" -RedirectStandardError "$out\u-err.txt"
$null = $p.Handle; $end = (Get-Date).AddSeconds(240); while (!$p.HasExited -and (Get-Date) -lt $end) { Answer-One | Out-Null; Start-Sleep 2 }
Get-Content "$out\u.txt", "$out\u-err.txt" | Where-Object { $_ -match 'ninstalled|rror' }
$snap2 = Snap2; $left = @(Top @(Minus $snap2 $snap0)); $r = (Get-Content "$out\left.json" -Raw | ConvertFrom-Json -Depth 40).findings
$rank = @{ ticked = 5; likely = 4; possible = 3; view = 2; protected = 1 }
$ours = @($r | ForEach-Object { [pscustomobject]@{ at = Where-Is $_.target; say = Say-Of $_; why = "$($_.protected)$($_.view_only)"; more = ($_.evidence.detail -join ' / ') } })
foreach ($l in $left) {
  $hit = @($ours | Where-Object { $_.at -eq $l.path -or $l.path.StartsWith("$($_.at)\", 'OrdinalIgnoreCase') } | Sort-Object { -$rank[$_.say] })[0]
  if ($l.path -match $a.match -or $hit) { "LEFT`t$Name`t$Id`t$($hit ? $hit.say : 'none')`t$($l.path)`t$($hit.why)" }
}
foreach ($o in $ours) {
  $there = @($snap0.Values | Where-Object { $_.ContainsKey($o.at) }).Count
  "SAID`t$Name`t$Id`t$($o.say)`t$($there ? 'WAS-THERE-BEFORE' : '')`t$($o.at)`t$($o.why)`t$($o.more)"
}
