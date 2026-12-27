# Shared parts of the cloud test: downloads, before/after pictures of items,
# the caption bar, the screen recording and pressing buttons in the real app.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System;
using System.Runtime.InteropServices;
public struct RECT { public int L, T, R, B; }
public static class W {
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int s);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint f);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
}
"@

# ---- Results ----------------------------------------------------------------
$script:checks = [System.Collections.Generic.List[object]]::new()
function Check($name, [bool]$ok, $detail = '') {
  $script:checks.Add([pscustomobject]@{ name = $name; ok = $ok; detail = "$detail" })
  Write-Host ("{0}  {1}{2}" -f ($ok ? 'PASS' : 'FAIL'), $name, ($detail ? "  [$detail]" : ''))
}
function Note($text) { $script:checks.Add([pscustomobject]@{ name = $text; ok = $null; detail = '' }); Write-Host "NOTE  $text" }

# ---- Downloads --------------------------------------------------------------
function Get-Pinned($url, $sha256, $to) {
  for ($i = 1; ; $i++) {
    curl.exe -fsSL --retry 3 --max-time 180 -o $to $url
    if ($LASTEXITCODE -eq 0) { break }
    if ($i -ge 3) { throw "couldn't download $url" }
    Start-Sleep 3
  }
  $got = (Get-FileHash $to -Algorithm SHA256).Hash.ToLower()
  if ($got -ne $sha256) { Remove-Item $to; throw "$url has SHA-256 $got, expected $sha256" }
}

# A silent installer or uninstaller. One that waits for an answer nobody can see is
# stopped, so it never holds up the whole run.
function Run-Setup($exe, $arguments, $seconds = 240) {
  $p = Start-Process $exe $arguments -PassThru
  if (!$p.WaitForExit($seconds * 1000)) {
    taskkill.exe /t /f /pid $p.Id | Out-Null
    throw "$(Split-Path $exe -Leaf) $arguments did not end in $seconds s"
  }
}

# ---- What is on the machine -------------------------------------------------
function Get-Entries {
  foreach ($k in 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall') {
    if (Test-Path $k) { Get-ChildItem $k | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object DisplayName }
  }
}
function Get-DataFolders {
  foreach ($r in $env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramData, $env:APPDATA, $env:LOCALAPPDATA, "$env:USERPROFILE\AppData\LocalLow") {
    Get-ChildItem -LiteralPath $r -Directory -Force -ErrorAction SilentlyContinue | ForEach-Object FullName
  }
}
function Get-FolderPrint($path) {
  $lines = Get-ChildItem -LiteralPath $path -Recurse -Force | Sort-Object FullName | ForEach-Object {
    $rel = $_.FullName.Substring($path.Length)
    if ($_.PSIsContainer) { "D $rel $($_.Attributes)" }
    else { "F $rel $($_.Length) $($_.LastWriteTimeUtc.Ticks) $($_.Attributes) $((Get-FileHash -LiteralPath $_.FullName).Hash)" }
  }
  @("ACL $((Get-Acl -LiteralPath $path).Sddl)") + @($lines)
}
$script:hives = @{ HKLM = 'LocalMachine'; HKCU = 'CurrentUser' }
function Open-Key($t) {
  $view = $t.view -eq 'wow32' ? 'Registry32' : 'Registry64'
  [Microsoft.Win32.RegistryKey]::OpenBaseKey($script:hives[$t.hive], $view).OpenSubKey($t.key)
}
function Get-KeyPrint($key, $rel = '') {
  "K $rel $($key.GetAccessControl().GetSecurityDescriptorSddlForm('Access, Owner'))"
  foreach ($n in $key.GetValueNames() | Sort-Object) {
    $v = $key.GetValue($n, $null, 'DoNotExpandEnvironmentNames')
    $text = $v -is [byte[]] ? [Convert]::ToHexString($v) : ($v -join "`0")
    "V $rel\$n $($key.GetValueKind($n)) $text"
  }
  foreach ($s in $key.GetSubKeyNames() | Sort-Object) { $k = $key.OpenSubKey($s); Get-KeyPrint $k "$rel\$s"; $k.Dispose() }
}
# Permissions as their owner and every single rule. Windows may list the same rules
# in another order, which means the same while all of them allow something. With a
# rule that denies, the order counts, so then it is compared too.
function Read-Sddl($s) {
  $rules = @([regex]::Matches($s, '\([^)]*\)').Value)
  if (!($rules -match '^\((D|OD|XD);')) { $rules = @($rules | Sort-Object) }
  "OWNER $($s -replace 'D:.*$', '') RULES $($rules -join '')"
}
# Everything about an item that a restore has to bring back, as lines of text.
# $null when the item isn't there.
function Get-Print($t) {
  switch ($t.kind) {
    'folder' { if (Test-Path -LiteralPath $t.path) { (Get-FolderPrint $t.path) -join "`n" } }
    { $_ -in 'shortcut', 'file' } {
      if (Test-Path -LiteralPath $t.path) { "$((Get-FileHash -LiteralPath $t.path).Hash) $((Get-Item -LiteralPath $t.path -Force).LastWriteTimeUtc.Ticks) $((Get-Acl -LiteralPath $t.path).Sddl)" }
    }
    'reg_key' { $k = Open-Key $t; if ($k) { (Get-KeyPrint $k) -join "`n"; $k.Dispose() } }
    'reg_value' {
      $k = Open-Key $t
      if ($k -and $k.GetValueNames() -contains $t.name) { "$($k.GetValueKind($t.name)) $($k.GetValue($t.name, $null, 'DoNotExpandEnvironmentNames') -join "`0")" }
    }
    # Windows writes a task's or service's record again when it is made again: the
    # same settings in another order, the default permissions spelled out, a path as
    # REG_EXPAND_SZ. So these two are compared by what they say, permissions included.
    'task' {
      $s = New-Object -ComObject Schedule.Service; $s.Connect()
      try { $task = $s.GetFolder('\').GetTask($t.path.TrimStart('\')) } catch { return }
      $xml = $task.Xml -replace '(?s)\s*<SecurityDescriptor>.*?</SecurityDescriptor>', ''
      "$xml`n$(Read-Sddl ($task.GetSecurityDescriptor(7)))"
    }
    'service' {
      $k = Get-Item "HKLM:\SYSTEM\CurrentControlSet\Services\$($t.name)" -ErrorAction SilentlyContinue
      if (!$k -or !(Get-Service $t.name -ErrorAction SilentlyContinue)) { return }
      $lines = foreach ($n in $k.GetValueNames() | Sort-Object) { "$n = $($k.GetValue($n, $null, 'DoNotExpandEnvironmentNames') -join "`0")" }
      $subs = $k.GetSubKeyNames() | Where-Object { $_ -ne 'Security' } | Sort-Object
      @($lines) + "subkeys $($subs -join ',')" + (Read-Sddl ((sc.exe sdshow $t.name) -join '')) -join "`n"
    }
  }
}
function Show-Target($t) {
  switch ($t.kind) {
    'reg_key' { "$($t.hive)\$($t.key)$($t.view -eq 'wow32' ? ' (32-bit)' : '')" }
    'reg_value' { "$($t.hive)\$($t.key) > $($t.name)" }
    'service' { "service $($t.name)" }
    'task' { "task $($t.path)" }
    default { $t.path }
  }
}
# Folders, keys and other places where apps leave things, by name.
function Snap {
  $s = @{ folder = @{}; reg_key = @{}; service = @{}; task = @{}; shortcut = @{}; reg_value = @{} }
  foreach ($r in $env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramData, $env:APPDATA, $env:LOCALAPPDATA, "$env:USERPROFILE\AppData\LocalLow", "$env:LOCALAPPDATA\Programs") {
    if (!(Test-Path $r)) { continue }
    foreach ($d in Get-ChildItem -LiteralPath $r -Directory -Force -ErrorAction SilentlyContinue) {
      $s.folder[$d.FullName] = 1
      if ($d.Name -notin 'Temp', 'Microsoft', 'Packages') { Get-ChildItem -LiteralPath $d.FullName -Directory -Force -Depth 1 -ErrorAction SilentlyContinue | ForEach-Object { $s.folder[$_.FullName] = 1 } }
    }
  }
  foreach ($k in 'HKCU:\Software', 'HKLM:\SOFTWARE', 'HKLM:\SOFTWARE\WOW6432Node') {
    foreach ($d in Get-ChildItem $k -ErrorAction SilentlyContinue) {
      if ($d.Name -like '*\WOW6432Node\Clients') { continue }   # the same key as the 64-bit one
      $s.reg_key[$d.Name] = 1
      if ($d.PSChildName -notin 'Microsoft', 'Classes', 'WOW6432Node') { Get-ChildItem $d.PSPath -ErrorAction SilentlyContinue | ForEach-Object { $s.reg_key[$_.Name] = 1 } }
    }
  }
  foreach ($k in 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion', 'HKCU:\Software\Microsoft\Windows\CurrentVersion') {
    foreach ($sub in 'Uninstall', 'App Paths') { Get-ChildItem "$k\$sub" -ErrorAction SilentlyContinue | ForEach-Object { $s.reg_key[$_.Name] = 1 } }
    foreach ($sub in 'Run', 'RunOnce') { $i = Get-Item "$k\$sub" -ErrorAction SilentlyContinue; if ($i) { $i.GetValueNames() | ForEach-Object { $s.reg_value["$($i.Name) > $_"] = 1 } } }
  }
  Get-CimInstance Win32_Service | ForEach-Object { $s.service["service $($_.Name)"] = 1 }
  Get-ScheduledTask | ForEach-Object { $s.task["task $($_.TaskPath)$($_.TaskName)"] = 1 }
  foreach ($r in "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:APPDATA\Microsoft\Windows\Start Menu", "$env:USERPROFILE\Desktop", "$env:PUBLIC\Desktop") {
    Get-ChildItem -LiteralPath $r -Recurse -Force -Filter *.lnk -ErrorAction SilentlyContinue | ForEach-Object { $s.shortcut[$_.FullName] = 1 }
  }
  $s
}
# The registry's own names, so a target from a report can be looked up in a Snap.
function Place($t) {
  $h = @{ HKLM = 'HKEY_LOCAL_MACHINE'; HKCU = 'HKEY_CURRENT_USER' }
  $key = "$($t.key)"
  if ($t.view -eq 'wow32') { $key = $key -replace '^SOFTWARE\\(?!WOW6432Node\\)', 'SOFTWARE\WOW6432Node\' }
  switch ($t.kind) {
    'reg_key' { "$($h[$t.hive])\$key" }
    'reg_value' { "$($h[$t.hive])\$key > $($t.name)" }
    default { Show-Target $t }
  }
}
function Is-In($snap, $t) { [bool]($snap[$t.kind] -and $snap[$t.kind].ContainsKey((Place $t))) }
function New-Since($snap, $old) { foreach ($k in $snap.Keys) { foreach ($p in $snap[$k].Keys) { if (!$old[$k].ContainsKey($p)) { [pscustomobject]@{ kind = $k; path = $p } } } } }
# Every file type, component and Explorer entry that is registered now. One that was
# there before an app is not the app's, also when the app added something to it.
function Class-Keys {
  $all = @{}
  foreach ($h in @('LocalMachine', 'HKLM'), @('CurrentUser', 'HKCU')) {
    foreach ($view in 'Registry64', 'Registry32') {
      $root = [Microsoft.Win32.RegistryKey]::OpenBaseKey($h[0], $view).OpenSubKey('Software\Classes')
      if (!$root) { continue }
      $tag = $view -eq 'Registry32' ? '32' : ''
      foreach ($at in '', 'CLSID', 'WOW6432Node\CLSID', '*\shell', 'Directory\shell', 'Directory\Background\shell', 'Folder\shell', 'Drive\shell', '*\shellex\ContextMenuHandlers', 'Directory\shellex\ContextMenuHandlers', 'Folder\shellex\ContextMenuHandlers', 'Drive\shellex\ContextMenuHandlers', 'AllFilesystemObjects\shellex\ContextMenuHandlers') {
        $k = $at ? $root.OpenSubKey($at) : $root
        if ($k) { foreach ($n in $k.GetSubKeyNames()) { $all["$($h[1])$tag|$("$at\$n".TrimStart('\'))"] = 1 } }
      }
    }
  }
  $all
}
function Was-Class($set, $t) {
  if ($t.kind -ne 'reg_key' -or $t.key -notmatch '^SOFTWARE\\(WOW6432Node\\)?Classes\\(.+)$') { return $false }
  $tag = $Matches[1] -or $t.view -eq 'wow32' ? '32' : ''
  $set.ContainsKey("$($t.hive)$tag|$($Matches[2])")
}
function Read-Report($path) { Get-Content $path -Raw | ConvertFrom-Json -Depth 30 }

# ---- Caption bar and recording ----------------------------------------------
$script:W0 = 800; $script:CAP = 96; $script:H0 = 1000
function Start-Caption {
  $f = New-Object System.Windows.Forms.Form
  $f.FormBorderStyle = 'None'; $f.StartPosition = 'Manual'; $f.ShowInTaskbar = $false; $f.TopMost = $true
  $f.Bounds = New-Object System.Drawing.Rectangle 0, 0, $W0, $CAP
  $f.BackColor = [System.Drawing.Color]::FromArgb(15, 23, 42)
  $script:capTitle = New-Object System.Windows.Forms.Label
  $capTitle.Bounds = New-Object System.Drawing.Rectangle 16, 8, ($W0 - 32), 34
  $capTitle.Font = New-Object System.Drawing.Font 'Segoe UI Semibold', 16
  $capTitle.ForeColor = [System.Drawing.Color]::FromArgb(94, 234, 212)
  $script:capText = New-Object System.Windows.Forms.Label
  $capText.Bounds = New-Object System.Drawing.Rectangle 16, 42, ($W0 - 32), 50
  $capText.Font = New-Object System.Drawing.Font 'Segoe UI', 12
  $capText.ForeColor = [System.Drawing.Color]::White
  $f.Controls.AddRange(@($capTitle, $capText))
  $f.Show(); $script:capForm = $f
  Wait 100
}
function Say($title, $text, $ms = 1500) {
  Write-Host "CAPTION  $title - $text"
  if (!$script:capForm) { return }
  $capTitle.Text = $title; $capText.Text = $text; $capForm.Refresh()
  Wait $ms
}
# Sleeps while the caption bar keeps answering Windows.
function Wait($ms) {
  $end = [Environment]::TickCount64 + $ms
  while ([Environment]::TickCount64 -lt $end) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 20 }
}
function Start-Recording($ffmpeg, $to) {
  $i = New-Object System.Diagnostics.ProcessStartInfo $ffmpeg
  $i.Arguments = "-hide_banner -loglevel error -nostats -y -f gdigrab -framerate 10 -offset_x 0 -offset_y 0 -video_size ${W0}x${H0} -i desktop -c:v libx264 -preset veryfast -crf 27 -pix_fmt yuv420p -movflags +faststart `"$to`""
  $i.RedirectStandardInput = $true; $i.UseShellExecute = $false
  $script:recorder = [System.Diagnostics.Process]::Start($i)
  Wait 1500
  if ($recorder.HasExited) { throw 'the recorder did not start' }
}
function Stop-Recording {
  if ($script:recorder -and !$recorder.HasExited) { $recorder.StandardInput.Write('q'); $recorder.StandardInput.Flush(); if (!$recorder.WaitForExit(20000)) { $recorder.Kill() } }
  $script:recorder = $null
}

# ---- Driving the app --------------------------------------------------------
$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
# Without a graphics card Residue starts itself once more, so the window is looked for
# by its name and has to stay for a moment, whatever process it belongs to.
function Start-App($exe) {
  $first = Start-Process $exe -PassThru
  $c = New-Object System.Windows.Automation.PropertyCondition $AE::NameProperty, 'Residue Staging'
  $seen = @(); $stay = 0; $at = 0
  for ($i = 0; $i -lt 160 -and $stay -lt 6; $i++) {
    Wait 250
    $w = @($AE::RootElement.FindAll($TS::Children, $c) | Where-Object { try { $_.Current.BoundingRectangle.Width -gt 300 -and (Get-Process -Id $_.Current.ProcessId).Path -eq $exe } catch {} })[0]
    $h = $w ? $w.Current.NativeWindowHandle : 0
    if ($h -and $h -notin $seen) { $seen += $h }
    $stay = $h -and $h -eq $at ? $stay + 1 : 0; $at = $h
  }
  if (!$at) { Shot 'no-window'; throw 'the window did not open' }
  $script:app = Get-Process -Id $w.Current.ProcessId
  $again = $app.Id -ne $first.Id
  $script:opened = @{ ms = $i * 250; windows = $seen.Count; again = $again }
  Write-Host "The window is there after $($i * 250) ms; windows seen: $($seen.Count); Residue started itself again: $again"
  $script:hwnd = [IntPtr]$at
  # The 7 px on three sides are Windows' invisible window edge.
  [W]::SetWindowPos($hwnd, [IntPtr]::Zero, -7, $CAP, $W0 + 14, $H0 - $CAP + 7, 0x0040) | Out-Null
  [W]::SetForegroundWindow($hwnd) | Out-Null
  Wait 1200
  $script:win = $AE::FromHandle($hwnd)
}
function Shot($name) {
  $b = New-Object System.Drawing.Bitmap $W0, $H0
  [System.Drawing.Graphics]::FromImage($b).CopyFromScreen(0, 0, 0, 0, $b.Size)
  $b.Save("$shots\$name.png", [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose()
}
function All($name) {
  $c = New-Object System.Windows.Automation.PropertyCondition $AE::NameProperty, $name
  @($win.FindAll($TS::Descendants, $c) | Where-Object { $_.Current.BoundingRectangle.Width -gt 0 })
}
function Names { @($win.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name } | Where-Object { $_ }) }
function Await($name, $seconds = 20) {
  for ($i = 0; $i -lt $seconds * 4; $i++) { $e = All $name; if ($e.Count) { return $e }; Wait 250 }
  Shot "missing-$($name -replace '\W', '-')"
  throw "no '$name' in the window; there is: $((Names | Select-Object -First 150) -join ' | ')"
}
function Wheel($n) {
  [W]::SetCursorPos(430, 700) | Out-Null
  for ($i = 0; $i -lt [Math]::Abs($n); $i++) { [W]::mouse_event(0x0800, 0, 0, [uint32]([int64](120 * [Math]::Sign($n)) -band 0xffffffffL), [IntPtr]::Zero); Wait 45 }
  Wait 350
}
# What the list shows now, to notice that scrolling has reached an end.
function Seen { @($win.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { "$($_.Current.Name)@$([int]$_.Current.BoundingRectangle.Top)" }) -join '|' }
function To-Top { for ($i = 0; $i -lt 20; $i++) { $s = Seen; Wheel 12; if ((Seen) -eq $s) { return } } }
# Scrolls until the element can be pressed: below the title bar, above the strip.
# The app only reports what is on the screen, so an element that isn't there yet
# is looked for from the top down.
function Into-View($get, $what = 'the element') {
  $last = $null; $restarted = $false
  for ($i = 0; $i -lt 120; $i++) {
    $e = & $get
    if (!$e) {
      $s = Seen; Wheel -5; $last = $null
      if ((Seen) -eq $s) {
        if ($restarted) { Shot 'not-found'; throw "$what is nowhere in the list" }
        To-Top; $restarted = $true
      }
      continue
    }
    $r = $e.Current.BoundingRectangle
    if ($r.Top -ge $CAP + 70 -and $r.Bottom -le $H0 - 90) { return $e }
    if ($null -ne $last -and [Math]::Abs($last - $r.Top) -lt 1) { return $e }   # the end of the list
    $last = $r.Top
    Wheel (($r.Bottom -gt $H0 - 90 ? -1 : 1) * [Math]::Max(1, [Math]::Min(5, [int]([Math]::Abs($r.Top - 450) / 130))))
  }
  throw "couldn't scroll to $what"
}
function Click-At($e, $hold = 60) {
  $b = $e.Current.BoundingRectangle
  [W]::SetCursorPos([int]($b.X + $b.Width / 2), [int]($b.Y + $b.Height / 2)) | Out-Null
  Wait 450
  [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); Wait $hold; [W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
  Wait 700
}
function Press($name, $hold = 60, $pick = { param($a) $a[0] }) {
  Await $name | Out-Null
  Click-At (Into-View { & $pick (All $name) } "'$name'") $hold
}
# For dialogs, the side bar and the strip at the bottom, which never scroll.
function Press-Fixed($name) { Click-At (Await $name)[0] }
# A switch or a box to tick, not the text of the same name beside it. Returns its state.
function Switch-It($name) {
  $kind = [System.Windows.Automation.TogglePattern]::Pattern
  $e = @(Await $name | Where-Object { $_.GetSupportedPatterns() -contains $kind })[0]
  if (!$e) { throw "'$name' is not a switch" }
  # It can't be pressed while the last press is still being carried out.
  for ($i = 0; $i -lt 120 -and !$e.Current.IsEnabled; $i++) { Wait 500 }
  Click-At $e
  "$($e.GetCurrentPattern($kind).Current.ToggleState)"
}
# A dialog's own Close button, not the X in the title bar, which has the same name.
function Close-Dialog($name = 'Close') {
  $e = @(All $name | Where-Object { $_.Current.BoundingRectangle.Top -gt $CAP + 45 } | Sort-Object { $_.Current.BoundingRectangle.Top })[-1]
  if ($e) { Click-At $e }
}
# The button called $button in the row or card that shows the text $near, at most
# $below px under it, and next to the label $pill when several cards share a name.
function Press-Near($near, $button, $below = 100, $pill = $null) {
  $get = {
    $tops = @(All $near | ForEach-Object { $_.Current.BoundingRectangle.Top })
    $pills = @($pill ? (All $pill | ForEach-Object { $_.Current.BoundingRectangle.Top }) : @())
    foreach ($b in All $button) {
      $y = $b.Current.BoundingRectangle.Top
      if (($tops | Where-Object { $y - $_ -ge -15 -and $y - $_ -le $below }) -and (!$pill -or ($pills | Where-Object { [Math]::Abs($y - $_) -le 25 }))) { return $b }
    }
  }
  Click-At (Into-View $get "'$button' for $near")
}
# Ticks the box on the card that shows this path.
function Tick-Near($path) {
  $get = {
    $tops = @(All $path | ForEach-Object { $_.Current.BoundingRectangle.Top })
    foreach ($e in $win.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition)) {
      $y = $e.Current.BoundingRectangle.Top
      if ($e.Current.Name -like 'Select *' -and $e.Current.Name -ne 'Select for removal' -and ($tops | Where-Object { [Math]::Abs($y - $_) -le 40 })) { return $e }
    }
  }
  $e = Into-View $get "the box of $path"; $t = $null
  if ($e.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$t) -and $t.Current.ToggleState -ne 'On') { Click-At $e }
}
# Goes through the whole list once and ticks every box with one of these names.
function Tick-All($labels) {
  To-Top
  for ($i = 0; $i -lt 60; $i++) {
    foreach ($l in $labels) {
      foreach ($e in All $l) {
        $r = $e.Current.BoundingRectangle; $t = $null
        if ($r.Top -lt $CAP + 40 -or $r.Bottom -gt $H0 - 60) { continue }
        if ($e.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$t) -and $t.Current.ToggleState -ne 'On') { Click-At $e }
      }
    }
    $s = Seen; Wheel -4
    if ((Seen) -eq $s) { return }
  }
}

# ---- Quarantine --------------------------------------------------------------
function Quarantined {
  foreach ($s in "$env:LOCALAPPDATA\Residue Staging\quarantine", "$env:ProgramData\Residue Staging\quarantine") {
    Get-ChildItem "$s\*\manifest.json" -ErrorAction SilentlyContinue | ForEach-Object { Read-Report $_.FullName | ForEach-Object items }
  }
}
function Review-Button { $n = @(Names | Where-Object { $_ -match '^Review \d+ items?$' }); if (!$n.Count) { throw 'no Review button' }; $n[-1] }
function Move-Them($shot) {
  Press-Fixed (Review-Button)
  Await 'Move to Quarantine' | Out-Null
  Shot "$shot-review"; Wait 1500
  Press-Fixed 'Move to Quarantine'
  Await 'View Quarantine' 90 | Out-Null
  Wait 800; Shot "$shot-moved"
}
# Opens every folder's details, as the app asks for, and selects it there.
function Choose-Folders($folders, $all, $shot) {
  $opened = @{}
  $pills = @{ strong = 'Likely leftover'; weak = 'Possible leftover' }
  foreach ($f in $folders) {
    if ($f.class -eq 'weak') {
      $s = ($f.size_bytes ?? 0) -lt 1MB ? 'Other possible leftovers' : 'Possible leftovers'
      if (!$opened[$s]) { Press-Near $s 'Show'; $opened[$s] = $true }
    }
    # An app with one folder has "View details" on its card; with more, each has its own.
    $same = @($all | Where-Object { !$_.protected -and !$_.view_only -and $_.class -eq $f.class -and $_.app_guess -eq $f.app_guess })
    if ($same.Count -gt 1) {
      $k = "$($f.app_guess)/$($f.class)"
      if (!$opened[$k]) { Press-Near $f.app_guess 'Show details' -pill $pills[$f.class]; $opened[$k] = $true }
      Press-Near $f.target.path 'View details'
    } else {
      Press-Near $f.app_guess 'View details' -pill $pills[$f.class]
    }
    Await 'Select for removal' | Out-Null
    $shown = [bool](All $f.target.path).Count
    Check "Details show the right folder: $($f.target.path)" $shown
    Shot "$shot-$(($f.target.path -split '\\')[-2..-1] -join '-')"; Wait 1500
    Press-Fixed 'Select for removal'
  }
}

# ---- Other programs' windows --------------------------------------------------
# Answers the windows of an app's own installer or uninstaller the way a person
# would, until $done says so. Only real buttons count: not the X in a title bar.
# It never agrees to licence terms, so an installer that asks for that gets stuck.
function Answer-Windows($done, $seconds = 120) {
  $order = 'Yes', 'Uninstall', 'Install', 'Next', 'OK', 'Finish', 'Close'
  $end = [Environment]::TickCount64 + $seconds * 1000; $asked = @()
  while ([Environment]::TickCount64 -lt $end) {
    if (& $done) { return $asked }
    foreach ($w in $AE::RootElement.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)) {
      try {
        if ($w.Current.ProcessId -in $script:quiet) { continue }
        $all = @($w.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition))
        # Windows' own kind of buttons, or, in a window that has none, any button that says what it does.
        $buttons = @($all | Where-Object { $_.Current.ClassName -in 'Button', 'TNewButton', 'TButton' -and $_.Current.IsEnabled -and !$_.Current.IsOffscreen })
        if (!$buttons.Count) { $buttons = @($all | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $_.Current.Name -match '^(Uninstall|Yes|OK)$' -and $_.Current.IsEnabled }) }
        $pick = $null
        foreach ($n in $order) { $pick = $buttons | Where-Object { ($_.Current.Name -replace '[&<>]', '').Trim() -eq $n } | Select-Object -First 1; if ($pick) { break } }
        if (!$pick) { continue }
        $h = [IntPtr]$w.Current.NativeWindowHandle
        [W]::SetWindowPos($h, [IntPtr]::new(-1), 130, 330, 0, 0, 0x0041) | Out-Null
        [W]::SetForegroundWindow($h) | Out-Null
        Wait 1300
        $asked += "$($w.Current.Name): $($pick.Current.Name -replace '&', '')"
        Write-Host "  it asks, $($asked[-1])"
        Shot "asks-$($w.Current.Name -replace '\W+', '-')-$($asked.Count)"
        Click-At $pick
        Wait 600
        break
      } catch { Write-Host "  (window went away: $_)" }
    }
    Wait 250
  }
  Shot 'asks-stuck'
  throw "it did not finish; answered: $($asked -join ' | ')"
}
