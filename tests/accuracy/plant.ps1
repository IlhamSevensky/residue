# What a recorded setup does: plants parts of an app. Runs in Windows PowerShell 5.1.
param($App, $Parts)
. "$PSScriptRoot\stories.ps1"
foreach ($p in $Parts -split ',') { Part $App $p }
