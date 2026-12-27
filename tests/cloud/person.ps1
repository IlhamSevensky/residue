# What a made-up person with an ordinary account does, each step signed in anew. Started by
# feature-kinds.ps1 only.
param([Parameter(Mandatory)][ValidateSet('plant', 'remove', 'restore')][string]$Step)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -and $env:USERNAME -ne 'tester') { throw 'Only for the made-up person of the cloud test.' }
. "$PSScriptRoot\lib.ps1"
$cli = "$PSScriptRoot\residue.exe"
$home2 = "$env:LOCALAPPDATA\Programs\Fennelpad"; $exe = "$home2\fennelpad.exe"
function Set-Reg($key, $name, $value, $type = 'String') { [Microsoft.Win32.Registry]::SetValue("HKEY_CURRENT_USER\$key", $name, $value, [Microsoft.Win32.RegistryValueKind]$type) }
function Put($path, $size = 5000) { New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null; [IO.File]::WriteAllBytes($path, [byte[]]::new($size)) }
switch ($Step) {
  'plant' {
    New-Item -ItemType Directory -Force $home2 | Out-Null
    $code = "[assembly: System.Reflection.AssemblyCompany(`"Marrow Lane`")] class P { static void Main() { } }"
    $gone = "using System.IO; [assembly: System.Reflection.AssemblyCompany(`"Marrow Lane`")] class P { static void Main() { File.Delete(@`"$exe`"); Microsoft.Win32.Registry.CurrentUser.DeleteSubKeyTree(@`"Software\Microsoft\Windows\CurrentVersion\Uninstall\Fennelpad`", false); } }"
    foreach ($b in @($exe, $code), @("$home2\uninstall.exe", $gone)) {
      Set-Content "$env:TEMP\p.cs" $b[1]
      & "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$($b[0])" "$env:TEMP\p.cs" | Out-Host
    }
    $u = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\Fennelpad'
    foreach ($v in @('DisplayName', 'Fennelpad'), @('Publisher', 'Marrow Lane'), @('DisplayVersion', '1.4'), @('InstallLocation', $home2), @('UninstallString', "`"$home2\uninstall.exe`""), @('DisplayIcon', $exe)) { Set-Reg $u $v[0] $v[1] }
    Put "$env:APPDATA\Fennelpad\settings.ini"; Put "$env:LOCALAPPDATA\Fennelpad\Cache\a.bin" 90000; Put "$env:USERPROFILE\.fennelpad\state.db"; Put "$env:LOCALAPPDATA\Temp\Fennelpad\part.tmp"
    Put "$env:LOCALAPPDATA\CrashDumps\fennelpad.exe.812.dmp" 40000
    Set-Reg 'Software\Fennelpad' 'Theme' 'dark'
    Set-Reg 'Software\Microsoft\Windows\CurrentVersion\Run' 'Fennelpad' "`"$exe`" /tray"
    Set-Reg 'Software\Classes\Fennelpad.Document\shell\open\command' '' "`"$exe`" `"%1`""
    Set-Reg 'Software\Classes\.fennel' '' 'Fennelpad.Document'
    Set-Reg 'Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache' "$exe.FriendlyAppName" 'Fennelpad'
    Set-Reg 'Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers' $exe '~ HIGHDPIAWARE'
    $menu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs"; New-Item -ItemType Directory -Force $menu | Out-Null
    $l = (New-Object -ComObject WScript.Shell).CreateShortcut("$menu\Fennelpad.lnk"); $l.TargetPath = $exe; $l.Save()
  }
  'remove' {
    $id = @(& $cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -eq 'Fennelpad' })[0].identity.id
    & $cli uninstall $id --out "$PSScriptRoot\person-review.json" 2>&1 | Select-Object -Last 4 | Out-Host
    $f = @((Read-Report "$PSScriptRoot\person-review.json").findings | Where-Object { !$_.protected -and !$_.view_only })
    $f | ForEach-Object { "KIND $($_.class) $(Show-Target $_.target)" }
    @($f | ForEach-Object { [ordered]@{ target = $_.target; print = Get-Print $_.target } }) | ConvertTo-Json -Depth 6 | Set-Content "$PSScriptRoot\person-prints.json"
    $ids = @($f.id); & $cli remove "$PSScriptRoot\person-review.json" @ids --app $id 2>&1 | ForEach-Object { "$_" }
    "MOVED $(@($f | Where-Object { $null -eq (Get-Print $_.target) }).Count) of $($f.Count)"
  }
  'restore' {
    $all = @(Get-Content "$PSScriptRoot\person-prints.json" -Raw | ConvertFrom-Json -Depth 10)
    "AWAY $(@($all | Where-Object { $null -eq (Get-Print $_.target) }).Count) of $($all.Count)"
    & $cli quarantine | Where-Object { $_ -match '^(\S+)  \d{4}-' } | ForEach-Object { & $cli restore ($_ -split ' ')[0] 2>&1 | ForEach-Object { "$_" } }
    $diff = @($all | Where-Object { (Get-Print $_.target) -cne $_.print })
    $diff | ForEach-Object { "DIFFERENT $(Show-Target $_.target)" }
    "SAME $($all.Count - $diff.Count) of $($all.Count)"
  }
}
