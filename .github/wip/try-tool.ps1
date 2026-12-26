param([string]$Tool)
# The maintainer said yes to these licences for this test (Dec 26, 2026). Nothing else their setups offer is taken.
. "$PSScriptRoot\ui.ps1"; . "$PSScriptRoot\plant.ps1"
Clean-Desk; Plant
$list = { foreach ($k in 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall') { Get-ChildItem $k -ErrorAction SilentlyContinue | Get-ItemProperty | Where-Object DisplayName | ForEach-Object DisplayName } }
$had = @(& $list)
if ($Tool -eq 'geek') {
  curl.exe -fsSL -o "$tmp\geek.zip" https://geekuninstaller.com/geek.zip; Expand-Archive "$tmp\geek.zip" "$tmp\geek"; $exe = "$tmp\geek\geek.exe"
} else {
  $src = @{
    iobit = 'https://cdn.iobit.com/dl/iobituninstaller.exe', 'EFFE8EEA77153B3CF544DFDD6F8C056B3E1FD726E7E067E1735E947963BBFEC7'
    hibit = 'https://www.hibitsoft.ir/HiBitUninstaller/HiBitUninstaller-setup-4.0.10.exe', 'EF4F82968D2AB81E574D8CDDD433C66190947BA5D28CA83BEC8034D124A007DC'
    wise = 'https://downloads.wisecleaner.com/soft/WPUSetup_3.2.7.271.exe', '38EB4C58EAC53AF4232702B77F4AE0F0D3BA6C2E179560E1F8853DCBCE43F2E1'
  }[$Tool]
  $setup = "$tmp\$Tool-setup.exe"; curl.exe -fsSL --retry 3 --max-time 120 -o $setup $src[0]
  if ((Get-FileHash $setup).Hash -ne $src[1]) { throw 'another file than the one looked at' }
  "$(Get-Date -Format T) downloaded"
  $args1 = $Tool -eq 'iobit' ? '/verysilent /norestart' : '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-'
  $p = Start-Process $setup $args1 -PassThru
  if (!$p.WaitForExit(90000)) { 'its setup is still open after 90 s'; See 'setup' -print }
  "$(Get-Date -Format T) setup done"
  $exe = @("${env:ProgramFiles(x86)}\HiBit Uninstaller\HiBitUninstaller.exe", "$env:ProgramFiles\HiBit Uninstaller\HiBitUninstaller.exe", "${env:ProgramFiles(x86)}\IObit\IObit Uninstaller\IObitUninstaler.exe", "${env:ProgramFiles(x86)}\IObit\IObit Uninstaller\IObitUninstaller.exe", "${env:ProgramFiles(x86)}\Wise\Wise Program Uninstaller\WiseProgramUninstaller.exe" | Where-Object { Test-Path $_ })[0]
  Get-ChildItem "${env:ProgramFiles(x86)}\IObit", "${env:ProgramFiles(x86)}\Wise" -Recurse -Filter *.exe -ErrorAction SilentlyContinue | ForEach-Object { "file $($_.FullName)" }
}
"new in Installed apps: $((@(& $list) | Where-Object { $_ -notin $had }) -join '; ')"
"program: $exe"
Get-Process | Where-Object { $_.Path -match 'IObit|Wise|HiBit' } | ForEach-Object { "running: $($_.Path)" }
if (!$exe) { 'program not found'; exit 1 }
if (!(Get-Process | Where-Object Path -eq $exe)) { Start-Process $exe }; Start-Sleep 20
See 'start' -print
foreach ($w in [U]::Tops()) { $pn = (Get-Process -Id ([U]::Pid($w))).Name; if ($pn -match 'IObit|Wise|HiBit|geek') { "WINDOW $pn [$([U]::Cls($w))] $([U]::Txt($w))"; [U]::Kids($w) | Where-Object { [U]::IsWindowVisible($_) } | Select-Object -First 40 | ForEach-Object { "  [$([U]::Cls($_))] $([U]::Txt($_))" } } }
$f = Find-Text '^Zephyrnote$'; if ($f) { Click-Text '^Zephyrnote$'; Start-Sleep 1; Click-Text '^Zephyrnote$' -right; Start-Sleep 2; See 'menu' -print }
