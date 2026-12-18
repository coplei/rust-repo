# Genera los iconos de VANTA a partir del logo oficial (PNG 1254x1254).
#   vanta.ico      icono de la app (emblema sobre fondo oscuro redondeado)
#   vanta_rec.ico  igual, con un punto rojo de "grabando"
#   vanta_logo.png logo completo (para el README)
# Uso: powershell -File make_icons.ps1 <logo.png>
param([Parameter(Mandatory)][string]$Logo)
Add-Type -AssemblyName System.Drawing
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$src = New-Object Drawing.Bitmap $Logo
Copy-Item $Logo (Join-Path $here "vanta_logo.png") -Force

# emblema (la V dentro del círculo), medido en el logo: x 194-1064, y 132-808
$em = New-Object Drawing.Rectangle 186, 124, 886, 692

function Frame([int]$size, [bool]$rec) {
    $bmp = New-Object Drawing.Bitmap $size, $size, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.InterpolationMode = 'HighQualityBicubic'; $g.PixelOffsetMode = 'HighQuality'
    $g.Clear([Drawing.Color]::Transparent)
    # fondo redondeado #000200
    $r = [math]::Max(2, $size * 0.22); $d = 2 * $r
    $path = New-Object Drawing.Drawing2D.GraphicsPath
    $path.AddArc(0, 0, $d, $d, 180, 90); $path.AddArc($size - $d - 0.01, 0, $d, $d, 270, 90)
    $path.AddArc($size - $d - 0.01, $size - $d - 0.01, $d, $d, 0, 90); $path.AddArc(0, $size - $d - 0.01, $d, $d, 90, 90)
    $path.CloseFigure()
    $g.FillPath((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(255, 0, 2, 0))), $path)
    # emblema centrado (los iconos pequeños usan más área para que se lea)
    $pad = if ($size -le 24) { 0.02 } elseif ($size -le 48) { 0.06 } else { 0.09 }
    $avail = $size * (1 - 2 * $pad)
    $s = [math]::Min($avail / $em.Width, $avail / $em.Height)
    $w = $em.Width * $s; $h = $em.Height * $s
    $dst = New-Object Drawing.RectangleF (($size - $w) / 2), (($size - $h) / 2), $w, $h
    $g.SetClip($path)
    $g.DrawImage($src, $dst, $em, [Drawing.GraphicsUnit]::Pixel)
    $g.ResetClip()
    if ($rec) {
        $dot = $size * 0.36; $x = $size - $dot - $size * 0.02; $y = $size - $dot - $size * 0.02
        $g.FillEllipse((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(255, 0, 2, 0))), $x - $size * 0.05, $y - $size * 0.05, $dot + $size * 0.1, $dot + $size * 0.1)
        $g.FillEllipse((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(255, 255, 59, 59))), $x, $y, $dot, $dot)
    }
    $g.Dispose()
    $ms = New-Object IO.MemoryStream
    $bmp.Save($ms, [Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    , $ms.ToArray()
}

function Ico([string]$name, [bool]$rec) {
    $sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
    $imgs = foreach ($s in $sizes) { , (Frame $s $rec) }
    $ms = New-Object IO.MemoryStream; $bw = New-Object IO.BinaryWriter $ms
    $bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$sizes.Count)
    $off = 6 + 16 * $sizes.Count
    for ($i = 0; $i -lt $sizes.Count; $i++) {
        $s = $sizes[$i]; $b = if ($s -ge 256) { 0 } else { $s }
        $bw.Write([byte]$b); $bw.Write([byte]$b); $bw.Write([byte]0); $bw.Write([byte]0)
        $bw.Write([uint16]1); $bw.Write([uint16]32); $bw.Write([uint32]$imgs[$i].Length); $bw.Write([uint32]$off)
        $off += $imgs[$i].Length
    }
    foreach ($im in $imgs) { $bw.Write($im) }
    [IO.File]::WriteAllBytes((Join-Path $here $name), $ms.ToArray())
}

Ico "vanta.ico" $false
Ico "vanta_rec.ico" $true
[IO.File]::WriteAllBytes((Join-Path $here "preview_48.png"), (Frame 48 $false))
[IO.File]::WriteAllBytes((Join-Path $here "preview_16.png"), (Frame 16 $false))
[IO.File]::WriteAllBytes((Join-Path $here "preview_rec_32.png"), (Frame 32 $true))
$src.Dispose()
"ok"
