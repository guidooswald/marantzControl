<#
.SYNOPSIS
    Generates all PNG logo, tile, and splash-screen assets required for the Microsoft Store MSIX package.

.DESCRIPTION
    Renders the Marantz M-CR510 rotary-dial emblem (anodized graphite chassis #161513, champagne brass
    bezel ring #C8A96E, machined inner dial #26231F, and 1 o'clock amber pointer #E09132) cleanly
    using Windows System.Drawing anti-aliased graphics into store/Assets/ and store/listing/.
#>
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

Add-Type -AssemblyName System.Drawing

$StoreDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$AssetsDir = Join-Path $StoreDir 'Assets'
$ListingDir = Join-Path $StoreDir 'listing'

New-Item -ItemType Directory -Force -Path $AssetsDir | Out-Null
New-Item -ItemType Directory -Force -Path $ListingDir | Out-Null

function New-RoundedRectPath {
    param(
        [float]$X,
        [float]$Y,
        [float]$Width,
        [float]$Height,
        [float]$Radius
    )
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $Radius * 2.0
    $path.AddArc($X, $Y, $d, $d, 180, 90)
    $path.AddArc($X + $Width - $d, $Y, $d, $d, 270, 90)
    $path.AddArc($X + $Width - $d, $Y + $Height - $d, $d, $d, 0, 90)
    $path.AddArc($X, $Y + $Height - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

function Draw-DialEmblem {
    param(
        [System.Drawing.Graphics]$Graphics,
        [float]$CenterX,
        [float]$CenterY,
        [float]$Size,
        [bool]$DrawRoundedChassis = $true
    )

    $s = $Size
    if ($DrawRoundedChassis) {
        $pad = $s * 0.03
        $box = $s - ($pad * 2.0)
        $corner = $s * 0.16
        $chassisPath = New-RoundedRectPath -X ($CenterX - $box * 0.5) -Y ($CenterY - $box * 0.5) -Width $box -Height $box -Radius $corner
        $chassisBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 0x16, 0x15, 0x13))
        $bevelPen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(255, 0x38, 0x34, 0x2E), [Math]::Max(1.0, $s * 0.035))
        $Graphics.FillPath($chassisBrush, $chassisPath)
        $Graphics.DrawPath($bevelPen, $chassisPath)
        $chassisBrush.Dispose()
        $bevelPen.Dispose()
        $chassisPath.Dispose()
    }

    # Machined inner dial disc (#26231F)
    $dialR = $s * 0.305
    $dialBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 0x26, 0x23, 0x1F))
    $Graphics.FillEllipse($dialBrush, ($CenterX - $dialR), ($CenterY - $dialR), ($dialR * 2.0), ($dialR * 2.0))
    $dialBrush.Dispose()

    # Champagne gold bezel ring (#C8A96E)
    $ringR = $s * 0.305
    $ringW = [Math]::Max(2.0, $s * 0.07)
    $ringPen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(255, 0xC8, 0xA9, 0x6E), $ringW)
    $Graphics.DrawEllipse($ringPen, ($CenterX - $ringR), ($CenterY - $ringR), ($ringR * 2.0), ($ringR * 2.0))
    $ringPen.Dispose()

    # Illuminated amber 1 o'clock pointer notch (#E09132)
    $angle = 60.0 * [Math]::PI / 180.0
    $nx = [float][Math]::Cos($angle)
    $ny = [float](-[Math]::Sin($angle))
    $p1 = New-Object System.Drawing.PointF(($CenterX + $nx * ($s * 0.085)), ($CenterY + $ny * ($s * 0.085)))
    $p2 = New-Object System.Drawing.PointF(($CenterX + $nx * ($s * 0.225)), ($CenterY + $ny * ($s * 0.225)))
    $ptrPen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(255, 0xE0, 0x91, 0x32), [Math]::Max(1.8, $s * 0.052))
    $ptrPen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $ptrPen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $Graphics.DrawLine($ptrPen, $p1, $p2)
    $ptrPen.Dispose()
}

function Save-SquareIcon {
    param(
        [string]$Path,
        [int]$Size,
        [bool]$TransparentBackground = $true
    )
    $bmp = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    if ($TransparentBackground) {
        $g.Clear([System.Drawing.Color]::Transparent)
        Draw-DialEmblem -Graphics $g -CenterX ($Size * 0.5) -CenterY ($Size * 0.5) -Size ($Size * 0.94) -DrawRoundedChassis $true
    } else {
        $g.Clear([System.Drawing.Color]::FromArgb(255, 0x16, 0x15, 0x13))
        Draw-DialEmblem -Graphics $g -CenterX ($Size * 0.5) -CenterY ($Size * 0.5) -Size ($Size * 0.86) -DrawRoundedChassis $false
    }
    $g.Dispose()
    $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

function Save-BannerAsset {
    param(
        [string]$Path,
        [int]$Width,
        [int]$Height,
        [float]$EmblemSize,
        [float]$TitleSize,
        [float]$SubSize
    )
    $bmp = New-Object System.Drawing.Bitmap($Width, $Height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
    $g.Clear([System.Drawing.Color]::FromArgb(255, 0x16, 0x15, 0x13))

    $cy = $Height * 0.5
    $emblemX = $Width * 0.21
    Draw-DialEmblem -Graphics $g -CenterX $emblemX -CenterY $cy -Size $EmblemSize -DrawRoundedChassis $false

    $textX = $emblemX + ($EmblemSize * 0.52)
    $brassBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 0xC8, 0xA9, 0x6E))
    $mutedBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 0xB4, 0xAE, 0xA3))

    $titleFont = New-Object System.Drawing.Font('Segoe UI', $TitleSize, [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
    $subFont = New-Object System.Drawing.Font('Consolas', $SubSize, [System.Drawing.FontStyle]::Regular, [System.Drawing.GraphicsUnit]::Pixel)

    $g.DrawString('MARANTZ M-CR510', $titleFont, $brassBrush, $textX, ($cy - $TitleSize * 0.95))
    $g.DrawString('MELODY STREAM CONTROLLER', $subFont, $mutedBrush, $textX, ($cy + $SubSize * 0.35))

    $titleFont.Dispose()
    $subFont.Dispose()
    $brassBrush.Dispose()
    $mutedBrush.Dispose()
    $g.Dispose()
    $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

# Standard Store & MSIX visual assets
Save-SquareIcon -Path (Join-Path $AssetsDir 'StoreLogo.png') -Size 50 -TransparentBackground $true
Save-SquareIcon -Path (Join-Path $AssetsDir 'StoreLogo.scale-200.png') -Size 100 -TransparentBackground $true
Save-SquareIcon -Path (Join-Path $AssetsDir 'Square44x44Logo.png') -Size 44 -TransparentBackground $true
Save-SquareIcon -Path (Join-Path $AssetsDir 'Square44x44Logo.targetsize-24_altform-unplated.png') -Size 24 -TransparentBackground $true
Save-SquareIcon -Path (Join-Path $AssetsDir 'Square44x44Logo.targetsize-48_altform-unplated.png') -Size 48 -TransparentBackground $true
Save-SquareIcon -Path (Join-Path $AssetsDir 'Square150x150Logo.png') -Size 150 -TransparentBackground $true

Save-BannerAsset -Path (Join-Path $AssetsDir 'Wide310x150Logo.png') -Width 310 -Height 150 -EmblemSize 78 -TitleSize 17 -SubSize 10
Save-BannerAsset -Path (Join-Path $AssetsDir 'SplashScreen.png') -Width 620 -Height 300 -EmblemSize 140 -TitleSize 32 -SubSize 17

# Partner Center Store listing icon (300x300 opaque anodized graphite card)
Save-SquareIcon -Path (Join-Path $ListingDir 'StoreListingIcon300x300.png') -Size 300 -TransparentBackground $false

Write-Host "Generated Microsoft Store MSIX assets in $AssetsDir and $ListingDir"
