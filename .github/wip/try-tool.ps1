param([string]$Tool)
# The maintainer said yes to these licences for this test (Dec 26, 2026). Nothing else their setups offer is taken.
. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
Clean-Desk; Plant
$list = { foreach ($k in 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall') { Get-ChildItem $k -ErrorAction SilentlyContinue | Get-ItemProperty | Where-Object DisplayName | ForEach-Object DisplayName } }
$had = @(& $list)
if ($Tool -eq 'geek') {
  curl.exe -fsSL -o "$tmp\geek.zip" https://geekuninstaller.com/geek.zip; Expand-Archive "$tmp\geek.zip" "$tmp\geek"; $exe = "$tmp\geek\geek.exe"
} else {
  $id = @{ iobit = 'IObit.Uninstaller'; hibit = 'HiBitSoftware.HiBitUninstaller'; wise = 'WiseCleaner.WiseProgramUninstaller' }[$Tool]
  foreach ($t in 1..3) { winget download --id $id -e --source winget -d "$tmp\$Tool" --accept-package-agreements --accept-source-agreements --disable-interactivity | Select-Object -Last 1; if (!$LASTEXITCODE) { break }; Start-Sleep 5 }
  $setup = @(Get-ChildItem "$tmp\$Tool" -Filter *.exe)[0].FullName
  $args1 = $Tool -eq 'iobit' ? '/verysilent /norestart' : '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-'
  $p = Start-Process $setup $args1 -PassThru
  if (!$p.WaitForExit(90000)) { 'its setup is still open after 90 s'; See 'setup' -print }
  $exe = @(Get-ChildItem "${env:ProgramFiles(x86)}\IObit", "${env:ProgramFiles(x86)}\Wise", "$env:ProgramFiles\HiBit*", "${env:ProgramFiles(x86)}\HiBit*", "$env:ProgramFiles\IObit", "$env:ProgramFiles\Wise" -Recurse -Filter *.exe -ErrorAction SilentlyContinue | Where-Object { $_.Name -match '^(IObitUninstaler|IObitUninstaller|HiBitUninstaller|WiseProgramUninstaller)\.exe$' })[0].FullName
}
"new in Installed apps: $((@(& $list) | Where-Object { $_ -notin $had }) -join '; ')"
"program: $exe"
Get-Process | Where-Object { $_.Path -match 'IObit|Wise|HiBit' } | ForEach-Object { "running: $($_.Path)" }
if (!$exe) { Get-ChildItem 'C:\Program Files*\*Bit*', 'C:\Program Files*\Wise*' -Recurse -Filter *.exe -ErrorAction SilentlyContinue | ForEach-Object FullName; exit 1 }
if (!(Get-Process | Where-Object Path -eq $exe)) { Start-Process $exe }; Start-Sleep 20
See 'start' -print
foreach ($w in [U]::Tops()) { $pn = (Get-Process -Id ([U]::Pid($w))).Name; if ($pn -match 'IObit|Wise|HiBit|geek') { "WINDOW $pn [$([U]::Cls($w))] $([U]::Txt($w))"; [U]::Kids($w) | Where-Object { [U]::IsWindowVisible($_) } | Select-Object -First 40 | ForEach-Object { "  [$([U]::Cls($_))] $([U]::Txt($_))" } } }
$f = Find-Text '^Zephyrnote$'; if ($f) { Click-Text '^Zephyrnote$'; Start-Sleep 1; Click-Text '^Zephyrnote$' -right; Start-Sleep 2; See 'menu' -print }
