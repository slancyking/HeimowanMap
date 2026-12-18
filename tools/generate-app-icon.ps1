param(
    [string]$OutputPath = (Join-Path $PSScriptRoot "..\assets\app-icon.png")
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$size = 256
$bitmap = New-Object System.Drawing.Bitmap(
    $size,
    $size,
    [System.Drawing.Imaging.PixelFormat]::Format32bppArgb
)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
$graphics.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
$graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
$graphics.Clear([System.Drawing.Color]::Transparent)

function New-RoundedRectanglePath {
    param(
        [float]$X,
        [float]$Y,
        [float]$Width,
        [float]$Height,
        [float]$Radius
    )

    $diameter = $Radius * 2
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc($X, $Y, $diameter, $diameter, 180, 90)
    $path.AddArc($X + $Width - $diameter, $Y, $diameter, $diameter, 270, 90)
    $path.AddArc(
        $X + $Width - $diameter,
        $Y + $Height - $diameter,
        $diameter,
        $diameter,
        0,
        90
    )
    $path.AddArc($X, $Y + $Height - $diameter, $diameter, $diameter, 90, 90)
    $path.CloseFigure()
    return $path
}

try {
    $plate = New-RoundedRectanglePath -X 18 -Y 18 -Width 220 -Height 220 -Radius 48
    $plateBounds = New-Object System.Drawing.RectangleF(18, 18, 220, 220)
    $plateBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        $plateBounds,
        [System.Drawing.Color]::FromArgb(255, 23, 43, 75),
        [System.Drawing.Color]::FromArgb(255, 7, 16, 33),
        54.0
    )
    $graphics.FillPath($plateBrush, $plate)

    $graphics.SetClip($plate)
    $foldBack = New-Object System.Drawing.SolidBrush(
        [System.Drawing.Color]::FromArgb(35, 85, 224, 211)
    )
    $foldFront = New-Object System.Drawing.SolidBrush(
        [System.Drawing.Color]::FromArgb(20, 107, 164, 255)
    )
    $graphics.FillPolygon(
        $foldBack,
        [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new(35, 74),
            [System.Drawing.PointF]::new(98, 49),
            [System.Drawing.PointF]::new(98, 220),
            [System.Drawing.PointF]::new(35, 194)
        )
    )
    $graphics.FillPolygon(
        $foldFront,
        [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new(98, 49),
            [System.Drawing.PointF]::new(164, 76),
            [System.Drawing.PointF]::new(164, 220),
            [System.Drawing.PointF]::new(98, 220)
        )
    )
    $graphics.FillPolygon(
        $foldBack,
        [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new(164, 76),
            [System.Drawing.PointF]::new(222, 49),
            [System.Drawing.PointF]::new(222, 190),
            [System.Drawing.PointF]::new(164, 220)
        )
    )

    $foldPen = New-Object System.Drawing.Pen(
        [System.Drawing.Color]::FromArgb(42, 130, 224, 230),
        2.0
    )
    $graphics.DrawLine($foldPen, 98, 50, 98, 220)
    $graphics.DrawLine($foldPen, 164, 76, 164, 220)
    $graphics.ResetClip()

    $borderPen = New-Object System.Drawing.Pen(
        [System.Drawing.Color]::FromArgb(220, 77, 226, 214),
        5.0
    )
    $graphics.DrawPath($borderPen, $plate)

    $shadowBrush = New-Object System.Drawing.SolidBrush(
        [System.Drawing.Color]::FromArgb(85, 0, 0, 0)
    )
    $stairPoints = [System.Drawing.PointF[]]@(
        [System.Drawing.PointF]::new(66, 190),
        [System.Drawing.PointF]::new(66, 163),
        [System.Drawing.PointF]::new(102, 163),
        [System.Drawing.PointF]::new(102, 135),
        [System.Drawing.PointF]::new(138, 135),
        [System.Drawing.PointF]::new(138, 107),
        [System.Drawing.PointF]::new(174, 107),
        [System.Drawing.PointF]::new(174, 79),
        [System.Drawing.PointF]::new(226, 79),
        [System.Drawing.PointF]::new(226, 190)
    )
    $shadowPoints = [System.Drawing.PointF[]](
        $stairPoints | ForEach-Object {
            [System.Drawing.PointF]::new($_.X + 4, $_.Y + 5)
        }
    )
    $graphics.FillPolygon($shadowBrush, $shadowPoints)

    $stairBounds = New-Object System.Drawing.RectangleF(66, 79, 160, 111)
    $stairBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        $stairBounds,
        [System.Drawing.Color]::FromArgb(255, 102, 184, 255),
        [System.Drawing.Color]::FromArgb(255, 74, 238, 207),
        338.0
    )
    $graphics.FillPolygon($stairBrush, $stairPoints)

    $edgePen = New-Object System.Drawing.Pen(
        [System.Drawing.Color]::FromArgb(185, 225, 255, 250),
        4.0
    )
    $edgePen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $edgePen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $edgePen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
    $graphics.DrawLines(
        $edgePen,
        [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new(68, 164),
            [System.Drawing.PointF]::new(102, 164),
            [System.Drawing.PointF]::new(102, 136),
            [System.Drawing.PointF]::new(138, 136),
            [System.Drawing.PointF]::new(138, 108),
            [System.Drawing.PointF]::new(174, 108),
            [System.Drawing.PointF]::new(174, 80),
            [System.Drawing.PointF]::new(222, 80)
        )
    )

    $pinShadow = New-Object System.Drawing.SolidBrush(
        [System.Drawing.Color]::FromArgb(80, 0, 0, 0)
    )
    $graphics.FillEllipse($pinShadow, 195, 39, 38, 38)
    $graphics.FillPolygon(
        $pinShadow,
        [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new(202, 71),
            [System.Drawing.PointF]::new(217, 96),
            [System.Drawing.PointF]::new(231, 70)
        )
    )

    $pinBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        (New-Object System.Drawing.RectangleF(191, 34, 42, 62)),
        [System.Drawing.Color]::FromArgb(255, 255, 226, 126),
        [System.Drawing.Color]::FromArgb(255, 246, 166, 64),
        90.0
    )
    $pin = New-Object System.Drawing.Drawing2D.GraphicsPath
    $pin.FillMode = [System.Drawing.Drawing2D.FillMode]::Winding
    $pin.AddEllipse(191, 34, 42, 42)
    $pin.AddPolygon(
        [System.Drawing.PointF[]]@(
            [System.Drawing.PointF]::new(198, 68),
            [System.Drawing.PointF]::new(212, 94),
            [System.Drawing.PointF]::new(227, 68)
        )
    )
    $graphics.FillPath($pinBrush, $pin)

    $pinCenter = New-Object System.Drawing.SolidBrush(
        [System.Drawing.Color]::FromArgb(255, 14, 29, 54)
    )
    $graphics.FillEllipse($pinCenter, 204, 47, 16, 16)
    $pinGlint = New-Object System.Drawing.SolidBrush(
        [System.Drawing.Color]::FromArgb(230, 255, 250, 222)
    )
    $graphics.FillEllipse($pinGlint, 207, 50, 5, 5)

    $fullOutputPath = [System.IO.Path]::GetFullPath($OutputPath)
    $outputDirectory = [System.IO.Path]::GetDirectoryName($fullOutputPath)
    [System.IO.Directory]::CreateDirectory($outputDirectory) | Out-Null
    $bitmap.Save($fullOutputPath, [System.Drawing.Imaging.ImageFormat]::Png)
    Write-Host "Generated $fullOutputPath"
}
finally {
    $graphics.Dispose()
    $bitmap.Dispose()
}
