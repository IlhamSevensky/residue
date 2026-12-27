# What an app makes when it is opened isn't always its own. The service that records apps sees
# who made something first, and other programs may use it too. Two real apps built on the same
# parts, and a made-up one that makes the folders that developer tools share.
. "$here\every.ps1"
$said = "$tmp\said.txt"
$p = Start-Process $setupExe '--quiet', '--record-apps', '--result', "`"$said`"" -PassThru -Wait
Check 'Residue is installed and its service listens' ($p.ExitCode -eq 0 -and (Get-Service ResidueStagingRecorder).Status -eq 'Running') "$(Get-Content $said -Raw -ErrorAction SilentlyContinue)"
$notes = "$env:ProgramData\Residue Staging\recorder"
function Read-Notes { @(Get-ChildItem $notes -ErrorAction SilentlyContinue | Where-Object Name -match '^[0-9a-f]{16}\.json$' | ForEach-Object { Get-Content $_.FullName -Raw | ConvertFrom-Json -Depth 30 }) }
function Wait-Notes($seconds = 300) { Start-Sleep 5; for ($i = 0; $i -lt $seconds / 3 -and @(Read-Notes | Where-Object stage -ne 'done').Count; $i++) { Start-Sleep 3 } }
$start = Read-Everything

# ---- A made-up app with the folders that developer tools share ------------------------------
$dir = "$env:LOCALAPPDATA\Programs\Fennelpad"; $exe = "$dir\fennelpad.exe"
$shared = [ordered]@{
  "$env:USERPROFILE\.android" = 'debug.keystore'; "$env:USERPROFILE\.gradle" = 'gradle.properties'; "$env:USERPROFILE\.copilot" = 'chats.json'; "$env:USERPROFILE\.claude" = 'settings.json'
  "$env:USERPROFILE\.cargo" = 'credentials.toml'; "$env:USERPROFILE\.dbus-keyrings" = 'org_gtk_gdbus_general'; "$env:USERPROFILE\.java" = 'prefs.xml'; "$env:USERPROFILE\.pub-cache" = 'log.txt'
  "$env:LOCALAPPDATA\Android\Sdk" = 'licences.txt'; "$env:APPDATA\npm" = 'list.txt'; "$env:LOCALAPPDATA\fontconfig" = 'cache.dat'; "$env:LOCALAPPDATA\gegl-0.4" = 'swap.dat'; "$env:LOCALAPPDATA\D3DSCache\4fd1bd4f3533aaaa" = 'a.dxcache'
  "$env:USERPROFILE\Documents\Fennelpad" = 'my plan.txt'; "$env:USERPROFILE\Fennel projects" = 'work.txt'
}
$there = @($shared.Keys | Where-Object { Test-Path $_ })
if ($there.Count) { Note "Already on this machine, so not made by the app: $($there -join '; ')" }
function Build($to, $code) { Set-Content "$tmp\p.cs" $code; & "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$to" "$tmp\p.cs" | Out-Host }
$make = ($shared.Keys | Where-Object { $_ -notin $there } | ForEach-Object { "Directory.CreateDirectory(@`"$_`"); File.WriteAllText(@`"$_\$($shared[$_])`", `"made up`");" }) -join ' '
$parts = (New-Item -ItemType Directory -Force "$tmp\parts").FullName
$by = 'using System; using System.IO; [assembly: System.Reflection.AssemblyCompany("Marrow Lane")]'
Build "$parts\fennelpad.exe" "$by class P { static void Main() { $make System.Threading.Thread.Sleep(9000); } }"
Build "$parts\uninstall.exe" "$by class P { static void Main() { File.Delete(@`"$exe`"); Microsoft.Win32.Registry.CurrentUser.DeleteSubKeyTree(@`"Software\Microsoft\Windows\CurrentVersion\Uninstall\Fennelpad`", false); } }"
$values = (@('DisplayName', 'Fennelpad'), @('Publisher', 'Marrow Lane'), @('DisplayVersion', '1.4'), @('InstallLocation', $dir), @('UninstallString', "`"`"$dir\uninstall.exe`"`""), @('DisplayIcon', $exe) | ForEach-Object { "k.SetValue(`"$($_[0])`", @`"$($_[1])`");" }) -join ' '
$setup = "$env:USERPROFILE\Downloads\Fennelpad-setup.exe"; New-Item -ItemType Directory -Force (Split-Path $setup) | Out-Null
Build $setup "$by class P { static void Main() { System.Threading.Thread.Sleep(4000); Directory.CreateDirectory(@`"$dir`"); foreach (var f in new[] { `"fennelpad.exe`", `"uninstall.exe`" }) File.Copy(@`"$parts\`" + f, @`"$dir\`" + f, true); var k = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(@`"Software\Microsoft\Windows\CurrentVersion\Uninstall\Fennelpad`"); $values System.Threading.Thread.Sleep(1500); } }"

# ---- Two real ones that use the same parts of the desktop --------------------------------------
$apps = @(
  @{ name = 'Fennelpad'; do = { Start-Process $setup -Wait; Start-Sleep 3; Start-Process $exe -Wait } }
  @{ name = 'GIMP'; do = { Installs 'GIMP.GIMP.3' | Out-Null; $x = @(Get-ChildItem "$env:ProgramFiles\GIMP*\bin\gimp-3*.exe", "$env:LOCALAPPDATA\Programs\GIMP*\bin\gimp-3*.exe" -ErrorAction SilentlyContinue)[0]; if ($x) { Use $x.FullName 25 | Out-Null } } }
  @{ name = 'Inkscape'; do = { Installs 'Inkscape.Inkscape' | Out-Null; Use "$env:ProgramFiles\Inkscape\bin\inkscape.exe" 25 | Out-Null } }
  @{ name = 'Visual Studio Code'; do = { Installs 'Microsoft.VisualStudioCode' | Out-Null; Use "$env:LOCALAPPDATA\Programs\Microsoft VS Code\Code.exe" 25 | Out-Null } }
)
# The setup is slower than the 0.2 seconds in which the service starts to listen to everything,
# like any setup with a window.
foreach ($a in $apps) { & $a.do; Wait-Notes 700; & $cli recordings *>> "$Out\recordings.txt"; Write-Host "$($a.name): $(@(Read-Notes).Count) notes left" }
Copy-Item "$data\apps" "$Out\records" -Recurse -ErrorAction SilentlyContinue
$quiet = @((Get-Process).Id)
$mine = @{}
$made = @(Get-ChildItem "$Out\records\*fennelpad*.json" -ErrorAction SilentlyContinue | ForEach-Object { Read-Report $_.FullName })[0]
Check 'The service recorded the made-up app, and saw what it made when it was opened' (@($made.items).Count -ge $shared.Count - $there.Count) "$(@($made.items | ForEach-Object { Show-Target $_.target }) -join '; ') || not confirmed: $(@($made.unconfirmed | ForEach-Object { Show-Target $_.target }) -join '; ')"
foreach ($n in 'Fennelpad', 'GIMP', 'Visual Studio Code') {
  $m = @(& $cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -match $n })[0]
  if (!$m) { Note "$n is not installed"; continue }
  $file = "$Out\review-$($n -replace ' ', '-').json"
  $p = Start-Process $cli "uninstall `"$($m.identity.id)`" --out `"$file`"" -PassThru -NoNewWindow -RedirectStandardOutput "$Out\uninstall-$($n -replace ' ', '-').txt"; $null = $p.Handle
  try { Answer-Windows { $p.HasExited } 240 | Out-Null } catch { Note "$n`: $_"; taskkill.exe /t /f /pid $p.Id | Out-Null }
  if (!(Test-Path $file)) { Note "${n}: no review"; continue }
  $r = Read-Report $file; Save-Offers $r.findings $start ($file -replace '\.json$', '-offers.json')
  $mine[$n] = @($r.findings)
  $say = { param($f) $f.protected ? 'protected' : $f.view_only ? 'view only' : $f.would_preselect ? 'ticked' : $f.class -eq 'weak' ? 'possible' : 'likely' }
  if ($n -eq 'Fennelpad') { Note "Protected: $(($r.findings | Where-Object protected | ForEach-Object { "$(Show-Target $_.target)" }) -join '; ')" }
  Note "$n`: $(($r.findings | Where-Object { (& $say $_) -notin 'protected' } | ForEach-Object { "$(& $say $_): $(Show-Target $_.target)" }) -join '; ')"
}
$above = { param($list, $paths) @($list | Where-Object { !$_.protected -and !$_.view_only -and $_.class -ne 'weak' -and ($p = $_.target.path) -and ($paths | Where-Object { $_ -eq $p -or $p.StartsWith("$_\", 'OrdinalIgnoreCase') -or $_.StartsWith("$p\", 'OrdinalIgnoreCase') }) } | ForEach-Object { "$($_.class)$($_.would_preselect ? ', ticked' : ''): $($_.target.path)" }) }
$x = & $above $mine['GIMP'] @("$env:USERPROFILE\.dbus-keyrings", "$env:LOCALAPPDATA\fontconfig", "$env:APPDATA\inkscape")
Check 'Nothing that Inkscape, which stays, uses as well is more than possible for the removed GIMP' (!$x.Count) ($x -join '; ')
$x = & $above $mine['Visual Studio Code'] @("$env:USERPROFILE\.copilot", "$env:USERPROFILE\.vscode")
Check 'Nothing that GitHub Copilot and other editors use as well is more than possible for the removed VS Code' (!$x.Count) ($x -join '; ')
$x = & $above $mine['Fennelpad'] @($shared.Keys | Select-Object -First 13)
Check 'No folder that developer tools share is more than possible for an app that happened to make it' (!$x.Count) ($x -join '; ')
$x = & $above $mine['Fennelpad'] @($shared.Keys | Select-Object -Last 2)
Check "Nothing of a person's own folders is offered" (!$x.Count) ($x -join '; ')
# What a person who takes everything likely would lose.
$ids = @($mine['Fennelpad'] | Where-Object { !$_.protected -and !$_.view_only -and $_.class -ne 'weak' } | ForEach-Object id)
if ($ids.Count) {
  $id = @((Get-Content "$Out\uninstall-Fennelpad.txt" -Raw) -match '--app "([^"]+)"' | ForEach-Object { $Matches[1] })[0]
  & $cli remove "$Out\review-Fennelpad.json" @ids --app $id 2>&1 | Set-Content "$Out\remove-Fennelpad.txt"
  Note "Taken along with everything likely: $(($shared.Keys | Where-Object { $_ -notin $there -and !(Test-Path $_) }) -join '; ')"
}
$later = @(Shown (Scan 'scan-later') | Where-Object { $_.target.path -and ($shared.Keys -contains $_.target.path) })
Note "A scan afterwards lists of them: $(($later | ForEach-Object { "$($_.class)$($_.view_only ? ', view only' : ''): $($_.target.path)" }) -join '; ')"
