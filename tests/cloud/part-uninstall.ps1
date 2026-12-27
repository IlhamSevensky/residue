# The second part, on video: uninstall real apps from Residue itself, answer their
# own uninstallers, and move what they left to Quarantine. Loaded by run.ps1.
$keepPrints = $keepData | ForEach-Object { (Get-FolderPrint $_) -join "`n" }
# A file of the user's own inside a program folder: it must never be preselected.
$own = 'C:\Program Files\WinMerge\my comparison notes.docx'
Set-Content -LiteralPath $own 'A made-up personal document'
$known = & $cli apps --json | ConvertFrom-Json -Depth 20
foreach ($a in $apps) { Check "$($a.name) is in Residue's list of installed apps" ([bool]($known | Where-Object { $_.identity.name -match $a.match })) }

Open-Screen
Start-Recording $ffmpeg "$Out\residue-uninstall-apps.mp4"
$script:quiet = @((Get-Process).Id)
Say 'Uninstall apps from Residue' 'Real apps on a throwaway Windows PC in the cloud. Each has a different kind of installer.' 3000

foreach ($a in $gone) {
  # WinMerge also installs a small Store package for the Explorer menu, with a line
  # of its own. The app itself is the one from its installer.
  $id = @($known | Where-Object { $_.identity.name -match $a.match -and $_.identity.id -like 'HK*' })[0].identity
  Say $a.name "Kind of installer: $($a.installer)." 600
  Press-Fixed 'Apps'
  Await 'Search apps' | Out-Null
  Wait 1500
  Click-At (@(All 'Search apps')[0])
  [System.Windows.Forms.SendKeys]::SendWait('^a')
  [System.Windows.Forms.SendKeys]::SendWait(($id.name -split ' ')[0])
  Wait 900
  # VLC's leftovers are put back with Undo, so asking about those is right.
  $stale = @(Names | Where-Object { $_ -like '*You can still review what it left*' -and $_ -notlike 'VLC*' })
  Check "Before $($a.name): Apps doesn't ask to review what was already moved" (!$stale.Count) ($stale -join '; ')
  $row = @(Names | Where-Object { $_ -eq "Uninstall $($id.name)" })[0]
  if (!$row) { Shot "no-row-$($a.id)"; throw "no Uninstall button for $($a.name); there is: $(@(Names) -join ' | ')" }
  Press-Fixed $row
  Await 'Personal files' 40 | Out-Null
  for ($i = 0; $i -lt 160 -and (Names | Where-Object { $_ -like 'Checking the app*' }); $i++) { Wait 250 }
  Wait 1500; Shot "u-$($a.id)-1-ask"
  Click-At (@(All 'Uninstall' | Sort-Object { $_.Current.BoundingRectangle.Bottom })[-1])
  Say "$($a.name): its own uninstaller" 'Residue starts it and waits. It asks its own questions, as always.' 300
  $asked = @(Answer-Windows { [bool]@(All 'Back to apps').Count })
  Wait 1200
  Check "$($a.name) was uninstalled from Residue" (!@(Entry $a).Count) "$($a.installer); its uninstaller asked $($asked.Count) times: $($asked -join ' | ')"
  Shot "u-$($a.id)-2-left"

  $rest = @(& $cli apps --json | ConvertFrom-Json -Depth 20 | Where-Object { $_.identity.name -match $a.match })
  Check "$($a.name): no part of it is still listed as an installed app" (!$rest.Count) (($rest | ForEach-Object { "$($_.identity.name) ($($_.identity.source))" }) -join '; ')
  $file = "$Out\left-$($a.id).json"
  & $cli leftovers $id.id --out $file | Out-Null
  $L = [pscustomobject]@{ findings = @() }
  if (Test-Path $file) { $L = Read-Report $file }
  $offer = @(Offered $L)
  Check "$($a.name): only its own things are offered" (!@(Shown $L | Where-Object { !(Belongs $_ $a) }).Count) (List (Shown $L))
  $was = @(Shown $L | Where-Object { Was-Class $classes0 $_.target })
  Check "$($a.name): no file type or component is offered that was there before it" (!$was.Count) (List $was)
  # Judged by what is really on the disk, not only by what Residue says.
  $stay = @(Get-DataFolders | Where-Object { $_ -match $a.match })
  $missed = @($stay | Where-Object { $d = $_; !($offer | Where-Object { $_.target.path -eq $d }) })
  Check "$($a.name): every folder it left is found after the uninstall" (!$missed.Count) $($missed.Count ? "missed: $($missed -join '; ')" : "$($stay.Count) folders")
  if (!$offer.Count) {
    Check "$($a.name): Residue says nothing can be removed" ([bool]@(All ($L.findings.Count ? 'Nothing to remove' : 'Nothing left behind')).Count) (List $L.findings)
    Say "$($a.name): nothing left behind" 'Its uninstaller cleaned up everything.' 2500
    Press-Fixed 'Back to apps'
    continue
  }
  if ($a.id -eq 'winmerge') {
    # Everything else it left is moved below; this folder stays, as the user would want.
    $dir = @($offer | Where-Object { $_.target.path -eq $a.folder })
    Check 'A program folder with a personal document in it is not marked safe' ($dir.Count -and $dir[0].class -ne 'proof' -and !$dir[0].would_preselect) (List $dir)
    $offer = @($offer | Where-Object { $_ -notin $dir })
  }
  $was = @{}
  foreach ($f in $offer) { $was[(Show-Target $f.target)] = Get-Print $f.target }
  Say "$($a.name): what it left" "$($offer.Count) of its items can go. Folders are looked at before they are selected." 2000
  # Here every item has a card of its own that shows its path.
  # All file extensions share one card, which says which app opened them.
  $ext = @($offer | Where-Object { $_.target.kind -eq 'reg_key' -and $_.target.key -match '\\Classes\\\.[^\\]+$' })
  if ($ext.Count -gt 1) { Tick-Near "Only $($id.name) opened these files" } else { $ext = @() }
  foreach ($f in $offer | Where-Object { $_ -notin $ext }) {
    # As the window writes it.
    $path = (Show-Target $f.target) -replace ' > ', ' : ' -replace ' \(32-bit\)$', ''
    if ($f.target.kind -eq 'folder' -and $f.class -ne 'proof') {
      Press-Near $path 'View details'
      Await 'Select for removal' | Out-Null
      Shot "u-$($a.id)-3-details"; Wait 1200
      Press-Fixed 'Select for removal'
    } else { Tick-Near $path }
  }
  if (!@(Names | Where-Object { $_ -match '^Review [1-9]\d* items?$' }).Count) { Note "$($a.name): nothing was selected"; continue }
  Move-Them "u-$($a.id)-4"
  $now = @(Quarantined | Where-Object { $_.state -eq 'moved' -and $was.ContainsKey((Show-Target $_.target)) })
  Check "$($a.name): all it left is in Quarantine and gone from its place" ($now.Count -eq $offer.Count -and !@($now | Where-Object { $null -ne (Get-Print $_.target) }).Count) "$($now.Count) of $($offer.Count): $(($now | ForEach-Object { Show-Target $_.target }) -join '; ')"
  if ($a.id -eq 'vlc') {
    Say 'Undo' 'One press puts all of it back.' 600
    Press-Fixed 'Undo'
    for ($i = 0; $i -lt 80 -and @(Quarantined | Where-Object { $_.state -eq 'moved' -and $was.ContainsKey((Show-Target $_.target)) }).Count; $i++) { Wait 250 }
    Wait 1000; Shot 'u-vlc-5-undone'
    $diff = @($now | Where-Object { (Get-Print $_.target) -cne $was[(Show-Target $_.target)] })
    Check 'Undo brought everything of VLC back the same' ($now.Count -and !$diff.Count) (($diff | ForEach-Object { Show-Target $_.target }) -join '; ')
  }
}
Check 'The personal document in the program folder is still there' ((Test-Path -LiteralPath $own) -and (Get-Content -LiteralPath $own) -eq 'A made-up personal document')
$same = $true
for ($i = 0; $i -lt $keepData.Count; $i++) { if (((Get-FolderPrint $keepData[$i]) -join "`n") -cne @($keepPrints)[$i]) { $same = $false } }
Check 'Notepad++ was not touched by any of the uninstalls' ($same -and @(Entry $keep[0]).Count)
Check 'All personal files are still there after the uninstalls' (Personal-Safe)
$bad = @($checks | Where-Object { $_.ok -eq $false }).Count
Say 'Done' "$(@($checks | Where-Object ok).Count) checks passed, $bad failed. Notepad++ and the personal files were checked too." 4000
