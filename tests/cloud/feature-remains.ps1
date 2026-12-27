# What takes away the two firewall rules and the account's folder that the service leaves.
$service = 'ResidueStagingRecorder'; $program = "$home1\residue-recorder-staging.exe"
function Quietly($exe, $line) { $q = Start-Process $exe "$line --result `"$tmp\said.txt`"" -PassThru; $null = $q.Handle; $null = $q.WaitForExit(120000); "exit code $($q.ExitCode)" }
function Rules { $f = Get-Item 'HKLM:\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\RestrictedServices\Configurable\System'; @($f.GetValueNames() | Where-Object { "$($f.GetValue($_))" -match 'Residue' }).Count }
Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class Prof { [DllImport("userenv.dll", CharSet=CharSet.Unicode, SetLastError=true)] public static extern bool DeleteProfileW(string sid, string path, string pc); }'
$sid = (sc.exe showsid $service | Where-Object { $_ -match 'S-1-5-80-[\d-]+' } | ForEach-Object { $Matches[0] })
$dir = "$env:WINDIR\ServiceProfiles\$service"
Note "Installed: $(Quietly $setupExe '--quiet --record-apps'), rules $(Rules), folder $(Test-Path $dir)"
Start-Sleep 5
Note "Files in the folder: $((Get-ChildItem $dir -Recurse -Force -ErrorAction SilentlyContinue | Select-Object -First 12 | ForEach-Object FullName) -join '; ')"
Note "Removed: $(Quietly "$home1\residue-staging.exe" '--uninstall --quiet --remove-data --delete-quarantine')"; Start-Sleep 8
Note "Left: rules $(Rules), folder $(Test-Path $dir), files $(@(Get-ChildItem $dir -Recurse -Force -ErrorAction SilentlyContinue).Count)"
$r = (New-Object -ComObject HNetCfg.FwPolicy2).ServiceRestriction
foreach ($path in '', $program) {
  try { $r.RestrictService($service, $path, $false, $false); $e = 'no error' } catch { $e = "$($_.Exception.GetBaseException().Message) $('{0:x}' -f $_.Exception.GetBaseException().HResult)" }
  Start-Sleep 2; Note "RestrictService off with the program '$path': $e; rules now $(Rules)"
}
$ok = [Prof]::DeleteProfileW($sid, $null, $null); $e = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
Note "DeleteProfile without a path: $ok, error $e, folder $(Test-Path $dir)"
$ok = [Prof]::DeleteProfileW($sid, $dir, $null); $e = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
Note "DeleteProfile with its path: $ok, error $e, folder $(Test-Path $dir)"
$k = Get-Item "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$sid" -ErrorAction SilentlyContinue
if ($k) { Note "Its line: $(($k.GetValueNames() | ForEach-Object { "$_=$($k.GetValue($_))" }) -join ', '); loaded: $(Test-Path "Registry::HKEY_USERS\$sid")" }
Check 'Looked' $true
