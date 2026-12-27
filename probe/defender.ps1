# What Defender says about an unsigned service that listens, with everything of it on.
param([string]$Exe = 'dist\probe.exe')
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Only on a GitHub runner.' }
"$((Get-CimInstance Win32_OperatingSystem).Caption)"
Get-Service WinDefend, WdNisSvc, Sense -ErrorAction SilentlyContinue | Format-Table Name, Status, StartType
reg query 'HKLM\SOFTWARE\Policies\Microsoft\Windows Defender' /s
reg delete 'HKLM\SOFTWARE\Policies\Microsoft\Windows Defender' /f 2>&1
Set-Service WinDefend -StartupType Automatic -ErrorAction Continue
Start-Service WinDefend -ErrorAction Continue
Set-MpPreference -DisableRealtimeMonitoring $false -DisableBehaviorMonitoring $false -DisableIOAVProtection $false -DisableScriptScanning $false -MAPSReporting Advanced -CloudBlockLevel High -SubmitSamplesConsent NeverSend -PUAProtection Enabled -EnableNetworkProtection Enabled -ErrorAction Continue
(Get-MpPreference).ExclusionPath | ForEach-Object { "excluded: $_"; Remove-MpPreference -ExclusionPath $_ }
Update-MpSignature -ErrorAction Continue
Start-Sleep 10
Get-MpComputerStatus | Format-List AMRunningMode, AMServiceEnabled, RealTimeProtectionEnabled, BehaviorMonitorEnabled, OnAccessProtectionEnabled, IoavProtectionEnabled, AntivirusSignatureVersion, AntivirusSignatureLastUpdated, IsTamperProtected
# Does it work at all? The harmless test text that every antivirus knows.
$t = "$env:RUNNER_TEMP\test.txt"
try { [IO.File]::WriteAllText($t, ('X5O!P%@AP[4\PZX54(P^)7CC)7}$' + 'EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*')) } catch { "$_" }
Start-Sleep 20; try { Get-Content $t } catch { "$_" }; & "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" -Scan -ScanType 3 -File $t; "test file still there: $(Test-Path $t)"
$dir = (New-Item -ItemType Directory -Force 'C:\Program Files\Residue probe').FullName
$own = (New-Item -ItemType Directory -Force 'C:\ProgramData\Residue probe').FullName
$svc = ((sc.exe showsid probe) -match 'S-1-5-80-[\d-]+' | Out-String) -replace '(?s).*?(S-1-5-80-[\d-]+).*', '$1'
icacls $own /grant "*$($svc):(OI)(CI)M" | Out-Null
Copy-Item $Exe "$dir\recorder.exe"
& "$dir\recorder.exe" grant add $svc | Out-Null
New-Service probe -BinaryPathName "`"$dir\recorder.exe`" service one S-1-5-18 100 `"$own\out.txt`" C:\x own-session" -StartupType Automatic | Out-Null
sc.exe config probe obj= 'NT SERVICE\probe'
sc.exe privs probe SeChangeNotifyPrivilege; sc.exe sidtype probe restricted; sc.exe failure probe reset= 86400 actions= restart/1000/restart/1000/`"`"/0
sc.exe start probe
$d = (New-Item -ItemType Directory -Force "$env:USERPROFILE\Downloads\late").FullName; Copy-Item $Exe "$d\zephyr-setup.exe"
& "$d\zephyr-setup.exe" late $d
Start-Sleep 105
Get-Content "$own\out.txt" -ErrorAction Continue | Select-Object -Last 4
& "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" -Scan -ScanType 3 -File $dir -DisableRemediation
& "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" -Scan -ScanType 1
'--- detections'; Get-MpThreatDetection | Format-List ThreatID, ProcessName, Resources, InitialDetectionTime
Get-MpThreat | Format-List ThreatName, Resources
Get-WinEvent -LogName 'Microsoft-Windows-Windows Defender/Operational' -MaxEvents 40 | Where-Object Id -in 1006,1007,1015,1116,1117,1121,1122,1125,1126,5001 | Format-List Id, Message
"program still there: $(Test-Path "$dir\recorder.exe")"
exit 0
