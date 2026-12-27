# Folders of games that Steam no longer has. The Steam program is real. Games need an
# account, so the games are made up: files with the names and form that Steam uses.
if (!(Installs 'Valve.Steam')) { throw 'Steam could not be installed' }
$steam = "${env:ProgramFiles(x86)}\Steam"
Use "$steam\steam.exe" 60 | Out-Null
Get-Process steam*, gameoverlayui -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
$second = 'C:\Games\SteamLibrary'
$libs = "$steam\steamapps", "$second\steamapps"
Note "Steam's own records after its first start: $((Get-ChildItem "$steam\steamapps", "$steam\config" -File -ErrorAction SilentlyContinue).Name -join ', ')"
foreach ($l in $libs) { New-Item -ItemType Directory -Force "$l\common" | Out-Null }
$esc = { param($p) $p -replace '\\', '\\' }
$vdf = "`"libraryfolders`"`n{`n`t`"0`"`n`t{`n`t`t`"path`"`t`t`"$(& $esc $steam)`"`n`t`t`"apps`"`n`t`t{`n`t`t`t`"900001`"`t`t`"1048576`"`n`t`t}`n`t}`n`t`"1`"`n`t{`n`t`t`"path`"`t`t`"$(& $esc $second)`"`n`t`t`"apps`"`n`t`t{`n`t`t`t`"900002`"`t`t`"1048576`"`n`t`t}`n`t}`n}`n"
foreach ($f in "$steam\steamapps\libraryfolders.vdf", "$steam\config\libraryfolders.vdf") { New-Item -ItemType Directory -Force (Split-Path $f) | Out-Null; Set-Content $f $vdf -NoNewline }
function Game($lib, $id, $dir, $state = 4) {
  if ($id) { Set-Content "$lib\appmanifest_$id.acf" "`"AppState`"`n{`n`t`"appid`"`t`t`"$id`"`n`t`"name`"`t`t`"$dir`"`n`t`"StateFlags`"`t`t`"$state`"`n`t`"installdir`"`t`t`"$dir`"`n}`n" -NoNewline }
  New-Item -ItemType Directory -Force "$lib\common\$dir\Mods" | Out-Null
  Set-Content "$lib\common\$dir\Mods\my mod.txt" "made up, $dir"
  $b = [byte[]]::new(2MB); [Random]::new(7).NextBytes($b); [IO.File]::WriteAllBytes("$lib\common\$dir\data.pak", $b)
}
Game $libs[0] 900001 'Tidepool'
Game $libs[1] 900002 'Lantern Keep'
Game $libs[1] 900003 'Half Loaded' 1026          # still downloading
Game $libs[0] $null 'Copperfield'                 # left
Game $libs[0] $null 'Tidepool 2'                  # left; its name begins with an installed game's
Game $libs[1] $null 'Old Harbor'                  # left
New-Item -ItemType Directory -Force "$($libs[0])\common\Steamworks Shared\_CommonRedist" | Out-Null
$common = { param($r) @(Shown $r | Where-Object { $_.target.path -match '\\steamapps\\' }) }
$r = Scan 'scan-1'
$got = @(& $common $r)
$want = "$($libs[0])\common\Copperfield", "$($libs[1])\common\Old Harbor"
Check 'Both folders without a game are offered, in both libraries' (!@($want | Where-Object { $_ -notin $got.target.path }).Count) (List $got)
Check 'No installed game, download or shared folder of Steam is offered' (!@($got | Where-Object { $_.target.path -notin $want -and $_.target.path -notlike '*Tidepool 2' }).Count) (List $got)
Note "Tidepool is installed, and Tidepool 2 is $(@($got | Where-Object { $_.target.path -like '*Tidepool 2' }).Count ? 'offered' : 'not offered: its name begins with that of the installed game')"
Check 'None of them is selected at first' (!@($got | Where-Object would_preselect).Count)
$bad = @(Shown $r | Where-Object { $_.target.path -and "$steam\".StartsWith("$($_.target.path)\", 'OrdinalIgnoreCase') })
Check 'Steam itself is not offered' (!$bad.Count) (List $bad)
Move-And-Back "$Out\scan-1.json" $got 'Folders of games that are gone'

# A record that can't be read: then nothing in that library is certain.
Set-Content "$($libs[1])\appmanifest_900004.acf" 'not a Steam record' -NoNewline
$r = Scan 'scan-2-unreadable-record'
$got = @(& $common $r)
Check 'With one record unreadable, nothing in that library is offered' (!@($got | Where-Object { $_.target.path -like "$second*" }).Count) (List $got)
Check 'The other library is still looked at' ($want[0] -in $got.target.path)
Note "Coverage says: $(($r.coverage | Where-Object source -eq 'steam_libraries' | ForEach-Object { "$($_.status) $($_.reason)" }) -join '; ')"
Remove-Item "$($libs[1])\appmanifest_900004.acf"
# The record of a game comes back after the scan, as when it is installed again.
$r = Scan 'scan-3'
$f = @(& $common $r | Where-Object { $_.target.path -eq $want[1] })[0]
Set-Content "$($libs[1])\appmanifest_900005.acf" "`"AppState`"`n{`n`t`"appid`"`t`t`"900005`"`n`t`"name`"`t`t`"Old Harbor`"`n`t`"StateFlags`"`t`t`"4`"`n`t`"installdir`"`t`t`"Old Harbor`"`n}`n" -NoNewline
$said = (& $cli remove "$Out\scan-3.json" $f.id 2>&1) -join ' '
Check 'A game installed again after the scan is refused' ($LASTEXITCODE -ne 0 -and (Test-Path "$($want[1])\data.pak")) $said
