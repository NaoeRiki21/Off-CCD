param(
    [string]$OutPath = (Join-Path $PSScriptRoot '..\logo.ico'),
    [string]$PreviewDir = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

Add-Type -AssemblyName System.Drawing

function New-RoundedRectPath {
    param(
        [float]$X,
        [float]$Y,
        [float]$Width,
        [float]$Height,
        [float]$Radius
    )
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $diameter = [Math]::Min([Math]::Min($Width, $Height), $Radius * 2.0)
    if ($diameter -le 0.0) {
        $path.AddRectangle([System.Drawing.RectangleF]::new($X, $Y, $Width, $Height))
        return $path
    }
    $path.AddArc($X, $Y, $diameter, $diameter, 180.0, 90.0)
    $path.AddArc($X + $Width - $diameter, $Y, $diameter, $diameter, 270.0, 90.0)
    $path.AddArc($X + $Width - $diameter, $Y + $Height - $diameter, $diameter, $diameter, 0.0, 90.0)
    $path.AddArc($X, $Y + $Height - $diameter, $diameter, $diameter, 90.0, 90.0)
    $path.CloseFigure()
    return $path
}

function Render-IconPngBytes {
    param(
        [int]$Size
    )

    $supersample = if ($Size -le 48) { 8 } else { 4 }
    $workSize = $Size * $supersample
    $scale = [float]$workSize / 64.0

    $isSmall = $Size -le 24
    $strokeUnits = if ($isSmall) { 2.2 } else { 1.5 }
    $leftAlpha = if ($isSmall) { [int][Math]::Round(255 * 0.26) } else { [int][Math]::Round(255 * 0.22) }

    $workBmp = $null
    $workG = $null
    $outBmp = $null
    $outG = $null
    $imgAttrs = $null
    $basePath = $null
    $borderPath = $null
    $leftPath = $null
    $rightPath = $null
    $dotTopPath = $null
    $dotBottomPath = $null
    $baseBrush = $null
    $borderPen = $null
    $leftBrush = $null
    $slashPen = $null
    $rightBrush = $null
    $dotBrush = $null
    $ms = $null

    try {
        # Render in premultiplied ARGB so downsampling avoids dark alpha fringes.
        $workBmp = New-Object System.Drawing.Bitmap(
            $workSize,
            $workSize,
            [System.Drawing.Imaging.PixelFormat]::Format32bppPArgb
        )
        $workG = [System.Drawing.Graphics]::FromImage($workBmp)
        $workG.Clear([System.Drawing.Color]::Transparent)
        $workG.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
        $workG.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $workG.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::Default
        $workG.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceOver

        $baseColor = [System.Drawing.Color]::FromArgb(255, 0x23, 0x25, 0x2B)
        $borderColor = [System.Drawing.Color]::FromArgb([int][Math]::Round(255 * 0.18), 255, 255, 255)
        $leftColor = [System.Drawing.Color]::FromArgb($leftAlpha, 255, 255, 255)
        $rightColor = [System.Drawing.Color]::FromArgb(255, 0x34, 0xC7, 0x59)
        $dotColor = [System.Drawing.Color]::FromArgb([int][Math]::Round(255 * 0.28), 9, 32, 16)

        # Base graphite rounded square: (2, 2, 60, 60), rx=14
        $basePath = New-RoundedRectPath -X (2.0 * $scale) -Y (2.0 * $scale) -Width (60.0 * $scale) -Height (60.0 * $scale) -Radius (14.0 * $scale)
        $baseBrush = New-Object System.Drawing.SolidBrush($baseColor)
        $workG.FillPath($baseBrush, $basePath)

        # Inset border so outer stroke edge aligns flush with base silhouette (no clipping/halo)
        $inset = $strokeUnits * 0.5
        $borderPath = New-RoundedRectPath `
            -X ((2.0 + $inset) * $scale) `
            -Y ((2.0 + $inset) * $scale) `
            -Width ((60.0 - $strokeUnits) * $scale) `
            -Height ((60.0 - $strokeUnits) * $scale) `
            -Radius ((14.0 - $inset) * $scale)
        $borderPen = New-Object System.Drawing.Pen($borderColor, ($strokeUnits * $scale))
        $borderPen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
        $workG.DrawPath($borderPen, $borderPath)

        # Left chip (CCD0 / Off): (12, 14, 17, 36), rx=4.5
        $leftPath = New-RoundedRectPath -X (12.0 * $scale) -Y (14.0 * $scale) -Width (17.0 * $scale) -Height (36.0 * $scale) -Radius (4.5 * $scale)
        $leftBrush = New-Object System.Drawing.SolidBrush($leftColor)
        $workG.FillPath($leftBrush, $leftPath)

        if ($Size -ge 32) {
            $slashPen = New-Object System.Drawing.Pen($baseColor, (2.5 * $scale))
            $slashPen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
            $slashPen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
            $slashPen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
            $workG.DrawLine($slashPen, (16.5 * $scale), (20.5 * $scale), (24.5 * $scale), (43.5 * $scale))
        }

        # Right chip (CCD1 / Active): (35, 14, 17, 36), rx=4.5
        $rightPath = New-RoundedRectPath -X (35.0 * $scale) -Y (14.0 * $scale) -Width (17.0 * $scale) -Height (36.0 * $scale) -Radius (4.5 * $scale)
        $rightBrush = New-Object System.Drawing.SolidBrush($rightColor)
        $workG.FillPath($rightBrush, $rightPath)

        if ($Size -ge 48) {
            $dotBrush = New-Object System.Drawing.SolidBrush($dotColor)
            $dotTopPath = New-RoundedRectPath -X (39.0 * $scale) -Y (20.0 * $scale) -Width (9.0 * $scale) -Height (9.0 * $scale) -Radius (2.0 * $scale)
            $dotBottomPath = New-RoundedRectPath -X (39.0 * $scale) -Y (35.0 * $scale) -Width (9.0 * $scale) -Height (9.0 * $scale) -Radius (2.0 * $scale)
            $workG.FillPath($dotBrush, $dotTopPath)
            $workG.FillPath($dotBrush, $dotBottomPath)
        }

        $outBmp = New-Object System.Drawing.Bitmap(
            $Size,
            $Size,
            [System.Drawing.Imaging.PixelFormat]::Format32bppPArgb
        )
        $outBmp.SetResolution(96.0, 96.0)
        $outG = [System.Drawing.Graphics]::FromImage($outBmp)
        $outG.Clear([System.Drawing.Color]::Transparent)
        $outG.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
        $outG.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $outG.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::Default
        $outG.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBilinear
        $outG.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy

        $imgAttrs = New-Object System.Drawing.Imaging.ImageAttributes
        $imgAttrs.SetWrapMode([System.Drawing.Drawing2D.WrapMode]::TileFlipXY)
        $destRect = [System.Drawing.Rectangle]::new(0, 0, $Size, $Size)
        $outG.DrawImage(
            $workBmp,
            $destRect,
            0,
            0,
            $workSize,
            $workSize,
            [System.Drawing.GraphicsUnit]::Pixel,
            $imgAttrs
        )

        # Save straight-alpha 32bpp RGBA PNG via Format32bppArgb clone
        $pngBmp = $outBmp.Clone($destRect, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        try {
            $ms = New-Object System.IO.MemoryStream
            $pngBmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
            return ,$ms.ToArray()
        }
        finally {
            $pngBmp.Dispose()
        }
    }
    finally {
        foreach ($obj in @(
            $ms, $dotBrush, $rightBrush, $slashPen, $leftBrush, $borderPen, $baseBrush,
            $dotBottomPath, $dotTopPath, $rightPath, $leftPath, $borderPath, $basePath,
            $imgAttrs, $outG, $outBmp, $workG, $workBmp
        )) {
            if ($null -ne $obj) {
                $obj.Dispose()
            }
        }
    }
}

$sizes = @(16, 24, 32, 48, 64, 256)
$frames = New-Object 'System.Collections.Generic.List[object]'

$savePreview = -not [string]::IsNullOrWhiteSpace($PreviewDir)
if ($savePreview) {
    $resolvedPreview = [System.IO.Path]::GetFullPath($PreviewDir)
    if (-not (Test-Path -LiteralPath $resolvedPreview)) {
        New-Item -ItemType Directory -Path $resolvedPreview -Force | Out-Null
    }
}

foreach ($size in $sizes) {
    $pngBytes = Render-IconPngBytes -Size $size
    $frames.Add([PSCustomObject]@{
        Size  = $size
        Bytes = $pngBytes
    })
    if ($savePreview) {
        $previewPath = Join-Path $resolvedPreview ("icon-{0}.png" -f $size)
        [System.IO.File]::WriteAllBytes($previewPath, $pngBytes)
    }
}

$resolvedOut = [System.IO.Path]::GetFullPath($OutPath)
$outParent = [System.IO.Path]::GetDirectoryName($resolvedOut)
if (-not [string]::IsNullOrWhiteSpace($outParent) -and -not (Test-Path -LiteralPath $outParent)) {
    New-Item -ItemType Directory -Path $outParent -Force | Out-Null
}

$fs = $null
$bw = $null
try {
    $fs = [System.IO.File]::Open($resolvedOut, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
    $bw = New-Object System.IO.BinaryWriter($fs)

    # ICONDIR header (6 bytes)
    $bw.Write([uint16]0)                 # idReserved
    $bw.Write([uint16]1)                 # idType (1 = icon)
    $bw.Write([uint16]$frames.Count)     # idCount

    # ICONDIRENTRY table (16 bytes per frame)
    [uint32]$offset = 6 + (16 * $frames.Count)
    foreach ($frame in $frames) {
        [byte]$dim = if ($frame.Size -eq 256) { 0 } else { [byte]$frame.Size }
        $bw.Write($dim)                          # bWidth
        $bw.Write($dim)                          # bHeight
        $bw.Write([byte]0)                       # bColorCount
        $bw.Write([byte]0)                       # bReserved
        $bw.Write([uint16]1)                     # wPlanes
        $bw.Write([uint16]32)                    # wBitCount
        $bw.Write([uint32]$frame.Bytes.Length)   # dwBytesInRes
        $bw.Write($offset)                       # dwImageOffset
        $offset += [uint32]$frame.Bytes.Length
    }

    # Concatenated PNG payloads
    foreach ($frame in $frames) {
        $bw.Write([byte[]]$frame.Bytes)
    }
    $bw.Flush()
}
finally {
    if ($null -ne $bw) { $bw.Dispose() }
    if ($null -ne $fs) { $fs.Dispose() }
}

Write-Output ("Generated {0} ({1} frames, {2} bytes)" -f $resolvedOut, $frames.Count, (Get-Item -LiteralPath $resolvedOut).Length)
