# Work that is cut off: Residue is ended by force at many moments while it moves or
# restores what real apps left. Nothing may be lost, whatever the moment.
$apps = @(
  @{ id = '7zip.7zip'; at = '7-Zip'; exe = '7zFM.exe' }
  @{ id = 'WinMerge.WinMerge'; at = 'WinMerge'; exe = 'WinMergeU.exe' }
  @{ id = 'VideoLAN.VLC'; at = 'VideoLAN\VLC'; exe = 'vlc.exe' }
  @{ id = 'qBittorrent.qBittorrent'; at = 'qBittorrent'; exe = 'qbittorrent.exe' }
)
$base = @(Shown (Scan 'scan-0-before') | ForEach-Object { Show-Target $_.target })
$apps = @($apps | Where-Object { (Installs $_.id @('--scope', 'machine')) -or (Installs $_.id) } | Where-Object { Find-App $_ })
foreach ($a in $apps) { Use "$($a.dir)\$($a.exe)" 8 | Out-Null }
$code = "$env:LOCALAPPDATA\Programs\VSCodium\VSCodium.exe"
if (Installs 'VSCodium.VSCodium') { if (Test-Path $code) { Use $code 15 | Out-Null } }
Scan 'scan-1-installed' | Out-Null
Uninstalls '^VSCodium' | Out-Null
foreach ($a in $apps) { Delete-By-Hand $a.dir | Out-Null }
$r = Scan 'scan-2-gone'
$file = "$Out\scan-2-gone.json"
$items = @(Offered $r | Where-Object { (Show-Target $_.target) -notin $base })
$prints = @{}; foreach ($f in $items) { $prints[$f.id] = Get-Print $f.target }
$ids = @($items.id)
Note "$($items.Count) items: $(($items | Group-Object { $_.target.kind } | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
. "$here\cutting.ps1"
Cut-Off $file $items 'Several apps'
$move = $quickest

# ---- A file of it is open in another program ----------------------------------------------
$f = @($items | Where-Object { $_.target.kind -eq 'folder' -and (Get-ChildItem -LiteralPath $_.target.path -Recurse -File -Force) })[0]
if ($f) {
  $open = [IO.File]::Open((Get-ChildItem -LiteralPath $f.target.path -Recurse -File -Force)[0].FullName, 'Open', 'Read', 'None')
  $said = (& $cli remove $file $f.id 2>&1) -join '; '
  $open.Dispose()
  Check 'A folder with an open file stays whole, and the reason is given' ((Get-Print $f.target) -ceq $prints[$f.id] -and $said -match 'Skipped') $said
}

# ---- The window: ended by force in the middle, then opened again -----------------------------
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch {}
Get-ChildItem $stores -Directory -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
$p = Start-Cli "remove `"$file`" $($ids -join ' ')"
while (!$p.HasExited -and !(Get-ChildItem $stores -Filter manifest.json -Recurse -Depth 1 -ErrorAction SilentlyContinue)) { }
& $sleep ([int]($move / 3))
$cut = !$p.HasExited; if ($cut) { $p.Kill() }; $p.WaitForExit()
Start-App $gui
Wait 1500; Shot '1-next-start'
$n = Names
Check 'The next start says what was interrupted' ($cut -and [bool]($n | Where-Object { $_ -match 'was interrupted' })) (($n | Where-Object { $_ -match 'interrupt|item|restore' }) -join ' | ')
if (All 'Restore') {
  Press-Fixed 'Restore'
  for ($i = 0; $i -lt 400 -and @(Quarantined | Where-Object { $_.state -in 'moved', 'restoring', 'moving', 'partial' }).Count; $i++) { Wait 250 }
  Wait 1500; Shot '2-restored'
}
$bad = & $changed
Check 'Restore in the window brings all of it back the same' (!$bad.Count) (List $bad)
Stop-Process -Id $app.Id -Force; Wait 800
Start-App $gui; Wait 1500; Shot '3-closed-by-force'
Note "After the window itself was ended by force it says: $((Names | Where-Object { $_ -match 'unexpectedly|interrupt' }) -join ' | ')"
