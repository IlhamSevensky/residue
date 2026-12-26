# Only reads: what winget says about each, and the licence page of each setup. Nothing is accepted or installed.
. "$PSScriptRoot\ui.ps1"
$t = $tmp
foreach ($id in 'IObit.IObitUninstaller', 'GeekUninstaller.GeekUninstaller', 'HiBitSoftware.HiBitUninstaller', 'WiseCleaner.WiseProgramUninstaller') {
  "##### $id"
  foreach ($try in 1..3) { $s = winget show --id $id -e --source winget --disable-interactivity --accept-source-agreements 2>&1; if (!$LASTEXITCODE) { break }; Start-Sleep 5; winget source update --name winget | Out-Null }
  $s | Where-Object { "$_" -match 'Version|Publisher|Home|Licen|Agree|Copyright|Installer|Hash|Terms|Note' }
}
'##### hibitsoft.ir'
curl.exe -sSL --max-time 40 -o "$t\h.html" https://hibitsoft.ir/Uninstaller.html; if (Test-Path "$t\h.html") { $h = Get-Content "$t\h.html" -Raw; ($h -replace '(?s)<(script|style).*?</\1>', '' -replace '<[^>]+>', ' ' -replace '\s+', ' ').Substring(0, [Math]::Min(6000, ($h -replace '(?s)<(script|style).*?</\1>', '' -replace '<[^>]+>', ' ' -replace '\s+', ' ').Length)); [regex]::Matches($h, 'href="([^"]+)"') | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique | Select-Object -First 60 }
'##### geek.zip'
curl.exe -fsSL --max-time 60 -o "$t\geek.zip" https://geekuninstaller.com/geek.zip
Add-Type -AssemblyName System.IO.Compression.FileSystem
$z = [IO.Compression.ZipFile]::OpenRead("$t\geek.zip"); $z.Entries | ForEach-Object { "$($_.FullName) $($_.Length)" }; $z.Dispose()
$setups = @{}
winget download --id HiBitSoftware.HiBitUninstaller -e --source winget -d "$t\hibit" --disable-interactivity | Select-Object -Last 3
winget download --id IObit.IObitUninstaller -e --source winget -d "$t\iobit" --disable-interactivity | Select-Object -Last 3
winget download --id WiseCleaner.WiseProgramUninstaller -e --source winget -d "$t\wise" --disable-interactivity | Select-Object -Last 3
foreach ($d in 'hibit', 'iobit', 'wise') {
  "##### setup of $d"
  $f = @(Get-ChildItem "$t\$d" -Recurse -Include *.exe, *.msi)[0]; if (!$f) { 'no setup'; continue }
  $sig = Get-AuthenticodeSignature $f.FullName; "$($f.Name) $((Get-FileHash $f.FullName).Hash) $($sig.Status) $($sig.SignerCertificate.Subject)"
  $before = @([U]::Tops()); $p = Start-Process $f.FullName -PassThru
  $last = ''
  for ($step = 1; $step -le 5; $step++) {
    Start-Sleep 6; Shot "$d-$step"; $stop = $false; $pressed = $false
    foreach ($w in @([U]::Tops() | Where-Object { $_ -notin $before })) {
      "--- window [$([U]::Cls($w))] $([U]::Txt($w))"
      $kids = @([U]::Kids($w) | Where-Object { [U]::IsWindowVisible($_) })
      foreach ($k in $kids) { $x = [U]::Txt($k); if ($x) { "[$([U]::Cls($k))] $x" } }
      try { $AE::FromHandle($w).FindAll($TS::Descendants, $any) | ForEach-Object { if ($_.Current.Name) { "  a $($_.Current.ControlType.ProgrammaticName -replace 'ControlType.', '') $($_.Current.Name)" } } | Select-Object -First 60 } catch {}
      if ($kids | Where-Object { [U]::Txt($_) -match 'accept|agree' }) { $stop = $true; break }
      # Only a question about the language is passed.
      $b = $kids | Where-Object { [U]::Cls($_) -match 'Button' -and ([U]::Txt($_) -replace '&', '') -eq 'OK' } | Select-Object -First 1
      if ($b -and [U]::Txt($w) -match 'Language') { [U]::PostMessage($b, 0xF5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; $pressed = $true; break }
    }
    if ($stop -or (!$pressed -and $step -ge 2)) { break }
  }
  Get-Process | Where-Object { $_.Path -like "$t*" -or $_.Path -like "$env:TEMP\is-*" } | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep 2
}
