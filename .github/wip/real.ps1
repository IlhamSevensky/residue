# Real apps for the same comparison: the app from the cloud test's own list, before and after pictures of the machine.
$script:real = (Get-Content tests/cloud/popular.json -Raw | ConvertFrom-Json).apps
# Everything between "function Snap" and "function New-Since" comes from the cloud test, so both count the same things.
$src = (Get-Content tests/cloud/popular.ps1 -Raw) -replace "`r", ''
Invoke-Expression ([regex]::Match($src, '(?s)function Snap \{.*?\n\}\n').Value)
Invoke-Expression ([regex]::Match($src, '(?s)function Get-Setup \{.*?\n\}\n').Value)
function Minus($x, $y) { foreach ($k in $x.Keys) { foreach ($p in $x[$k].Keys) { if (!$y[$k].ContainsKey($p)) { [pscustomobject]@{ kind = $k; path = $p } } } } }
function Top($list) { @($list | Where-Object { $p = $_; !($list | Where-Object { $_.kind -eq $p.kind -and $_.path -ne $p.path -and $p.path.StartsWith("$($_.path)\", 'OrdinalIgnoreCase') }) }) }
function Entries-Of($a) { @(foreach ($k in 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall') { Get-ChildItem $k -ErrorAction SilentlyContinue | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object DisplayName -match $a.main }) }
function Install-Real($id) {
  $script:a = $real | Where-Object id -eq $id
  $script:snap0 = Snap
  $setup = Get-Setup; "installing $($a.name) $($setup.version) ($($setup.type))"
  $p = $setup.file -match '\.msi$' ? (Start-Process msiexec.exe "/i `"$($setup.file)`" $($setup.args)" -PassThru) : (Start-Process $setup.file $setup.args -PassThru)
  $p.WaitForExit(240000) | Out-Null
  for ($i = 0; $i -lt 40 -and !(Entries-Of $a); $i++) { Start-Sleep 2 }
  $exe = @($a.run | ForEach-Object { Get-Item ([Environment]::ExpandEnvironmentVariables($_)) -ErrorAction SilentlyContinue })[0]
  if ($exe) { Start-Process $exe.FullName -WorkingDirectory $exe.DirectoryName; Start-Sleep 20 }
  Get-Process | Where-Object { $_.Path -and $_.Path -match $a.match -and $_.Path -notlike "$tmp*" } | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 2
  (New-Object -ComObject Shell.Application).MinimizeAll()
  "installed: $((Entries-Of $a).DisplayName -join '; ')"
}
$script:known = @([U]::Tops())
# Answers a window of the app's own uninstaller, the way a person would. True when it did.
function Answer-One {
  foreach ($w in [U]::Tops()) {
    if ($w -in $script:known) { continue }
    $pn = (Get-Process -Id ([U]::Pid($w)) -ErrorAction SilentlyContinue).Name
    if ($pn -match $script:own -or $pn -match '^(explorer|WindowsTerminal|OpenConsole|pwsh|powershell|SearchHost|StartMenu|ShellExp|msedge|chrome|TextInput)') { continue }
    $b = @([U]::Kids($w) | Where-Object { [U]::IsWindowVisible($_) -and [U]::IsWindowEnabled($_) -and [U]::Cls($_) -match 'Button' })
    foreach ($n in 'Yes', 'Uninstall', 'Next >', 'Next', 'OK', 'Finish', 'Close') {
      $h = $b | Where-Object { ([U]::Txt($_) -replace '&', '').Trim() -eq $n } | Select-Object -First 1
      if ($h) { "its uninstaller asks, '$([U]::Txt($w))': $n" | Out-Host; [U]::PostMessage($h, 0xF5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; return $true }
    }
  }
  $false
}
function Wait-Gone($seconds = 150) { $end = (Get-Date).AddSeconds($seconds); while ((Entries-Of $a) -and (Get-Date) -lt $end) { Answer-One | Out-Null; Start-Sleep 2 }; foreach ($i in 1..4) { Answer-One | Out-Null; Start-Sleep 2 }; "its line in Installed apps is gone: $(!(Entries-Of $a))" }
function Say-Real($mid, $end, $who) {
  function List1($x) { "$(@($x).Count): $((@($x) | ForEach-Object { $_.path -replace 'HKEY_LOCAL_MACHINE', 'HKLM' -replace 'HKEY_CURRENT_USER', 'HKCU' }) -join ' | ')" }
  $left = Top @(Minus $mid $snap0); $mine = @($left | Where-Object { $_.path -match $a.match })
  $noise = 'Microsoft|Windows|IObit|Wise|HiBit|VS Revo|Geek|CrystalIdea|provjobd'
  "REAL $who, $($a.name): left by its own uninstaller $(List1 $mine)"
  "REAL $who, $($a.name): also new $(List1 @($left | Where-Object { $_.path -notmatch $a.match -and $_.path -notmatch $noise }))"
  $took = Top @(Minus $mid $end)
  "REAL $who, $($a.name): the tool removed $(List1 $took)"
  "REAL $who, $($a.name): still there after it $(List1 @(Top @(Minus $end $snap0) | Where-Object { $_.path -match $a.match }))"
  "REAL $who, $($a.name): was there before the app and is gone now $(List1 @(Top @(Minus $snap0 $end) | Where-Object { $_.path -notmatch 'Windows Defender|\\Temp\\|InstallAgent|GameDVR' }))"
  "REAL $who, $($a.name): apps gone from the list: $((@($script:apps0) | Where-Object { $_ -notin @(All-Apps) }) -join '; ')"
}
function All-Apps { foreach ($k in 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall') { Get-ChildItem $k -ErrorAction SilentlyContinue | ForEach-Object { (Get-ItemProperty $_.PSPath).DisplayName } | Where-Object { $_ } } }
$script:apps0 = @(All-Apps)
