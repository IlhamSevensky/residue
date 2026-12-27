if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Only on a GitHub runner.' }
$ErrorActionPreference = 'Continue'
$mp = "$env:ProgramFiles\Windows Defender\MpCmdRun.exe"
# Nothing here may hold the whole run up.
function Scan-With([string]$a, [int]$seconds = 120) {
  $o = "$env:RUNNER_TEMP\mp.txt"
  $p = Start-Process $mp $a -PassThru -NoNewWindow -RedirectStandardOutput $o
  if (!$p.WaitForExit($seconds * 1000)) { $p.Kill(); "took longer than $seconds s" }
  Get-Content $o
}
function Say($t) { "[$((Get-Date).ToString('HH:mm:ss'))] $t" }
Say (Get-CimInstance Win32_OperatingSystem).Caption
reg delete 'HKLM\SOFTWARE\Policies\Microsoft\Windows Defender' /f 2>&1 | Out-Null
Start-Service WinDefend
(Get-MpPreference).ExclusionPath | Where-Object { $_ } | ForEach-Object { Remove-MpPreference -ExclusionPath $_ }
Set-MpPreference -DisableRealtimeMonitoring $false -DisableBehaviorMonitoring $false -DisableIOAVProtection $false -MAPSReporting Advanced -CloudBlockLevel High -SubmitSamplesConsent NeverSend -PUAProtection Enabled
Scan-With '-SignatureUpdate' 90
Get-MpComputerStatus | Format-List AMRunningMode, RealTimeProtectionEnabled, BehaviorMonitorEnabled, OnAccessProtectionEnabled, AntivirusSignatureVersion, AntivirusSignatureLastUpdated
Say 'can it reach its cloud?'; Scan-With '-ValidateMapsConnection' 30
# Does it work at all? The harmless text that every antivirus knows.
$t = "$env:USERPROFILE\Downloads\test.com"; New-Item -ItemType Directory -Force (Split-Path $t) | Out-Null
try { [IO.File]::WriteAllText($t, ('X5O!P%@AP[4\PZX54(P^)7CC)7}$' + 'EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*')) } catch { "$_" }
Start-Sleep 5; try { Get-Content $t -ErrorAction Stop } catch { "$_" }; Say "the test file is still there: $(Test-Path $t)"
gh run download (Get-Content probe/ci-run.txt).Trim() --name residue-staging-windows --dir dist
$setup = "$env:USERPROFILE\Downloads\Residue-Staging-Setup.exe"
Copy-Item dist\Residue-Staging-Setup.exe $setup
Copy-Item dist\Residue-Staging-Portable.exe "$env:USERPROFILE\Downloads"
# As a browser marks what it downloaded.
Get-ChildItem "$env:USERPROFILE\Downloads\Residue*" | ForEach-Object { Set-Content "$($_.FullName)" -Stream Zone.Identifier "[ZoneTransfer]`r`nZoneId=3" }
Say 'scan of both downloads'; Scan-With "-Scan -ScanType 3 -File `"$env:USERPROFILE\Downloads`" -DisableRemediation"
# Windows would ask about a downloaded file here, and nobody can answer.
Unblock-File $setup
Say 'install, with the service'
$p = Start-Process $setup '--quiet', '--record-apps', '--result', "$env:RUNNER_TEMP\said.txt" -PassThru; if (!$p.WaitForExit(90000)) { 'setup hangs' }
"exit $($p.ExitCode) $(Get-Content "$env:RUNNER_TEMP\said.txt" -ErrorAction SilentlyContinue)"
Get-Service ResidueStagingRecorder | Format-List Name, Status, StartType
$dir = 'C:\Program Files\Residue Staging'
Get-ChildItem $dir | Format-Table Name, Length
Say 'scan of its folder'; Scan-With "-Scan -ScanType 3 -File `"$dir`" -DisableRemediation"
# It works for a while: a setup is recorded, and the window is opened.
$d = "$env:USERPROFILE\Downloads\winget"; New-Item -ItemType Directory -Force $d | Out-Null
Invoke-WebRequest 'https://github.com/notepad-plus-plus/notepad-plus-plus/releases/download/v8.8.8/npp.8.8.8.Installer.x64.exe' -OutFile "$d\npp-setup.exe" -ErrorAction Continue
if (Test-Path "$d\npp-setup.exe") { $p = Start-Process "$d\npp-setup.exe" '/S' -PassThru; $p.WaitForExit(90000) | Out-Null }
Start-Process "$dir\residue-staging.exe" '--as-is'
Start-Sleep 75
Get-ChildItem 'C:\ProgramData\Residue Staging\recorder' | Format-Table Name, Length
Say "the service: $((Get-Service ResidueStagingRecorder).Status), both programs still there: $((Get-ChildItem $dir).Name -join ', '), the window: $((Get-Process residue-staging -ErrorAction SilentlyContinue).MainWindowTitle)"
Say 'detections'; Get-MpThreatDetection | Format-List ThreatID, ProcessName, Resources, InitialDetectionTime
Get-MpThreat | Format-List ThreatName, Resources
Get-WinEvent -LogName 'Microsoft-Windows-Windows Defender/Operational' -MaxEvents 60 | Where-Object Id -in 1006, 1007, 1015, 1116, 1117, 1121, 1122, 1125, 1126, 5001 | Format-List Id, TimeCreated, Message
exit 0
