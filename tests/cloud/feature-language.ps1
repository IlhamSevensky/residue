# The app and its setup in Indonesian, on video, screen by screen, then the same window
# dark, light, small, and drawn without the graphics card. Every text on a screen is
# compared with the English one it was translated from.
$po = @{}; $id = $null; $str = $null; $on = $null
foreach ($l in (Get-Content "$here\..\..\crates\text\lang\id\LC_MESSAGES\residue-app.po") + '') {
  if ($l -match '^(msgid|msgid_plural|msgstr|msgstr\[\d\]) "(.*)"$') {
    $on = $Matches[1]; $v = $Matches[2]
    if ($on -eq 'msgid') { $id = $v } elseif ($on -like 'msgstr*') { $str = $v }
  } elseif ($l -match '^"(.*)"$') { if ($on -eq 'msgid') { $id += $Matches[1] } elseif ($on -like 'msgstr*') { $str += $Matches[1] } }
  elseif ($id -and $null -ne $str) { $un = { param($s) $s -replace '\\n', "`n" -replace '\\"', '"' }; $po[(& $un $id)] = (& $un $str); $id = $str = $null }
}
Note "$($po.Count) texts are translated"
# The Indonesian text for an English one.
function T($en, $with) { if (!$po.ContainsKey($en)) { throw "no translation of '$en'" }; $po[$en] -replace '\{0\}', $with }
$product = 'Residue Staging'
$light = 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize'
if (!(Test-Path $light)) { New-Item $light | Out-Null }
function Theme($on) { foreach ($n in 'AppsUseLightTheme', 'SystemUsesLightTheme') { Set-ItemProperty $light $n $on -Type DWord } }
Theme 1

$apps = @(
  @{ id = 'VideoLAN.VLC'; at = 'VideoLAN\VLC'; exe = 'vlc.exe' }
  @{ id = 'WinMerge.WinMerge'; at = 'WinMerge'; exe = 'WinMergeU.exe' }
  @{ id = 'KeePassXCTeam.KeePassXC'; at = 'KeePassXC'; exe = 'KeePassXC.exe' }
)
$apps = @($apps | Where-Object { (Installs $_.id @('--scope', 'machine')) -or (Installs $_.id) } | Where-Object { Find-App $_ })
foreach ($a in $apps) { Use "$($a.dir)\$($a.exe)" 8 | Out-Null }
$code = "$env:LOCALAPPDATA\Programs\VSCodium\VSCodium.exe"
if (Installs 'VSCodium.VSCodium') { if (Test-Path $code) { Use $code 15 | Out-Null } }
Scan 'scan-1-installed' | Out-Null
Uninstalls '^VSCodium' | Out-Null
Delete-By-Hand $apps[0].dir | Out-Null
$r = Scan 'scan-2-gone'

# ---- Looking at a screen -------------------------------------------------------------------
$script:screens = [ordered]@{}
# Words that only English has. Paths, names of apps and Windows' own messages are left out.
$english = '\b(the|and|is|are|was|were|this|that|your|you|with|from|can|will|items|folders|files|removed|restore|scan|settings|nothing|what|when|safe|leftovers?|possible|likely|uninstall(ed)?|details|show|hide|cancel|close|back|open)\b'
function Screen($name) {
  Wait 700; Shot $name
  $n = @($win.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.Name -and $_.Current.BoundingRectangle.Width -gt 0 } | ForEach-Object { $_.Current.Name } | Select-Object -Unique)
  $script:screens[$name] = $n
}
# In a list that scrolls, all of it.
function Screens($name) {
  Screen $name; $seen = $script:screens[$name]
  for ($i = 1; $i -le 12; $i++) { $s = Seen; Wheel -6; if ((Seen) -eq $s) { break }; if ($i -le 4) { Shot "$name-$i" }; $seen += @(Names) }
  $script:screens[$name] = @($seen | Select-Object -Unique); To-Top
}
function Not-Translated($names) {
  @($names | Where-Object {
      ($po.ContainsKey($_) -and $po[$_] -cne $_) -or
      ($_ -match $english -and $_ -notmatch ' · Windows · |[A-Z]:\\|HKLM|HKCU|^(Minimi[sz]e|Maximi[sz]e|Restore|Close|System|Move|Size)$' -and $_ -match ' ' -and !($po.Values -ccontains $_))
    })
}
function Choose-Indonesian {
  $box = { @(All 'Language') + @(All 'Bahasa') | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ComboBox } | Select-Object -First 1 }
  $b = & $box; if (!$b) { Shot 'no-language'; throw "no choice of language; there is: $((Names) -join ' | ')" }
  Click-At $b; Wait 500; Shot 'language-list'
  $it = @(All 'Bahasa Indonesia' | Where-Object { $_.Current.ControlType -ne [System.Windows.Automation.ControlType]::ComboBox })[0]
  if ($it) { Click-At $it } else { [System.Windows.Forms.SendKeys]::SendWait('{DOWN}{ENTER}') }
  Wait 900
}
function Own-Place { [W]::SetWindowPos($hwnd, [IntPtr]::Zero, -7, $CAP, $W0 + 14, $H0 - $CAP + 7, 0x0040) | Out-Null; Wait 1000 }

# ---- Setup ------------------------------------------------------------------------------------
Open-Video 'residue-in-indonesian'
Say 'Setup' 'The language is chosen here. English is the default.' 800
Start-Process $setupExe
Find-Window "$product Setup"; Shot '00-setup-english'; Wait 800
Choose-Indonesian
Check 'Setup speaks Indonesian once it is chosen' ([bool](All (T 'Install')).Count) ((Names) -join ' | ')
Screen '01-setup'; Wait 1500
Press-Fixed (T 'Install'); Wait 250; Screen '02-installing'
Await (T 'Open {0}' $product) 60 | Out-Null; Screen '03-installed'; Wait 1200
Press-Fixed (T 'Open {0}' $product); Start-Sleep 4
Find-Window $product 40; Own-Place
Check 'The app opens in the language that setup was given' ([bool](All (T 'Scan')).Count) ((Names | Select-Object -First 20) -join ' | ')

# ---- The app ------------------------------------------------------------------------------------
Say 'The app' 'The same language as in setup.' 500
Screen '10-home'; Wait 1200
Press (T 'Scan') -pick { param($a) $a | Sort-Object { $_.Current.BoundingRectangle.X } | Select-Object -Last 1 }
Await (T 'Export report') 180 | Out-Null; Screen '11-results'; Wait 1500
foreach ($b in 1..2) { Click-At (Into-View { @(All (T 'Show'))[0] } 'a closed group') }
To-Top; Screens '12-all-groups'
Press-Near 'VSCodium' (T 'Show details'); Screen '13-items'
Click-At (Into-View { @(All (T 'View details'))[0] } 'the details of a folder'); Screen '14-details'; Wait 1200
if ((All (T 'Select for removal')).Count) { Press-Fixed (T 'Select for removal') }
$review = { @(Names | Where-Object { $_ -match ('^' + (T 'Review {0}' '\d+ .+') + '$') })[-1] }
if (!(& $review)) { Shot 'no-review'; throw "no button to review; there is: $((Names) -join ' | ')" }
Press-Fixed (& $review); Await (T 'Move to Quarantine') | Out-Null; Screen '15-review'; Wait 1500
Press-Fixed (T 'Move to Quarantine'); Wait 200; Screen '16-moving'
Await (T 'View Quarantine') 90 | Out-Null; Screen '17-moved'; Wait 1200
Press-Fixed (T 'View Quarantine'); Wait 800
if ((All (T 'Show details')).Count) { Press (T 'Show details') }
Screens '18-quarantine'
# Something new in the way of one of them.
$held = @(Quarantined | Where-Object { $_.state -eq 'moved' -and $_.target.kind -eq 'folder' })[0]
if ($held) { New-Item -ItemType Directory -Force $held.target.path | Out-Null }
Press (T 'Restore all'); Wait 1500
for ($i = 0; $i -lt 60 -and !(All (T 'Save a copy…')).Count -and $held; $i++) { Wait 250 }
Screen '19-refused'; Wait 1500
if ($held) { Remove-Item $held.target.path -Recurse -Force; Close-Dialog (T 'Close'); Press (T 'Restore all'); Wait 2500 }
Screen '20-restored'
Check 'Everything that was moved is back' (!@(Quarantined | Where-Object state -in 'moved', 'restoring', 'moving').Count)
Press-Fixed (T 'Apps'); Wait 1800; Screen '21-apps'; Wait 800
Click-At (@(All (T 'Search apps')) | Where-Object { $_.Current.BoundingRectangle.Width -gt 100 } | Select-Object -Last 1)
[System.Windows.Forms.SendKeys]::SendWait('WinMerge'); Wait 900
$row = @(Names | Where-Object { $_ -like ((T 'Uninstall {0}' 'WinMerge') + '*') })[0]
if ($row) {
  Press-Fixed $row; Wait 2500; Screen '22-uninstall'; Wait 1000
  $script:quiet = @((Get-Process | Where-Object { $_.Path -notlike '*unins*' }).Id)
  Click-At (@(All (T 'Uninstall') | Sort-Object { $_.Current.BoundingRectangle.Bottom })[-1])
  Wait 500; Screen '23-uninstalling'
  try { Answer-Windows { [bool]@(All (T 'Back to apps')).Count } 120 | Out-Null } catch { Note "WinMerge's own uninstaller: $_" }
  Wait 1000; Screens '24-uninstalled'
}
Press-Fixed (T 'Record'); Wait 900; Screen '25-record'
$rec = @(All (T 'Record') | Sort-Object { $_.Current.BoundingRectangle.X })[-1]
Click-At $rec; Screen '26-record-start'
[System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Wait 600
if ((All (T 'Cancel')).Count) { Press-Fixed (T 'Cancel') }
Press-Fixed (T 'Settings'); Wait 600; Screen '27-about'; Wheel -20; Screen '27-about-end'; Wheel 20
To-Top; Press-Fixed (T 'Show'); Wait 600; Screen '29-remembered'; [System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Wait 500; Close-Dialog (T 'Close')
if (!(All (T "What's new")).Count) { Press-Fixed (T 'Settings'); Wait 600 }
Press-Fixed (T "What's new"); Wait 600; Screen '28-news'; Wait 1200; Wheel -30; Screen '28-news-end'
[System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Wait 600; Close-Dialog (T 'Close')

# ---- Small, dark, and without the graphics card --------------------------------------------------------
function Open-Installed {
  Get-Process | Where-Object { $_.Path -like "$home1\*" } | Stop-Process -Force -ErrorAction SilentlyContinue; Wait 900
  Start-Process (Get-ChildItem $home1 -Filter residue-staging.exe)[0].FullName; Start-Sleep 4; Find-Window $product 40; Own-Place
}
function Set-Setting($name, $value) {
  $f = "$data\settings.json"; $j = Get-Content $f -Raw | ConvertFrom-Json
  $j | Add-Member -NotePropertyName $name -NotePropertyValue $value -Force; $j | ConvertTo-Json -Depth 5 | Set-Content $f
}
function Walk($tag, $lang) {
  $t = { param($s) $lang -eq 'id' ? (T $s) : $s }
  Screen "$tag-home"
  Press (& $t 'Scan') -pick { param($a) $a | Sort-Object { $_.Current.BoundingRectangle.X } | Select-Object -Last 1 }
  Await (& $t 'Export report') 180 | Out-Null; Screen "$tag-results"
  Press-Near 'VSCodium' (& $t 'Show details'); Click-At (Into-View { @(All (& $t 'View details'))[0] } 'the details'); Screen "$tag-details"
  [System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Wait 500
  if ((All (& $t 'Cancel')).Count) { Press-Fixed (& $t 'Cancel') } else { Close-Dialog (& $t 'Close') }
  foreach ($s in 'Apps', 'Record', 'Quarantine', 'Settings') { Press-Fixed (& $t $s); Wait 900; Screen "$tag-$($s.ToLower())" }
}
Say 'Dark' 'Windows is set to dark.' 300
Stop-Recording
Note "After drawing with the graphics card, settings.json says: $(Get-Content "$data\settings.json" -Raw)"
Theme 0
Open-Installed; Walk 'dark-id' 'id'
Set-Setting 'language' 'en'; Open-Installed; Walk 'dark-en' 'en'
Theme 1
Open-Installed; Walk 'light-en' 'en'
# The smallest window that it allows.
Set-Setting 'language' 'id'; Open-Installed
[W]::SetWindowPos($hwnd, [IntPtr]::Zero, 0, $CAP, 780, 760, 0x0040) | Out-Null; Wait 800
$r = New-Object RECT; [W]::DwmGetWindowAttribute($hwnd, 9, [ref]$r, 16) | Out-Null
# Pulled by its corner, as a person does it.
[W]::SetCursorPos($r.R - 1, $r.B - 1) | Out-Null; Wait 400; [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); Wait 200
foreach ($k in 1..20) { [W]::SetCursorPos($r.R - 1 - $k * 22, $r.B - 1 - $k * 22) | Out-Null; Wait 40 }
[W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero); Wait 900
$b = $win.Current.BoundingRectangle; Note "The smallest window is $([int]$b.Width) x $([int]$b.Height)"
Screen 'small-home'
foreach ($s in 'Apps', 'Record', 'Quarantine', 'Settings') { Press-Fixed (T $s); Wait 900; Screen "small-$($s.ToLower())" }
# As it draws for a week after the graphics card failed.
Set-Setting 'drawing_failed_at' ((Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ'))
Open-Installed; Walk 'simple-id' 'id'
# How alike two pictures of one screen are: the share of points with nearly the same color.
function Alike($a, $b) {
  $x = [System.Drawing.Bitmap]::new("$shots\$a.png"); $y = [System.Drawing.Bitmap]::new("$shots\$b.png"); $n = $same = 0
  for ($i = 5; $i -lt $W0; $i += 7) { for ($j = $CAP + 5; $j -lt $H0; $j += 7) { $n++; $p = $x.GetPixel($i, $j); $q = $y.GetPixel($i, $j); if ([Math]::Abs($p.R - $q.R) + [Math]::Abs($p.G - $q.G) + [Math]::Abs($p.B - $q.B) -lt 40) { $same++ } } }
  $x.Dispose(); $y.Dispose(); [Math]::Round(100 * $same / $n)
}
Note "Points that look the same with and without the graphics card: home $(Alike '10-home' 'simple-id-home')%"

# ---- Uninstall ----------------------------------------------------------------------------------------
Get-Process | Where-Object { $_.Path -like "$home1\*" } | Stop-Process -Force; Wait 800
$f = @(Offered (Scan 'scan-3') | Where-Object { $_.target.kind -eq 'folder' })[0]; if ($f) { & $cli remove "$Out\scan-3.json" $f.id 2>&1 | Out-Null }
$null = (Get-ItemProperty $homeKey).UninstallString -match '^"([^"]+)"\s*(.*)$'; Start-Process $Matches[1] $Matches[2]
Find-Window (T 'Uninstall {0}' $product); Screen '30-uninstall'
Press-Fixed (T 'Uninstall'); Await (T "Quarantine isn't empty") 30 | Out-Null; Screen '31-not-empty'
Press-Fixed (T 'Restore and uninstall'); Await (T '{0} is uninstalled' $product) 60 | Out-Null; Screen '32-uninstalled'
Press-Fixed (T 'Close')

# ---- Every text -------------------------------------------------------------------------------------------
$screens | ConvertTo-Json -Depth 4 | Set-Content "$Out\texts.json"
$all = @()
foreach ($k in $screens.Keys | Where-Object { $_ -notlike '*-en-*' }) {
  $bad = @(Not-Translated $screens[$k])
  if ($bad.Count) { $all += "$k`: $($bad -join ' / ')" }
}
Check "No English text on any of the $(@($screens.Keys | Where-Object { $_ -notlike '*-en-*' }).Count) Indonesian screens" (!$all.Count) ($all -join ' || ')
