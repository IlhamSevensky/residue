# Windows' own text recognition (Windows PowerShell 5.1). Prints one line of text per line with its place.
param([string]$Picture, [int]$Zoom = 2)
Add-Type -AssemblyName System.Runtime.WindowsRuntime, System.Drawing
$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
$null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Foundation, ContentType = WindowsRuntime]
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
$as = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
function Await($op, $type) { $t = $as.MakeGenericMethod($type).Invoke($null, @($op)); $t.Wait(-1) | Out-Null; $t.Result }
$src = [System.Drawing.Image]::FromFile($Picture); $big = "$Picture.big.png"
$b = New-Object System.Drawing.Bitmap ($src.Width * $Zoom), ($src.Height * $Zoom); $g = [System.Drawing.Graphics]::FromImage($b); $g.InterpolationMode = 'HighQualityBicubic'; $g.DrawImage($src, 0, 0, $b.Width, $b.Height); $b.Save($big); $g.Dispose(); $b.Dispose(); $src.Dispose()
$engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
if (!$engine) { 'NO-OCR'; exit 1 }
$f = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($big)) ([Windows.Storage.StorageFile])
$s = Await ($f.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$d = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($s)) ([Windows.Graphics.Imaging.BitmapDecoder])
$m = Await ($d.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
$r = Await ($engine.RecognizeAsync($m)) ([Windows.Media.Ocr.OcrResult])
foreach ($l in $r.Lines) { $x = ($l.Words | ForEach-Object { $_.BoundingRect.X } | Measure-Object -Minimum).Minimum; $y = ($l.Words | ForEach-Object { $_.BoundingRect.Y } | Measure-Object -Minimum).Minimum; $x2 = ($l.Words | ForEach-Object { $_.BoundingRect.X + $_.BoundingRect.Width } | Measure-Object -Maximum).Maximum; $y2 = ($l.Words | ForEach-Object { $_.BoundingRect.Y + $_.BoundingRect.Height } | Measure-Object -Maximum).Maximum; "{0}`t{1}`t{2}`t{3}`t{4}" -f [int]($x / $Zoom), [int]($y / $Zoom), [int]($x2 / $Zoom), [int]($y2 / $Zoom), $l.Text }
$s.Dispose(); Remove-Item $big -ErrorAction SilentlyContinue
