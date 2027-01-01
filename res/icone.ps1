# Dessine la case "Op" du tableau periodique et l'enregistre en icone multi-tailles.
Add-Type -AssemblyName PresentationCore, WindowsBase
$ci = [Globalization.CultureInfo]::InvariantCulture
function Rgb($h) { [Windows.Media.ColorConverter]::ConvertFromString($h) }
function New-Text($s, $taille, $graisse, $brosse) {
  $t = New-Object Windows.Media.Typeface (New-Object Windows.Media.FontFamily 'Segoe UI Variable Display, Segoe UI'), ([Windows.FontStyles]::Normal), $graisse, ([Windows.FontStretches]::Normal)
  (New-Object Windows.Media.FormattedText $s, $ci, 'LeftToRight', $t, $taille, $brosse, 1.0).BuildGeometry((New-Object Windows.Point 0, 0))
}
# Place le contour exact des lettres, sans dependre des marges de la police.
function Move-To($geo, $x, $y) {
  $b = $geo.Bounds; $geo = $geo.Clone()
  $geo.Transform = New-Object Windows.Media.TranslateTransform ($x - $b.X), ($y - $b.Y); $geo
}
$imgs = foreach ($n in 16, 20, 24, 32, 40, 48, 64, 128, 256) {
  $v = New-Object Windows.Media.DrawingVisual; $d = $v.RenderOpen()
  $petit = $n -le 32
  $fond = New-Object Windows.Media.LinearGradientBrush (Rgb '#82F2C9'), (Rgb '#25BF92'), 55
  $encre = New-Object Windows.Media.SolidColorBrush (Rgb '#08201A')
  $m = 0; $c = $n; $r = $c * 0.235
  $d.DrawRoundedRectangle($fond, $null, (New-Object Windows.Rect $m, $m, $c, $c), $r, $r)
  $g = New-Text 'Op' ($n * 0.6) ([Windows.FontWeights]::Bold) $encre
  $l = $c * $(if ($petit) { 0.82 } else { 0.68 })
  $g = New-Text 'Op' ($n * 0.6 * $l / $g.Bounds.Width) ([Windows.FontWeights]::Bold) $encre
  $b = $g.Bounds
  $y = if ($petit) { ($n - $b.Height) / 2 } else { $c * 0.385 }
  $d.DrawGeometry($encre, $null, (Move-To $g (($n - $b.Width) / 2) $y))
  if (-not $petit) {
    $k = New-Text '119' ($n * 0.19) ([Windows.FontWeights]::SemiBold) $encre
    $d.DrawGeometry($encre, $null, (Move-To $k ($c * 0.135) ($c * 0.12)))
  }
  $d.Close()
  $i = New-Object Windows.Media.Imaging.RenderTargetBitmap $n, $n, 96, 96, ([Windows.Media.PixelFormats]::Pbgra32); $i.Render($v)
  $p = New-Object Windows.Media.Imaging.PngBitmapEncoder; $p.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($i))
  $f = New-Object IO.MemoryStream; $p.Save($f); , @($n, $f.ToArray())
}
$o = New-Object IO.BinaryWriter ([IO.File]::Create("$PSScriptRoot\optimium.ico"))
$o.Write([uint16]0); $o.Write([uint16]1); $o.Write([uint16]$imgs.Count); $off = 6 + 16 * $imgs.Count
foreach ($i in $imgs) { $s = [byte]($i[0] % 256); $o.Write($s); $o.Write($s); $o.Write([uint16]0); $o.Write([uint16]1); $o.Write([uint16]32); $o.Write([uint32]$i[1].Length); $o.Write([uint32]$off); $off += $i[1].Length }
foreach ($i in $imgs) { $o.Write([byte[]]$i[1]) }; $o.Close()
