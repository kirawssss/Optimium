# Assemble optimium.ico, aux tailles que demande Windows, a partir de icone.png.
Add-Type -AssemblyName System.Drawing
$source = [Drawing.Image]::FromFile("$PSScriptRoot\icone.png")
$imgs = foreach ($n in 16, 20, 24, 32, 40, 48, 64, 128, 256) {
  $b = New-Object Drawing.Bitmap $n, $n, ([Drawing.Imaging.PixelFormat]::Format32bppPArgb); $g = [Drawing.Graphics]::FromImage($b)
  $g.InterpolationMode = 'HighQualityBicubic'; $g.PixelOffsetMode = 'HighQuality'; $g.CompositingQuality = 'HighQuality'
  $g.DrawImage($source, 0, 0, $n, $n); $g.Dispose()
  $f = New-Object IO.MemoryStream; $b.Save($f, [Drawing.Imaging.ImageFormat]::Png); $b.Dispose(); , @($n, $f.ToArray())
}
$source.Dispose()
$o = New-Object IO.BinaryWriter ([IO.File]::Create("$PSScriptRoot\optimium.ico"))
$o.Write([uint16]0); $o.Write([uint16]1); $o.Write([uint16]$imgs.Count); $off = 6 + 16 * $imgs.Count
foreach ($i in $imgs) { $s = [byte]($i[0] % 256); $o.Write($s); $o.Write($s); $o.Write([uint16]0); $o.Write([uint16]1); $o.Write([uint16]32); $o.Write([uint32]$i[1].Length); $o.Write([uint32]$off); $off += $i[1].Length }
foreach ($i in $imgs) { $o.Write([byte[]]$i[1]) }; $o.Close()
