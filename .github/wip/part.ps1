param($App, $Parts)
. "$PSScriptRoot\stories.ps1"
foreach ($p in $Parts -split ',') { Part $App $p }
