# The Package Cache: setup files that Windows still needs against those it doesn't.
# The machine comes with a full one (Visual Studio, .NET), and Python adds its own.
$roots = "$env:ProgramData\Package Cache", "$env:LOCALAPPDATA\Package Cache"
# Windows Installer's own answer: every installed product and where it wants its files from.
function Products {
  $m = New-Object -ComObject WindowsInstaller.Installer
  foreach ($code in $m.GetType().InvokeMember('Products', 'GetProperty', $null, $m, $null)) {
    $get = { param($n) try { $m.GetType().InvokeMember('ProductInfo', 'GetProperty', $null, $m, @($code, $n)) } catch {} }
    [pscustomobject]@{ code = $code; name = (& $get 'InstalledProductName'); source = (& $get 'InstallSource'); version = (& $get 'VersionString') }
  }
}
function In-Cache($r) { @($r.findings | Where-Object { $p = $_.target.path; $p -and ($roots | Where-Object { $p.StartsWith("$_\", 'OrdinalIgnoreCase') }) }) }
# Folders that an installed product or a line in Installed apps points into.
function Needed {
  $src = @((Products).source | Where-Object { $_ })
  $src += @(Get-Entries | ForEach-Object { $_.UninstallString; $_.QuietUninstallString; $_.BundleCachePath; $_.InstallSource } | Where-Object { $_ } | ForEach-Object { "$_".Trim('"') })
  @($roots | Where-Object { Test-Path $_ } | ForEach-Object { Get-ChildItem -LiteralPath $_ -Directory -Force } | ForEach-Object FullName | Where-Object { $p = $_; $src | Where-Object { "$_\".StartsWith("$p\", 'OrdinalIgnoreCase') } })
}
$r = Scan 'scan-0-before'
$all = @($roots | Where-Object { Test-Path $_ } | ForEach-Object { Get-ChildItem -LiteralPath $_ -Directory -Force })
$need = Needed
$got = In-Cache $r
Note "The machine came with $($all.Count) folders in the Package Cache; Windows Installer needs $($need.Count) of them. Residue offers $(@(Shown $r | Where-Object { $_ -in $got }).Count) and protects $(@($got | Where-Object protected).Count)"
$bad = @($got | Where-Object { !$_.protected -and $_.target.path -in $need })
Check 'Nothing that Windows Installer needs is offered' (!$bad.Count) (List $bad)

foreach ($v in '3.12', '3.13') { Check "Python $v was installed" (Installs "Python.Python.$v" @('--scope', 'user')) }
$r = Scan 'scan-1-installed'
$py = { @(Get-ChildItem -LiteralPath $roots[1] -Directory -Force -ErrorAction SilentlyContinue) }
$own = & $py
$bad = @(In-Cache $r | Where-Object { !$_.protected -and $_.target.path -in $own.FullName })
Check "While both are installed, none of their $($own.Count) folders is offered" (!$bad.Count -and $own.Count) (List $bad)

# Python cleans up after itself, so its folders are put back the way an uninstall that
# was cut off leaves them: the very same files.
Copy-Item -LiteralPath $roots[1] "$tmp\cache" -Recurse
Check 'Python 3.12 was uninstalled' (Uninstalls '^Python 3\.12\.[0-9]+ \(64-bit\)$')
$kept = @((& $py).Name)
foreach ($d in Get-ChildItem "$tmp\cache" -Directory -Force) { if ($d.Name -notin $kept) { Copy-Item -LiteralPath $d.FullName "$($roots[1])\$($d.Name)" -Recurse } }
$dead = @((& $py) | Where-Object { $_.Name -notin $kept })
$dead | ForEach-Object { $_; Get-ChildItem -LiteralPath $_.FullName -Recurse -Force } | ForEach-Object { $_.LastWriteTime = (Get-Date).AddDays(-9); $_.CreationTime = (Get-Date).AddDays(-9) }
$r = Scan 'scan-2-one-gone'
$need = Needed
$offer = @(In-Cache $r | Where-Object { !$_.protected })
$bad = @($offer | Where-Object { $_.target.path -in $need })
Check 'Nothing that Python 3.13 or the machine needs is offered' (!$bad.Count) (List $bad)
$mine = @($offer | Where-Object { $_.target.path -in $dead.FullName })
Check "The $($dead.Count) folders of Python 3.12 are found" ($dead.Count -and $mine.Count -eq $dead.Count) "$($mine.Count) offered; the others: $((@(In-Cache $r) | Where-Object { $_.target.path -in $dead.FullName -and $_.protected } | ForEach-Object { "$($_.target.path): $($_.protected)" }) -join '; ')"
Check 'None is selected at first' (!@($offer | Where-Object would_preselect).Count)
$script:while_away = {
  # Repair uses the kept setup files. It fails when one that is needed is gone.
  $e = @(Get-Entries | Where-Object { $_.DisplayName -like 'Python 3.13*' -and $_.BundleCachePath })[0]
  $p = Start-Process $e.BundleCachePath '/repair /quiet' -PassThru -Wait
  Check 'With all of them gone, Python 3.13 repairs itself' ($p.ExitCode -in 0, 3010) "code $($p.ExitCode)"
  $some = @(Products | Where-Object { $_.source -like "$($roots[0])\*" } | Sort-Object { Get-Random -SetSeed 5 } | Select-Object -First 4)
  foreach ($m in $some) {
    $p = Start-Process msiexec.exe "/fomus $($m.code) /qn /norestart" -PassThru -Wait
    Check "With all of them gone, Windows can repair $($m.name)" ($p.ExitCode -in 0, 3010) "code $($p.ExitCode)"
  }
}
if ($offer.Count) { Move-And-Back "$Out\scan-2-one-gone.json" $offer 'Setup files nothing needs' }
