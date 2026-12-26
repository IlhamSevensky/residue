. "$PSScriptRoot\ui.ps1"
try { Set-DisplayResolution -Width 1600 -Height 1000 -Force | Out-Null } catch { "resolution: $_" }
(New-Object -ComObject Shell.Application).MinimizeAll()
Install-App winmerge
Install-Revo
Get-ChildItem "$env:ProgramFiles\VS Revo Group" -Recurse | ForEach-Object FullName | Set-Content "$out\installed.txt"
Start-Process $revo
Start-Sleep 12; Shot 'started'; Dump 'started'
Get-ItemProperty 'HKCU:\Software\VS Revo Group\Revo Uninstaller\*' -ErrorAction SilentlyContinue | Out-String | Set-Content "$out\settings.txt"
reg.exe export 'HKCU\Software\VS Revo Group' "$out\settings.reg" /y | Out-Null
# Pick WinMerge in the list and press Enter/double click.
$w = (Revo-Windows)[0]; [U]::SetForegroundWindow($w) | Out-Null
$c = New-Object System.Windows.Automation.PropertyCondition $AE::NameProperty, 'WinMerge 2.16.60 x64'
$item = @($AE::FromHandle($w).FindAll($TS::Descendants, $any) | Where-Object { $_.Current.Name -like 'WinMerge*' })
"items: $(($item | ForEach-Object { "$($_.Current.Name)/$($_.Current.ControlType.ProgrammaticName)" }) -join '; ')"
if ($item) {
  $i = $item | Where-Object { $_.Current.Name -match 'x64' } | Select-Object -First 1; if (!$i) { $i = $item[0] }
  $p = $null; if ($i.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$p)) { $p.ScrollIntoView(); Start-Sleep 1 }
  $b = $i.Current.BoundingRectangle
  [U]::Click([int]($b.X + 40), [int]($b.Y + $b.Height / 2), $false, $true); Start-Sleep 2; Shot 'menu'; Dump 'menu'
  [System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep 1
  [U]::Click([int]($b.X + 40), [int]($b.Y + $b.Height / 2), $true, $false)
  foreach ($k in 1..5) { Start-Sleep 5; Shot "after-double-$k" }
  Dump 'after-double'
}

'##### installed'; Get-Content "$out\installed.txt" | Where-Object { $_ -notmatch '\\lang' } | Select-Object -First 40
'##### settings'; if (Test-Path "$out\settings.reg") { Get-Content "$out\settings.reg" | Select-Object -First 80 }
foreach ($f in Get-ChildItem "$out\tree-*.txt") { "##### $($f.Name)"; Get-Content $f | Select-Object -First 220 }
