# Dessine la case « Op » et l'enregistre en icône multi-tailles.
Add-Type -AssemblyName System.Drawing
$imgs = foreach ($n in 16,24,32,48,64,256) {
  $b = New-Object Drawing.Bitmap $n,$n; $g = [Drawing.Graphics]::FromImage($b)
  $g.SmoothingMode='AntiAlias'; $g.TextRenderingHint='AntiAliasGridFit'
  $g.Clear([Drawing.Color]::FromArgb(0x17,0x19,0x1B))
  $w=[Math]::Max(1,[int]($n/16)); $acc=[Drawing.Color]::FromArgb(0x3F,0xC6,0xA0)
  $br=New-Object Drawing.SolidBrush $acc
  foreach($r in @(@(0,0,$n,$w),@(0,($n-$w),$n,$w),@(0,0,$w,$n),@(($n-$w),0,$w,$n))){ $g.FillRectangle($br,$r[0],$r[1],$r[2],$r[3]) }
  $f=New-Object Drawing.Font 'Segoe UI Semibold',($n*0.5),([Drawing.FontStyle]::Regular),([Drawing.GraphicsUnit]::Pixel)
  $sf=New-Object Drawing.StringFormat ([Drawing.StringFormat]::GenericTypographic); $sf.Alignment='Center'; $sf.LineAlignment='Center'
  $g.DrawString('Op',$f,[Drawing.Brushes]::White,(New-Object Drawing.RectangleF 0,(-$n*0.03),$n,$n),$sf)
  $m=New-Object IO.MemoryStream; $b.Save($m,[Drawing.Imaging.ImageFormat]::Png); ,@($n,$m.ToArray())
}
$o=New-Object IO.BinaryWriter ([IO.File]::Create("$PSScriptRoot\optimium.ico"))
$o.Write([uint16]0);$o.Write([uint16]1);$o.Write([uint16]$imgs.Count);$off=6+16*$imgs.Count
foreach($i in $imgs){$s=[byte]($i[0]%256);$o.Write($s);$o.Write($s);$o.Write([uint16]0);$o.Write([uint16]1);$o.Write([uint16]32);$o.Write([uint32]$i[1].Length);$o.Write([uint32]$off);$off+=$i[1].Length}
foreach($i in $imgs){$o.Write([byte[]]$i[1])}; $o.Close()
