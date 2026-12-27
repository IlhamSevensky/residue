# Does the window open every time, and does it draw the same? This build and the one
# before it are started many times, by turns, and their pictures are compared.
$oldGui = (Resolve-Path "$OldDist\Residue-Staging-Portable.exe").Path
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch {}
(New-Object -ComObject Shell.Application).MinimizeAll()
Note "Graphics of this machine: $((Get-CimInstance Win32_VideoController).Name -join ', ')"
function Alike($a, $b) {
  $x = [System.Drawing.Bitmap]::new("$shots\$a.png"); $y = [System.Drawing.Bitmap]::new("$shots\$b.png"); $n = $same = 0
  for ($i = 5; $i -lt $W0; $i += 9) { for ($j = $CAP + 40; $j -lt $H0; $j += 9) { $n++; $p = $x.GetPixel($i, $j); $q = $y.GetPixel($i, $j); if ([Math]::Abs($p.R - $q.R) + [Math]::Abs($p.G - $q.G) + [Math]::Abs($p.B - $q.B) -lt 40) { $same++ } } }
  $x.Dispose(); $y.Dispose(); [Math]::Round(100 * $same / $n)
}
$log = @{ new = @(); old = @() }; $failed = @(); $blank = @()
foreach ($i in 1..8) {
  foreach ($set in @(@('new', $gui), @('old', $oldGui))) {
    # Every start as if for the first time, half of them with what was kept before.
    if ($i % 2) { Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue }
    $name = "$($set[0])-$('{0:00}' -f $i)"
    try { Start-App $set[1] } catch { $failed += "$name`: $_"; Get-Process | Where-Object Path -eq $set[1] | Stop-Process -Force; continue }
    $words = (Names).Count
    Shot $name
    # Every second start says that the last one ended by force, so it has another picture.
    $first = "$($set[0])-0$($i % 2 ? 1 : 2)"; $alike = Alike $first $name
    if ($alike -lt 97 -or $words -lt 8) { $blank += "$name`: $alike% like the first, $words texts" }
    $set2 = Get-Content "$data\settings.json" -Raw -ErrorAction SilentlyContinue
    $log[$set[0]] += [pscustomobject]@{ ms = $opened.ms; windows = $opened.windows; again = $opened.again; simple = [bool]($set2 -match 'drawing_failed_at') }
    Get-Process | Where-Object Path -eq $set[1] | Stop-Process -Force; Wait 500
    if ($i -gt 2 -and $alike -ge 97) { Remove-Item "$shots\$name.png" }
  }
}
foreach ($k in 'new', 'old') {
  $l = $log[$k]
  Note "$k build: opened $($l.Count) of 8 times, after $(($l.ms | Measure-Object -Minimum).Minimum) to $(($l.ms | Measure-Object -Maximum).Maximum) ms; started itself again $(@($l | Where-Object again).Count) times; more than one window $(@($l | Where-Object windows -gt 1).Count) times; drawn without the graphics card $(@($l | Where-Object simple).Count) times"
}
Check 'The window of this build opened every time' ($log.new.Count -eq 8) ($failed -join '; ')
Check 'It looked the same every time' (!@($blank | Where-Object { $_ -like 'new*' }).Count) ($blank -join '; ')
Note "This build next to the one before: $(Alike 'new-01' 'old-01')% of the points look the same"

# ---- Closing the window ends the program ----------------------------------------------
# Portable and installed, this build and the one before, first without any help
# program looking at the window, then after one did (as a screen reader does).
function Opens-And-Closes($exe, $look, $scan) {
  Get-Process | Where-Object Path -eq $exe | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 1
  $p = Start-Process $exe -PassThru; Start-Sleep 5; $p.Refresh()
  if ($look) { $script:win = $AE::FromHandle($p.MainWindowHandle); $script:hwnd = $p.MainWindowHandle; $null = Names; if ($scan) { Own-Window; Press-Scan } ; $script:win = $null; [GC]::Collect(); [GC]::WaitForPendingFinalizers() }
  $w = [Diagnostics.Stopwatch]::StartNew()
  $asked = $p.CloseMainWindow(); $ended = $p.WaitForExit(12000)
  if ($ended) { return "ends after $($w.ElapsedMilliseconds) ms" }
  $p.Refresh()
  $why = "asked $asked, still runs after 12 s, window $($p.MainWindowHandle), threads: $((@($p.Threads) | Group-Object { "$($_.ThreadState) $($_.WaitReason)" } | ForEach-Object { "$($_.Count) $($_.Name)" }) -join ', ')"
  # What someone sees who opens it again meanwhile.
  $q = Start-Process $exe -PassThru; Start-Sleep 6; $q.Refresh()
  $why += "; opened again: $($q.HasExited ? 'nothing opens' : "window '$($q.MainWindowTitle)' $($q.MainWindowHandle)")"
  Shot "still-there-$($script:nth++)"
  foreach ($x in $q, $p) { if (!$x.HasExited) { Stop-Process -Id $x.Id -Force } }
  "STAYS: $why"
}
$script:nth = 1
function Own-Window { [W]::SetWindowPos($hwnd, [IntPtr]::Zero, -7, $CAP, $W0 + 14, $H0 - $CAP + 7, 0x0040) | Out-Null; Wait 800 }
Start-Process $setupExe; Find-Window 'Residue Staging Setup'; Press-Fixed 'Install'; Await 'Open Residue Staging' 60 | Out-Null
Get-Process | Where-Object Path -eq $setupExe | Stop-Process -Force
$installed = @(Get-ChildItem $home1 -Filter *.exe)[0].FullName
$bad = @()
foreach ($set in @(@('portable', $gui), @('installed', $installed), @('the build before, portable', $oldGui))) {
  foreach ($how in @(@('not looked at', $false, $false), @('looked at', $true, $false), @('after a scan', $true, $true))) {
    $got = foreach ($n in 1..2) { Opens-And-Closes $set[1] $how[1] $how[2] }
    Note "Closing the window, $($set[0]), $($how[0]): $($got -join ' | ')"
    if ($set[0] -notlike 'the build*' -and $got -match 'STAYS') { $bad += "$($set[0]), $($how[0])" }
  }
}
Check 'Residue ends when its window is closed' (!$bad.Count) ($bad -join '; ')

# ---- An update closes the open window ------------------------------------------------------
# Setup without its own window, so that nothing here looks at Residue unless it means to.
$oldSetup = (Resolve-Path "$OldDist\Residue-Staging-Setup.exe").Path
function Updates($from, $look) {
  Get-Process | Where-Object Path -eq $installed | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 1
  $q = Start-Process $from '--quiet' -PassThru; $null = $q.Handle; if (!$q.WaitForExit(60000) -or $q.ExitCode) { return "STAYS: could not be installed first, $($q.ExitCode)" }
  $p = Start-Process $installed -PassThru; Start-Sleep 5; $p.Refresh()
  $held = $null
  if ($look) { $held = @($AE::FromHandle($p.MainWindowHandle).FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition)) }
  if ($look -eq 'let go') { $held = $null; [GC]::Collect(); [GC]::WaitForPendingFinalizers(); [GC]::Collect() }
  Remove-Item "$tmp\setup.txt" -ErrorAction SilentlyContinue
  $w = [Diagnostics.Stopwatch]::StartNew()
  $q = Start-Process $setupExe "--quiet --result `"$tmp\setup.txt`"" -PassThru; $null = $q.Handle; $null = $q.WaitForExit(60000)
  $new = (Get-FileHash $installed).Hash -eq (Get-FileHash $gui).Hash
  $said = "$(Get-Content "$tmp\setup.txt" -ErrorAction SilentlyContinue)"
  $n = @($held).Count
  if (!$q.ExitCode -and $new -and $p.HasExited) { "updated after $($w.ElapsedMilliseconds) ms" } else { "STAYS: exit code $($q.ExitCode), new program in place $new, the old one ended $($p.HasExited). $said" }
}
$bad = @()
foreach ($set in @(@('the build before', $oldSetup), @('the same build', $setupExe))) {
  foreach ($look in $null, 'hold', 'let go') {
    $got = foreach ($n in 1..2) { Updates $set[1] $look }
    Note "Updating $($set[0]) while it is open, $($look ? "its window was read by another program that $($look -eq 'hold' ? 'keeps looking' : 'let go')" : 'nothing else looks at its window'): $($got -join ' | ')"
    if (!$look -and $got -match 'STAYS') { $bad += $set[0] }
  }
}
Check 'An update closes the open Residue and puts the new one in place' (!$bad.Count) ($bad -join '; ')
