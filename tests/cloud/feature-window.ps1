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
foreach ($i in 1..24) {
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
  Note "$k build: opened $($l.Count) of 24 times, after $(($l.ms | Measure-Object -Minimum).Minimum) to $(($l.ms | Measure-Object -Maximum).Maximum) ms; started itself again $(@($l | Where-Object again).Count) times; more than one window $(@($l | Where-Object windows -gt 1).Count) times; drawn without the graphics card $(@($l | Where-Object simple).Count) times"
}
Check 'The window of this build opened every time' ($log.new.Count -eq 24) ($failed -join '; ')
Check 'It looked the same every time' (!@($blank | Where-Object { $_ -like 'new*' }).Count) ($blank -join '; ')
Note "This build next to the one before: $(Alike 'new-01' 'old-01')% of the points look the same"
