# One popular app on a throwaway Windows machine: record its installation, use it
# once, uninstall it with Residue, and compare what is really left with what Residue
# shows. The main question is whether Residue ever claims something wrong.
# See docs/cloud-tests.md. Never run this on a PC you care about.
param([Parameter(Mandatory)][string]$App, [string]$Dist = 'dist', [string]$Out = 'cloud-out',
  # hand: with Record an installation. none: Residue only comes to uninstall it. service: only the
  # service that records on its own. automatic: the service and by hand, compared with each other.
  [ValidateSet('hand', 'none', 'service', 'automatic')][string]$Recording = 'hand')
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This test installs and removes apps. It only runs on a GitHub runner.' }
$here = $PSScriptRoot
. "$here\lib.ps1"; . "$here\every.ps1"
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$shots = (New-Item -ItemType Directory -Force "$Out\shots").FullName
$tmp = (New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\cloud").FullName
$cli = (Resolve-Path "$Dist\residue-cli-staging.exe").Path
$data = "$env:LOCALAPPDATA\Residue Staging"
$a = (Get-Content "$here\popular.json" -Raw | ConvertFrom-Json).apps | Where-Object id -eq $App
if (!$a) { throw "no app '$App' in popular.json" }
$Automatic = $Recording -in 'service', 'automatic'
$plain = $Recording -in 'none', 'service' -or $a.record -eq $false   # installed without Record an installation
$row = [ordered]@{ id = $a.id; name = $a.name; residue = "$(& $cli --version)"; version = ''; type = ''; recorded = $null; automatic = ''; asked = 0; result = 'not run'; recording = $Recording; left = @(); shown = @(); missed = @(); held = @(); wrong = @(); restored = $null; notes = @(); all_left = @(); all_missed = @() }

function Mine($text) { $text -match $a.match }
# Listed as something that is or may be a leftover, also when it can only be viewed.
function Shown($report) { @($report.findings | Where-Object { !$_.protected }) }
function Offered($report) { @($report.findings | Where-Object { !$_.protected -and !$_.view_only }) }
function Scan($name) {
  & $cli scan --out "$Out\$name.json" | Out-Null
  if ($LASTEXITCODE) { throw "the scan '$name' failed" }
  Read-Report "$Out\$name.json"
}
function Listed { @(& $cli apps --json | ConvertFrom-Json -Depth 20) }

function Get-Setup {
  $dir = (New-Item -ItemType Directory -Force "$tmp\$($a.id)").FullName
  $opt = @('download', '--id', $a.winget, '-e', '--source', 'winget', '-d', $dir, '--disable-interactivity')
  if ($a.scope) { $opt += '--scope', $a.scope }
  if ($a.type) { $opt += '--installer-type', $a.type }
  if ($a.licence) { $opt += '--accept-package-agreements' }
  # winget's list of apps sometimes fails to load on a fresh machine.
  foreach ($try in 1..3) {
    $said = winget @opt 2>&1; $code = $LASTEXITCODE
    $yaml = @(Get-ChildItem $dir -Filter *.yaml)[0]
    if (!$code -and $yaml) { break }
    Start-Sleep 10; winget source update --name winget --disable-interactivity | Out-Null
  }
  if ($code -or !$yaml) { throw "winget could not get $($a.name): $(($said | Select-Object -Last 4) -join ' ')" }
  $text = Get-Content $yaml.FullName -Raw
  $read = { param($n) if ($text -match "(?m)^\s*(?:- )?$n\s*:\s*(.+?)\s*$") { $Matches[1].Trim("'", '"') } }
  $type = & $read 'NestedInstallerType'; if (!$type) { $type = & $read 'InstallerType' }
  $silent = & $read 'Silent'
  if (!$silent) { $silent = switch ($type) { 'inno' { '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-' } 'nullsoft' { '/S' } 'burn' { '/quiet /norestart' } { $_ -in 'msi', 'wix' } { '/qn /norestart' } } }
  $file = @(Get-ChildItem $dir -File | Where-Object Extension -in '.exe', '.msi', '.msix', '.msixbundle', '.appx', '.appxbundle')[0].FullName
  @{ file = $file; type = $type; version = (& $read 'PackageVersion'); args = "$silent $(& $read 'Custom')".Trim(); more = @(Get-ChildItem "$dir\Dependencies" -File -ErrorAction SilentlyContinue | ForEach-Object FullName) }
}
# Runs the command line in the background and gives up after a while.
function Run-Residue($arguments, $log, $seconds, [switch]$answer) {
  $p = Start-Process $cli $arguments -PassThru -NoNewWindow -RedirectStandardOutput "$Out\$log.txt" -RedirectStandardError "$Out\$log-errors.txt"
  $null = $p.Handle
  $script:asked = @()
  try {
    if ($answer) { $script:asked = @(Answer-Windows { $p.HasExited } $seconds) }
    elseif (!$p.WaitForExit($seconds * 1000)) { throw "residue $log did not end in $seconds s" }
  } finally { if (!$p.HasExited) { taskkill.exe /t /f /pid $p.Id | Out-Null } }
  $p.WaitForExit()
  $p.ExitCode
}
# ---- The service that records on its own ---------------------------------------
$notes = "$env:ProgramData\Residue Staging\recorder"
function Read-Notes { @(Get-ChildItem $notes -ErrorAction SilentlyContinue | Where-Object Name -match '^[0-9a-f]{16}\.json$' | ForEach-Object { Get-Content $_.FullName -Raw | ConvertFrom-Json -Depth 30 }) }
function Install-Recorder {
  $said = "$Out\setup.txt"
  $p = Start-Process "$Dist\Residue-Staging-Setup.exe" '--quiet', '--record-apps', '--result', "`"$said`"" -PassThru -Wait
  Check 'Residue is installed and its service listens' ($p.ExitCode -eq 0 -and (Get-Service ResidueStagingRecorder).Status -eq 'Running') "$(Get-Content $said -Raw -ErrorAction SilentlyContinue)"
}
# Until every installation it follows has ended.
function Wait-Notes($seconds = 300) {
  Start-Sleep 5
  for ($i = 0; $i -lt $seconds / 3 -and @(Read-Notes | Where-Object stage -ne 'done').Count; $i++) { Start-Sleep 3 }
}
function Compare-Automatic {
  Wait-Notes
  $found = @(Read-Notes)
  $row.notes += "the service wrote $($found.Count) notes: $(($found | ForEach-Object { "$($_.kind) by $(Split-Path $_.setup -Leaf), $($_.stage), heard after $($_.heard_from - $_.started) ms, $([int](($_.finished - $_.started) / 1000)) s, lost $($_.lost)$($_.gaps.Count ? ", $($_.gaps)" : '')" }) -join '; ')"
  Copy-Item $notes "$Out\notes" -Recurse -ErrorAction SilentlyContinue
  $p = Get-CimInstance Win32_Process -Filter "Name='residue-recorder-staging.exe'"
  if ($p) { $row.notes += "the service uses $([math]::Round($p.PrivatePageCount / 1MB, 1)) MB and used $([math]::Round(($p.KernelModeTime + $p.UserModeTime) / 1e7, 1)) s of the processor" }
  $byHand = $rec
  if ($byHand) { $byHand | ConvertTo-Json -Depth 20 | Set-Content "$Out\record-by-hand.json"; & $cli forget $main.identity.id | Out-Null }
  & $cli recordings *> "$Out\recordings.txt"
  $all = @(Get-ChildItem "$data\apps\*.json" -ErrorAction SilentlyContinue | ForEach-Object { Read-Report $_.FullName } | Where-Object { @($_.installs).automatic -contains $true })
  $all | ConvertTo-Json -Depth 20 | Set-Content "$Out\records-automatic.json"
  $auto = @($all | Where-Object { $_.app.id -eq $main.identity.id })[0]
  Check 'It was recorded without anyone asking' ([bool]$auto) (($all | ForEach-Object { "$($_.app.name): $(@($_.items).Count) items" }) -join '; ')
  if (!$auto) { $row.automatic = 'none'; return }
  $old = @($auto.items | Where-Object { Is-In $snap0 $_.target })
  Check 'Nothing on the automatic record was there before' (!$old.Count) (($old | ForEach-Object { Show-Target $_.target }) -join '; ')
  $has = @($auto.items | ForEach-Object { Show-Target $_.target })
  $within = { param($t, $list) $list | Where-Object { $t -eq $_ -or $t.StartsWith("$_\", 'OrdinalIgnoreCase') } }
  $row.automatic = "$($has.Count)"
  if ($byHand) {
    $hand = @($byHand.items | ForEach-Object { Show-Target $_.target })
    $less = @($hand | Where-Object { !(& $within $_ $has) })
    $more = @($has | Where-Object { !(& $within $_ $hand) })
    $row.automatic = "$($has.Count) of $($hand.Count), $($less.Count) missing"
    $unsure = @($auto.unconfirmed | Where-Object { $_ } | ForEach-Object { Show-Target $_.target })
    Check 'It holds everything that the recording by hand holds' (!$less.Count) (($less | ForEach-Object { "$_$($_ -in $unsure ? ' (not confirmed)' : '')" }) -join '; ')
    if ($more.Count) { $row.notes += "only on the automatic record, which also saw the first start: $($more -join '; ')" }
  }
  $why = @($auto.not_read | Where-Object { $_ })
  if ($why.Count) { $row.notes += "the automatic record says: $($why -join '; ')" }
}
function Close-App {
  Get-Process | Where-Object { $_.Path -and (Mine $_.Path) -and $_.Path -notlike "$tmp*" -and $_.Path -ne $setup.file } | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep 2
}

try {
  try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop | Out-Null } catch { Write-Host "resolution: $_" }
  $W0 = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width; $H0 = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height
  $personal = [ordered]@{}
  foreach ($p in 'Documents\my notes.txt', "Documents\$($a.name)\project 1.txt", 'Pictures\Holiday\beach.jpg', 'Downloads\invoice.pdf', 'Desktop\to do.txt') {
    $f = "$env:USERPROFILE\$p"
    New-Item -ItemType Directory -Force (Split-Path $f) | Out-Null
    Set-Content -LiteralPath $f "A made-up personal file: $p"
    $personal[$f] = (Get-FileHash -LiteralPath $f).Hash
  }

  # ---- Start clean: some apps come with the machine -----------------------------
  foreach ($e in Get-Entries | Where-Object { $_.DisplayName -match $a.main -or ($a.without -and $_.DisplayName -match $a.without) }) {
    $row.notes += "the machine came with $($e.DisplayName), removed first"
    # What that one left is still the app's own.
    if ($e.DisplayName -match $a.main) { $cameWith = $true }
    if ($e.PSChildName -match '^\{[0-9A-F-]{36}\}$') { Run-Setup msiexec.exe "/x $($e.PSChildName) /qn /norestart" }
    else { $u = $e.UninstallString -match '^"([^"]+)"' ? $Matches[1] : $e.UninstallString; Run-Setup $u '/S' }
    Start-Sleep 5
  }
  foreach ($r in $env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramData, $env:APPDATA, $env:LOCALAPPDATA) {
    Get-ChildItem -LiteralPath $r -Directory -Force -ErrorAction SilentlyContinue | Where-Object { $_.Name -match $a.main -or $_.Name -match "^$([regex]::Escape($a.name))" } | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
  }
  # What the app that came with the machine left, by the names in 'clean'.
  if ($a.clean) {
    foreach ($r in $env:ProgramData, $env:APPDATA, $env:LOCALAPPDATA) { Get-ChildItem -LiteralPath $r -Directory -Force -ErrorAction SilentlyContinue | Where-Object Name -match $a.clean | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue }
    foreach ($r in "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:PUBLIC\Desktop") { Get-ChildItem -LiteralPath $r -Recurse -Filter *.lnk -ErrorAction SilentlyContinue | Where-Object Name -match $a.clean | Remove-Item -Force -ErrorAction SilentlyContinue }
    Get-ChildItem HKCU:\Software, HKLM:\SOFTWARE, HKLM:\SOFTWARE\WOW6432Node -ErrorAction SilentlyContinue | Where-Object PSChildName -match $a.clean | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
  }
  $setup = Get-Setup
  # Where a person's download is. Residue must not take it for the app itself.
  if ($setup.file -match '\.(exe|msi)$') { $setup.file = (Move-Item $setup.file "$env:USERPROFILE\Downloads" -PassThru).FullName }
  $row.version = $setup.version; $row.type = $setup.type
  Write-Host "Setup: $(Split-Path $setup.file -Leaf), $($setup.type), $($setup.version), arguments '$($setup.args)'"
  if ($Automatic) { Install-Recorder }
  $listed0 = Listed
  $scan0 = Scan 'scan-0-before'
  $snap0 = Snap
  $classes0 = Class-Keys
  $every0 = Read-Everything

  # ---- Install, recorded ----------------------------------------------------------
  $store = $setup.file -match '\.(msix|appx)(bundle)?$'
  if ($store) {
    if ($setup.more) { Add-AppxPackage -Path $setup.file -DependencyPath $setup.more } else { Add-AppxPackage -Path $setup.file }
    $row.notes += 'a Store package: installed without a recording'
  } elseif ($a.limited) {
    # Refuses to install with administrator rights, which everything here has.
    runas.exe /trustlevel:0x20000 "`"$($setup.file)`" $($setup.args)" | Out-Null
    for ($i = 0; $i -lt 90 -and !(Get-Entries | Where-Object { $_.DisplayName -match $a.main }); $i++) { Start-Sleep 2 }
    $row.notes += 'installed without a recording: its setup refuses administrator rights'
  } elseif ($plain) {
    if ($setup.file -match '\.msi$') { Run-Setup msiexec.exe "/i `"$($setup.file)`" $($setup.args)" } else {
      Run-Setup $setup.file $setup.args
      # Windows remembers a program that was double-clicked here, but not one started by
      # a script, so the test adds the line itself.
      $mui = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache'
      if (!(Test-Path $mui)) { New-Item $mui -Force | Out-Null }
      New-ItemProperty $mui "$($setup.file).FriendlyAppName" -Value $a.name -Force | Out-Null
    }
    $row.notes += $Recording -eq 'service' ? 'installed like a person does; only the service saw it' : 'installed without a recording, as before Residue was there'
  } else {
    $code = Run-Residue "record `"$($setup.file)`" --args `"$($setup.args)`" --until-done" 'record' 900
    Check 'The installation was recorded' ($code -eq 0) (Get-Content "$Out\record-errors.txt" -Raw)
    if (Test-Path 'C:\Windows\Temp\recdump.txt') { Write-Host '---RECDUMP---'; Get-Content 'C:\Windows\Temp\recdump.txt' | Write-Host; Write-Host '---ENDRECDUMP---' }
  }
  for ($i = 0; $i -lt 30 -and !(Listed | Where-Object { $_.identity.name -match $a.main }); $i++) { Start-Sleep 2 }
  $known = @($listed0.identity.id)
  $fresh = @(Listed | Where-Object { $_.identity.id -notin $known })
  $main = @($fresh | Where-Object { $_.identity.name -match $a.main })[0]
  Check 'It is on the list of installed apps' ([bool]$main) (($fresh | ForEach-Object { "$($_.identity.name) [$($_.identity.id)]" }) -join '; ')
  if (!$main) { $row.result = 'not installed'; throw "$($a.name) is not on the list after its setup" }
  if ($fresh.Count -gt 1) { $row.notes += "its setup added $($fresh.Count) lines: $(($fresh | ForEach-Object { $_.identity.name }) -join ', ')" }
  $rec = @(Get-ChildItem "$data\apps\*.json" -ErrorAction SilentlyContinue | ForEach-Object { Read-Report $_.FullName } | Where-Object { $_.app.id -eq $main.identity.id })[0]
  if (!$store -and !$a.limited -and !$plain) {
    Check 'The recording belongs to this app' ([bool]$rec) $($rec ? "$($rec.items.Count) items" : '')
    if ($rec) {
      $row.recorded = $rec.items.Count
      $old = @($rec.items | Where-Object { Is-In $snap0 $_.target })
      Check 'Nothing on the record was there before the installation' (!$old.Count) (($old | ForEach-Object { Show-Target $_.target }) -join '; ')
    }
  }

  # ---- Use it once ------------------------------------------------------------------
  $exe = @($a.run | Where-Object { $_ } | ForEach-Object { Get-Item ([Environment]::ExpandEnvironmentVariables($_)) -ErrorAction SilentlyContinue })[0]
  if ($exe) {
    (New-Object -ComObject Shell.Application).MinimizeAll()
    if ($a.limited) { runas.exe /trustlevel:0x20000 "`"$($exe.FullName)`"" | Out-Null } else { Start-Process $exe.FullName -WorkingDirectory $exe.DirectoryName }
    Start-Sleep 20
    Shot '1-first-start'
  } elseif ($a.run) { $row.notes += "its program was not at $($a.run -join ' or ')" }
  Close-App
  if ($Automatic) { Compare-Automatic }
  $knows = $row.automatic -and $row.automatic -ne 'none'   # so Residue knows the setup file

  # ---- While it is installed, for someone who never used Residue before ----------------
  if (Test-Path $data) { Move-Item $data "$tmp\residue-data" }
  $scan1 = Scan 'scan-1-installed'
  Remove-Item $data -Recurse -Force
  if (Test-Path "$tmp\residue-data") { Move-Item "$tmp\residue-data" $data }
  $was = @(Shown $scan0 | ForEach-Object { Show-Target $_.target })
  $bad = @(Shown $scan1 | Where-Object { (Show-Target $_.target) -notin $was })
  Check 'While it is installed, a first scan offers nothing new' (!$bad.Count) (($bad | ForEach-Object { "$($_.class): $(Show-Target $_.target)" }) -join '; ')
  $row.wrong += @($bad | ForEach-Object { "offered while installed: $(Show-Target $_.target)" })

  # ---- Uninstall with Residue -----------------------------------------------------------
  $also = @($fresh | Where-Object { $_.identity.id -ne $main.identity.id })
  $services = { @(foreach ($o in $also) { Get-CimInstance Win32_Service | Where-Object { $_.PathName -match [regex]::Escape($o.identity.name) } | ForEach-Object Name }) }
  $theirServices = & $services
  $quiet = @((Get-Process).Id)
  $code = Run-Residue "uninstall `"$($main.identity.id)`" --out `"$Out\left.json`"" 'uninstall' 420 -answer
  $row.asked = $asked.Count
  $said = (Get-Content "$Out\uninstall.txt" -Raw) + (Get-Content "$Out\uninstall-errors.txt" -Raw)
  $row.result = $said -match 'Restart Windows to finish' ? 'restart needed' : $code -eq 0 ? 'uninstalled' : 'not uninstalled'
  Start-Sleep 3
  Close-App
  $still = @(Get-Entries | Where-Object { "$($_.PSPath)" -like "*\Uninstall\$(($main.identity.id -split ':', 3)[2])" })
  Check 'Residue says it was uninstalled' ($row.result -eq 'uninstalled') "asked $($asked.Count) times: $($asked -join ' | ')  $(($said -split "`n" | Where-Object { $_ -match 'Not uninstalled|Restart|still' }) -join ' ')"
  $lies = $row.result -eq 'uninstalled' -and ($still.Count -or ($exe -and (Test-Path -LiteralPath $exe.FullName)))
  Check 'When Residue says it is gone, it is gone' (!$lies) $($still.Count ? 'its line in Installed apps is still there' : $lies ? "$($exe.FullName) is still there" : '')
  if ($lies) { $row.wrong += 'called gone while its program is still there' }

  # ---- What is really left, against what is shown ------------------------------------------
  $snap2 = Snap
  $new = @(New-Since $snap2 $snap0)
  $left = @($new | Where-Object { Mine $_.path })
  # Only the outermost folder or key counts.
  $left = @($left | Where-Object { $p = $_; !($left | Where-Object { $_.kind -eq $p.kind -and $_.path -ne $p.path -and $p.path.StartsWith("$($_.path)\", 'OrdinalIgnoreCase') }) })
  $row.left = @($left | ForEach-Object { $_.path })
  $other = @($new | Where-Object { !(Mine $_.path) -and $_.path -notmatch 'Microsoft|Windows|Residue' })
  if ($other.Count) { $row.notes += "also new on the machine: $(($other | Select-Object -First 12).path -join '; ')" }
  $L = [pscustomobject]@{ findings = @() }
  $review = "$Out\left.json"
  if ($mui) {
    $kept = (Get-Item $mui).GetValueNames() -contains "$($setup.file).FriendlyAppName"
    $row.notes += "after the uninstall the setup file is $((Test-Path -LiteralPath $setup.file) ? 'there' : 'gone') and Windows $($kept ? 'remembers' : 'forgot') it"
    if (!$kept) {
      New-ItemProperty $mui "$($setup.file).FriendlyAppName" -Value $a.name -Force | Out-Null
      & $cli leftovers $main.identity.id --out $review *> "$Out\leftovers-remembered.txt"
    }
  }
  if (Test-Path $review) { $L = Read-Report $review }
  # Its own folders held back as someone else's. With a recording Residue knows the
  # setup file. Without one it may hold them back, but has to name that file.
  $foreign = { param($report) @($report.findings | Where-Object { $_.protected -match '^(Used|May be used) by ' -and (Mine (Show-Target $_.target)) }) }
  $held = & $foreign $L
  $leaf = Split-Path $setup.file -Leaf
  if ($plain -and !$knows) {
    $dumb = @($held | Where-Object { $_.protected -match 'by another app' })
    Check 'What is held back because of the setup file names that file' (!$dumb.Count) (($held | ForEach-Object { "$(Show-Target $_.target): $($_.protected)" }) -join '; ')
  } else {
    # Held for an app that is installed, such as one of the same maker, is right, as long
    # as the reason says who. The setup file or "another app" is no reason.
    $dumb = @($held | Where-Object { $_.protected -match 'by another app' -or $_.protected -like "*$leaf*" })
    Check 'What is held back says who holds it' (!$dumb.Count) (($held | ForEach-Object { "$(Show-Target $_.target): $($_.protected)" }) -join '; ')
    if ($a.holder) { Check "Its folders are held for $($a.holder)" ($held.Count -and @($held | Where-Object { $_.protected -like "*$($a.holder)*" }).Count -eq $held.Count) (($held | ForEach-Object { $_.protected } | Select-Object -Unique) -join '; ') }
  }
  $held = @($held | Where-Object { $_.protected -like "*$leaf*" -or $_.protected -match 'by another app' })
  if ($held.Count) {
    # What could be that other app: programs running now or started before.
    $could = @(Get-Process | ForEach-Object Path | Where-Object { $_ }) + @(foreach ($k in 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache', 'HKCU:\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store') { (Get-Item $k -ErrorAction SilentlyContinue)?.GetValueNames() -replace '\.(FriendlyAppName|ApplicationCompany)$', '' })
    $word = ($a.name -split '\W+' | Where-Object { $_.Length -ge 4 })[0]
    $row.notes += "programs with '$word' in their path, running or started before: $(($could | Where-Object { $_ -match $word } | Select-Object -Unique | ForEach-Object { "$_ $((Test-Path -LiteralPath $_) ? '' : '(gone)')" }) -join '; ')"
    Remove-Item $setup.file -Force
    & $cli leftovers $main.identity.id --out "$Out\left-2.json" *> "$Out\leftovers.txt"
    $again = Test-Path "$Out\left-2.json"
    $L2 = $again ? (Read-Report "$Out\left-2.json") : $L
    $row.notes += "held back: $(($held | ForEach-Object { Show-Target $_.target }) -join '; '). After deleting the setup file $leaf`: $($again ? (& $foreign $L2).Count : 'not checked') held back"
    if ($plain -and !$knows) { Check 'After deleting the setup file it holds nothing back' ($again -and !@(& $foreign $L2 | Where-Object { $_.protected -like "*$leaf*" }).Count) ((& $foreign $L2 | ForEach-Object { Show-Target $_.target }) -join '; ') }
    if ($again) { $review = "$Out\left-2.json"; $L = $L2 }
  }
  $offer = @(Offered $L)
  Save-Offers $L.findings $every0 "$Out\offers.json"
  $row.shown = @($offer | ForEach-Object { "$($_.class): $(Show-Target $_.target)" })
  # What the machine's own copy of this app left is the app's too.
  $itsOwn = { param($f) $cameWith -and (Mine "$(Show-Target $f.target) $($f.app_guess)") }
  $wrong = @($offer | Where-Object { ((Is-In $snap0 $_.target) -or (Was-Class $classes0 $_.target) -or (Was-There $every0 $_.target)) -and !(& $itsOwn $_) })
  Check 'Nothing is shown that was there before the app' (!$wrong.Count) (($wrong | ForEach-Object { Show-Target $_.target }) -join '; ')
  $row.wrong += @($wrong | ForEach-Object { "was there before: $(Show-Target $_.target)" })
  # Something its setup installed as an app of its own, such as a runtime other apps use too.
  $also = @(Listed | Where-Object { $_.identity.id -in @($also.identity.id) })
  $theirs = @(foreach ($o in $also) {
      $key = [regex]::Escape(($o.identity.id -split ':', 3)[-1]); $n = [regex]::Escape($o.identity.name)
      Shown $L | Where-Object { "$(Show-Target $_.target) $($_.evidence.detail -join ' ')" -match "$key|$n" } | ForEach-Object { "$(Show-Target $_.target) of $($o.identity.name)" }
    })
  Check 'Nothing is offered of an app that is still installed' (!$theirs.Count) ($theirs -join '; ')
  $row.wrong += @($theirs | ForEach-Object { "still installed: $_" })
  $mineDirs = @($personal.Keys | ForEach-Object { Split-Path $_ })
  $touch = @($offer | Where-Object { $p = "$($_.target.path)"; $p -and ($mineDirs | Where-Object { "$_\".StartsWith("$p\", 'OrdinalIgnoreCase') }) })
  Check 'No personal folder is shown' (!$touch.Count) (($touch | ForEach-Object { Show-Target $_.target }) -join '; ')
  $row.wrong += @($touch | ForEach-Object { "a personal folder: $(Show-Target $_.target)" })
  # Shown but protected counts as shown: Residue names it and says why it stays.
  # So does a part of it, or the folder or key it is in.
  $hit = { param($findings, $p) $findings | Where-Object { $at = "$(Place $_.target)"; $at -eq $p -or $at.StartsWith("$p\", 'OrdinalIgnoreCase') -or $p.StartsWith("$at\", 'OrdinalIgnoreCase') } | Select-Object -First 1 }
  $missed = @(); $row.held = @()
  foreach ($x in $left) {
    if (& $hit $offer $x.path) { continue }
    $f = & $hit $L.findings $x.path
    if (!$f -and $a.known -and $x.path -match $a.known) { $row.notes += "not in the review, on purpose: $($x.path)"; continue }
    if ($f) { $row.held += "$($x.path): $($f.protected)$($f.view_only)" } else { $missed += $x.path }
  }
  $row.missed = $missed
  Check 'Everything it left is shown' (!$missed.Count) ($missed -join '; ')

  # The same question for every key and value, also those only Windows writes: for the
  # comparison with and without a recording, not a check.
  $new = [Every]::Since((Read-Everything), $every0)
  $about = @($new | Where-Object { $_ -notmatch 'Residue' -and ((Mine $_) -or ($_ -like 'HKEY*' -and $_ -like '* > *' -and (Mine (Says $_)))) })
  $row.all_left = @([Every]::Outer([string[]]$about) | Sort-Object)
  $at = @($offer | ForEach-Object { Places-Of $_.target })
  $row.all_missed = @($row.all_left | Where-Object { $p = $_; !($at | Where-Object { $_ -eq $p -or $_.StartsWith("$p\", 'OrdinalIgnoreCase') -or $p.StartsWith("$_\", 'OrdinalIgnoreCase') -or $p.StartsWith("$_ > ", 'OrdinalIgnoreCase') }) })

  # ---- To Quarantine and back ------------------------------------------------------------------
  if ($offer.Count) {
    $prints = @{}; foreach ($f in $offer) { $prints[(Show-Target $f.target)] = Get-Print $f.target }
    $ids = @($offer.id)
    $said = (& $cli remove $review @ids --app $main.identity.id 2>&1) -join "`n"
    $said | Set-Content "$Out\remove.txt"
    $skipped = @($said -split "`n" | Where-Object { $_ -match '^Skipped' })
    if ($also.Count) {
      $gone = @(@($also.identity.id) | Where-Object { $_ -notin @((Listed).identity.id) }) + @($theirServices | Where-Object { $_ -notin (& $services) })
      Check "What else its setup installed is untouched ($($also.identity.name -join ', '))" (!$gone.Count) ($gone -join '; ')
      $row.wrong += @($gone | ForEach-Object { "taken from an installed app: $_" })
    }
    Check 'All of it moved to Quarantine' ($ids.Count -and !$skipped.Count -and $said -match 'In quarantine as') ($skipped -join '; ')
    if ($said -match 'In quarantine as (\S+)') {
      $group = $Matches[1]
      $moved = @($offer | Where-Object { $_.id -in $ids -and $null -eq (Get-Print $_.target) })
      $said = (& $cli restore $group 2>&1) -join ' '
      $diff = @($moved | Where-Object { (Get-Print $_.target) -cne $prints[(Show-Target $_.target)] })
      $row.restored = $moved.Count -and !$diff.Count
      foreach ($f in $diff) {
        $two = @(Compare-Object ("$($prints[(Show-Target $f.target)])" -split "`n") ("$(Get-Print $f.target)" -split "`n") | Select-Object -First 4 | ForEach-Object { "$($_.SideIndicator -eq '<=' ? 'was' : 'now') $("$($_.InputObject)".Trim())" })
        $row.notes += "not the same after the restore: $(Show-Target $f.target): $(($two -join ' / ') -replace '(?<=.{600}).+')"
      }
      Check "Restored the same ($($moved.Count) items)" $row.restored "$(($diff | ForEach-Object { Show-Target $_.target }) -join '; ') $($diff.Count ? $said : '')"
    }
  }

  # ---- A normal scan afterwards, and everything that is not this app ---------------------------
  $scan2 = Scan 'scan-2-after'
  Save-Offers @(Shown $scan2 | Where-Object { (Show-Target $_.target) -notin $was }) $every0 "$Out\offers-later.json"
  $bad = @(Shown $scan2 | Where-Object { (Show-Target $_.target) -notin $was -and ((Is-In $snap0 $_.target) -or (Was-Class $classes0 $_.target) -or (Was-There $every0 $_.target)) -and !(& $itsOwn $_) })
  Check 'A scan afterwards blames nothing that was there before' (!$bad.Count) (($bad | ForEach-Object { "$($_.class): $(Show-Target $_.target)" }) -join '; ')
  $row.wrong += @($bad | ForEach-Object { "a later scan offers: $(Show-Target $_.target)" })
  # ---- What its updater left, with its folder deleted by hand: each item must either go
  # and come back the same, or be refused and still be there -------------------------------
  if ($a.break -and (Test-Path -LiteralPath $a.break)) {
    $starts = { @(Get-ScheduledTask | Where-Object { Mine "$($_.TaskPath)$($_.TaskName)" } | ForEach-Object { "task $($_.TaskPath)$($_.TaskName)" }) + @(Get-CimInstance Win32_Service | Where-Object { Mine $_.PathName } | ForEach-Object { "service $($_.Name)" }) }
    $had = & $starts
    Get-CimInstance Win32_Service | Where-Object { Mine $_.PathName } | ForEach-Object { Stop-Service $_.Name -Force -ErrorAction SilentlyContinue }
    Close-App
    Remove-Item -LiteralPath $a.break -Recurse -Force
    $scan3 = Scan 'scan-3-folder-deleted'
    $dead = @(Shown $scan3 | Where-Object { $_.target.kind -in 'task', 'service' -and (Mine (Show-Target $_.target)) })
    Check "With $($a.break) deleted, what started programs in it is listed" ($dead.Count -eq $had.Count) "$($dead.Count) of $($had.Count): $($had -join '; ')"
    if ($dead.Count) {
      $prints = @{}; foreach ($f in $dead) { $prints[(Show-Target $f.target)] = Get-Print $f.target }
      $ids = @($dead.id)
      $said = (& $cli remove "$Out\scan-3-folder-deleted.json" @ids 2>&1) -join "`n"
      $said | Set-Content "$Out\remove-folder-deleted.txt"
      $row.notes += "with its folder deleted: $(($said -split "`n" | Where-Object { $_ -match '^(Moved|Skipped)' }) -join '; ')"
      $lied = @(foreach ($f in $dead) {
          $n = (Show-Target $f.target) -replace '^(task|service) ', ''
          $moved = [bool]($said -split "`n" | Where-Object { $_ -like 'Moved*' -and $_.Contains($n) })
          if ($moved -eq ($null -ne (Get-Print $f.target))) { $f }
        })
      $odd = @($dead | Where-Object { [bool]$_.view_only -ne ($null -ne (Get-Print $_.target)) -or ($_.view_only -and $_.would_preselect) })
      Check 'What it refuses is View only and not selected, the rest moved' (!$odd.Count) (($dead | ForEach-Object { "$(Show-Target $_.target): $($_.view_only ? "View only, $($_.view_only)" : 'offered')$($_.would_preselect ? ', selected' : '')" }) -join '; ')
      Check 'What it says it moved or skipped is true' (!$lied.Count) (($lied | ForEach-Object { Show-Target $_.target }) -join '; ')
      if ($said -match 'In quarantine as (\S+)') { $back = (& $cli restore $Matches[1] 2>&1) -join ' ' }
      $diff = @($dead | Where-Object { (Get-Print $_.target) -cne $prints[(Show-Target $_.target)] })
      Check "All $($dead.Count) are there again, the same" (!$diff.Count) "$(($diff | ForEach-Object { Show-Target $_.target }) -join '; ') $($diff.Count ? $back : '')"
    }
  }
  if ($Automatic) {
    Wait-Notes
    $more = @(Read-Notes)
    Check 'Uninstalling and the rest made no recording' (!$more.Count) (($more | ForEach-Object { "$($_.kind) by $($_.setup)" }) -join '; ')
  }
  $now = @((Listed).identity.id)
  $lost = @($listed0 | Where-Object { $_.identity.id -notin $now })
  Check 'All other apps are still installed' (!$lost.Count) (($lost | ForEach-Object { $_.identity.name }) -join '; ')
  $hurt = @($personal.Keys | Where-Object { !(Test-Path -LiteralPath $_) -or (Get-FileHash -LiteralPath $_).Hash -ne $personal[$_] })
  Check 'All personal files are unchanged' (!$hurt.Count) ($hurt -join '; ')
} catch {
  Check 'The test ran to its end' $false "$_ at $($_.InvocationInfo.PositionMessage -replace '\s+', ' ')"
  try { Shot 'where-it-stopped' } catch {}
} finally {
  $real = @($checks | Where-Object { $null -ne $_.ok })
  $failed = @($real | Where-Object { !$_.ok })
  $row.passed = $real.Count - $failed.Count; $row.failed = $failed.Count; $row.checks = $checks
  $row | ConvertTo-Json -Depth 6 | Set-Content "$Out\app.json"
}
if ($failed.Count) { Write-Host "::error::$($a.name): $($failed.Count) checks failed"; exit 1 }
