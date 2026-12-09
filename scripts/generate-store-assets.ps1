# Generates Chrome Web Store PNG assets using System.Drawing with Option 3 palette
$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing

$RootDir = Split-Path -Parent $PSScriptRoot
$OutDir = Join-Path $RootDir "extensions\store-assets"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# Option 3 palette
$ColorBg       = [System.Drawing.Color]::FromArgb(255, 10, 11, 14)      # #0A0B0E
$ColorSurface  = [System.Drawing.Color]::FromArgb(255, 18, 20, 28)      # #12141C
$ColorSurface2 = [System.Drawing.Color]::FromArgb(255, 26, 29, 40)      # #1A1D28
$ColorAccent   = [System.Drawing.Color]::FromArgb(255, 124, 124, 255)   # #7C7CFF
$ColorAccentDk = [System.Drawing.Color]::FromArgb(255, 86, 86, 214)
$ColorEmerald  = [System.Drawing.Color]::FromArgb(255, 52, 211, 153)    # #34D399
$ColorText     = [System.Drawing.Color]::FromArgb(255, 244, 245, 248)
$ColorMuted    = [System.Drawing.Color]::FromArgb(255, 156, 163, 175)
$ColorBorder   = [System.Drawing.Color]::FromArgb(28, 255, 255, 255)
$ColorBorderHi = [System.Drawing.Color]::FromArgb(75, 124, 124, 255)

function New-RoundedRectPath {
    param([float]$X, [float]$Y, [float]$W, [float]$H, [float]$R)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $R * 2
    $path.AddArc($X, $Y, $d, $d, 180, 90)
    $path.AddArc($X + $W - $d, $Y, $d, $d, 270, 90)
    $path.AddArc($X + $W - $d, $Y + $H - $d, $d, $d, 0, 90)
    $path.AddArc($X, $Y + $H - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

function Draw-RoundedCard {
    param(
        [System.Drawing.Graphics]$G,
        [float]$X, [float]$Y, [float]$W, [float]$H, [float]$R,
        [System.Drawing.Color]$FillColor,
        [System.Drawing.Color]$BorderColor = $ColorBorder,
        [float]$BorderWidth = 1.2
    )
    $path = New-RoundedRectPath $X $Y $W $H $R
    $brush = New-Object System.Drawing.SolidBrush($FillColor)
    $G.FillPath($brush, $path)
    $pen = New-Object System.Drawing.Pen($BorderColor, $BorderWidth)
    $G.DrawPath($pen, $path)
    $brush.Dispose()
    $pen.Dispose()
    $path.Dispose()
}

function Draw-Text {
    param(
        [System.Drawing.Graphics]$G,
        [string]$Text,
        [float]$X, [float]$Y,
        [float]$Size = 12,
        [System.Drawing.Color]$Color = $ColorText,
        [System.Drawing.FontStyle]$Style = [System.Drawing.FontStyle]::Regular,
        [float]$MaxWidth = 0
    )
    $font = New-Object System.Drawing.Font("Segoe UI", $Size, $Style, [System.Drawing.GraphicsUnit]::Point)
    $brush = New-Object System.Drawing.SolidBrush($Color)
    if ($MaxWidth -gt 0) {
        $rect = New-Object System.Drawing.RectangleF($X, $Y, $MaxWidth, 200)
        $G.DrawString($Text, $font, $brush, $rect)
    } else {
        $G.DrawString($Text, $font, $brush, $X, $Y)
    }
    $font.Dispose()
    $brush.Dispose()
}

function Draw-Pill {
    param(
        [System.Drawing.Graphics]$G,
        [string]$Text,
        [float]$X, [float]$Y, [float]$W, [float]$H,
        [System.Drawing.Color]$BgColor,
        [System.Drawing.Color]$TextColor,
        [float]$FontSize = 9.5,
        [System.Drawing.Color]$BorderColor = [System.Drawing.Color]::Transparent
    )
    $path = New-RoundedRectPath $X $Y $W $H ($H / 2)
    $brush = New-Object System.Drawing.SolidBrush($BgColor)
    $G.FillPath($brush, $path)
    if ($BorderColor.A -gt 0) {
        $pen = New-Object System.Drawing.Pen($BorderColor, 1)
        $G.DrawPath($pen, $path)
        $pen.Dispose()
    }
    $font = New-Object System.Drawing.Font("Segoe UI", $FontSize, [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Point)
    $tBrush = New-Object System.Drawing.SolidBrush($TextColor)
    $sf = New-Object System.Drawing.StringFormat
    $sf.Alignment = [System.Drawing.StringAlignment]::Center
    $sf.LineAlignment = [System.Drawing.StringAlignment]::Center
    $rect = New-Object System.Drawing.RectangleF($X, $Y, $W, $H)
    $G.DrawString($Text, $font, $tBrush, $rect, $sf)
    $sf.Dispose(); $tBrush.Dispose(); $font.Dispose(); $brush.Dispose(); $path.Dispose()
}

function New-Canvas {
    param([int]$Width, [int]$Height)
    $bmp = New-Object System.Drawing.Bitmap($Width, $Height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::ClearTypeGridFit
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic

    $p1 = New-Object System.Drawing.PointF(0, 0)
    $p2 = New-Object System.Drawing.PointF($Width, $Height)
    $bgBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush($p1, $p2, $ColorBg, [System.Drawing.Color]::FromArgb(255, 16, 18, 28))
    $g.FillRectangle($bgBrush, 0, 0, $Width, $Height)
    $bgBrush.Dispose()

    # Subtle ambient glow
    $glowPath = New-Object System.Drawing.Drawing2D.GraphicsPath
    $glowPath.AddEllipse([int]($Width * 0.55), -80, [int]($Width * 0.6), [int]($Height * 0.6))
    $pgb = New-Object System.Drawing.Drawing2D.PathGradientBrush($glowPath)
    $pgb.CenterColor = [System.Drawing.Color]::FromArgb(42, 124, 124, 255)
    $pgb.SurroundColors = @([System.Drawing.Color]::FromArgb(0, 124, 124, 255))
    $g.FillPath($pgb, $glowPath)
    $pgb.Dispose(); $glowPath.Dispose()

    return @{ Bitmap = $bmp; Graphics = $g }
}

function Draw-BrowserChrome {
    param([System.Drawing.Graphics]$G, [float]$X, [float]$Y, [float]$W, [float]$H, [string]$UrlText)
    Draw-RoundedCard $G $X $Y $W $H 14 $ColorSurface ([System.Drawing.Color]::FromArgb(40, 255, 255, 255)) 1.5
    # Top bar
    $barBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 14, 16, 23))
    $G.FillRectangle($barBrush, $X + 2, $Y + 2, $W - 4, 48)
    $barBrush.Dispose()
    # Traffic dots
    $dots = @(
        [System.Drawing.Color]::FromArgb(255, 248, 113, 113),
        [System.Drawing.Color]::FromArgb(255, 251, 191, 36),
        $ColorEmerald
    )
    for ($i = 0; $i -lt 3; $i++) {
        $db = New-Object System.Drawing.SolidBrush($dots[$i])
        $G.FillEllipse($db, $X + 18 + ($i * 18), $Y + 19, 10, 10)
        $db.Dispose()
    }
    # Address bar
    Draw-RoundedCard $G ($X + 90) ($Y + 11) ($W - 220) 28 8 $ColorBg $ColorBorder 1
    Draw-Text $G $UrlText ($X + 104) ($Y + 16) 10 $ColorMuted
    # Extension toolbar icon active
    Draw-RoundedCard $G ($X + $W - 52) ($Y + 11) 30 28 7 ([System.Drawing.Color]::FromArgb(45, 124, 124, 255)) $ColorBorderHi 1.2
    $ib = New-Object System.Drawing.SolidBrush($ColorAccent)
    $G.FillEllipse($ib, $X + $W - 42, $Y + 20, 10, 10)
    $ib.Dispose()
}

function Draw-ThumbArt {
    param([System.Drawing.Graphics]$G, [float]$X, [float]$Y, [float]$W, [float]$H, [System.Drawing.Color]$C1, [System.Drawing.Color]$C2)
    $path = New-RoundedRectPath $X $Y $W $H 8
    $p1 = New-Object System.Drawing.PointF($X, $Y)
    $p2 = New-Object System.Drawing.PointF(($X + $W), ($Y + $H))
    $grad = New-Object System.Drawing.Drawing2D.LinearGradientBrush($p1, $p2, $C1, $C2)
    $G.FillPath($grad, $path)
    $grad.Dispose(); $path.Dispose()
}

function Save-Png {
    param($Canvas, [string]$FileName)
    $fullPath = Join-Path $OutDir $FileName
    $Canvas.Bitmap.Save($fullPath, [System.Drawing.Imaging.ImageFormat]::Png)
    $Canvas.Graphics.Dispose()
    $Canvas.Bitmap.Dispose()
    Write-Host "Generated $fullPath" -ForegroundColor Green
}

# 1. Screenshot 1: Popup Scanner (1280x800)
$c1 = New-Canvas 1280 800
$g = $c1.Graphics
Draw-Text $g "RustWallpaper Companion v1.1.0" 64 42 22 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "Scan any web page for videos, animated GIFs, and HD images — apply or control playback in one click." 64 80 12 $ColorMuted
Draw-BrowserChrome $g 64 128 1152 620 "https://wallhaven.cc/toplist  •  Active Tab Media Scanner"

# Page thumbnails behind popup
$cards = @(
    @{ X = 96;  Y = 204; C1 = [System.Drawing.Color]::FromArgb(255, 67, 56, 202);  C2 = [System.Drawing.Color]::FromArgb(255, 16, 185, 129); Label = "Cyberpunk Rain Loop (MP4 • 4K)" },
    @{ X = 426; Y = 204; C1 = [System.Drawing.Color]::FromArgb(255, 190, 24, 93);  C2 = [System.Drawing.Color]::FromArgb(255, 124, 58, 237); Label = "Neon Skyline Timelapse (WebM)" },
    @{ X = 96;  Y = 472; C1 = [System.Drawing.Color]::FromArgb(255, 14, 116, 144); C2 = [System.Drawing.Color]::FromArgb(255, 30, 58, 138);  Label = "Aurora Borealis Night (HD Image)" },
    @{ X = 426; Y = 472; C1 = [System.Drawing.Color]::FromArgb(255, 180, 83, 9);   C2 = [System.Drawing.Color]::FromArgb(255, 127, 29, 29);  Label = "Pixel Art Cozy Studio (GIF)" }
)
foreach ($card in $cards) {
    Draw-RoundedCard $g $card.X $card.Y 310 246 12 $ColorBg $ColorBorder 1
    Draw-ThumbArt $g ($card.X + 12) ($card.Y + 12) 286 184 $card.C1 $card.C2
    Draw-Text $g $card.Label ($card.X + 14) ($card.Y + 208) 10 $ColorText ([System.Drawing.FontStyle]::Bold)
}

# Popup overlay on right (370px wide)
$px = 816; $py = 188; $pw = 370; $ph = 532
Draw-RoundedCard $g $px $py $pw $ph 14 $ColorBg $ColorBorderHi 1.8
# Popup Header
Draw-RoundedCard $g ($px + 14) ($py + 14) ($pw - 28) 48 10 $ColorSurface $ColorBorder 1
Draw-Text $g "RustWallpaper" ($px + 28) ($py + 24) 11.5 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Pill $g "v1.1.0" ($px + 152) ($py + 27) 50 20 ([System.Drawing.Color]::FromArgb(40, 124, 124, 255)) $ColorAccent 8.5
Draw-Pill $g "Connected" ($px + 266) ($py + 25) 86 24 ([System.Drawing.Color]::FromArgb(35, 52, 211, 153)) $ColorEmerald 8.5

# Quick Playback Controls
Draw-RoundedCard $g ($px + 14) ($py + 72) ($pw - 28) 78 10 $ColorSurface $ColorBorder 1
Draw-Text $g "QUICK PLAYBACK CONTROLS" ($px + 26) ($py + 82) 8.5 $ColorMuted ([System.Drawing.FontStyle]::Bold)
Draw-Pill $g "Pause" ($px + 26) ($py + 106) 76 30 $ColorSurface2 $ColorText 9 $ColorBorder
Draw-Pill $g "Mute" ($px + 110) ($py + 106) 76 30 $ColorSurface2 $ColorText 9 $ColorBorder
Draw-Pill $g "Next" ($px + 194) ($py + 106) 76 30 $ColorSurface2 $ColorText 9 $ColorBorder
Draw-Pill $g "All" ($px + 278) ($py + 106) 74 30 ([System.Drawing.Color]::FromArgb(40, 124, 124, 255)) $ColorAccent 9 $ColorBorderHi

# Detected Media on This Page
Draw-RoundedCard $g ($px + 14) ($py + 160) ($pw - 28) 252 10 $ColorSurface $ColorBorder 1
Draw-Text $g "DETECTED MEDIA ON THIS PAGE (3)" ($px + 26) ($py + 170) 8.5 $ColorMuted ([System.Drawing.FontStyle]::Bold)
Draw-Pill $g "Rescan" ($px + 286) ($py + 167) 66 22 $ColorSurface2 $ColorText 8.5 $ColorBorder

$scanItems = @(
    @{ Y = 202; Title = "cyberpunk-rain-4k.mp4"; Meta = "VIDEO • 3840x2160"; C1 = $cards[0].C1; C2 = $cards[0].C2 },
    @{ Y = 268; Title = "neon-skyline-loop.webm"; Meta = "VIDEO • 2560x1440"; C1 = $cards[1].C1; C2 = $cards[1].C2 },
    @{ Y = 334; Title = "cozy-pixel-studio.gif"; Meta = "GIF • 1920x1080"; C1 = $cards[3].C1; C2 = $cards[3].C2 }
)
foreach ($it in $scanItems) {
    $iy = $py + $it.Y
    Draw-RoundedCard $g ($px + 24) $iy ($pw - 48) 56 8 $ColorBg $ColorBorder 1
    Draw-ThumbArt $g ($px + 32) ($iy + 8) 56 40 $it.C1 $it.C2
    Draw-Text $g $it.Title ($px + 96) ($iy + 10) 9.5 $ColorText ([System.Drawing.FontStyle]::Bold)
    Draw-Text $g $it.Meta ($px + 96) ($iy + 30) 8 $ColorMuted
    Draw-Pill $g "Apply" ($px + 236) ($iy + 14) 54 28 $ColorAccent $ColorBg 8.5
    Draw-Pill $g "Save" ($px + 296) ($iy + 14) 48 28 $ColorSurface2 $ColorText 8.5 $ColorBorder
}

# Bottom Direct URL bar
Draw-RoundedCard $g ($px + 14) ($py + 422) ($pw - 28) 94 10 $ColorSurface $ColorBorder 1
Draw-Text $g "DIRECT MEDIA URL & OVERLAY SETTINGS" ($px + 26) ($py + 432) 8.5 $ColorMuted ([System.Drawing.FontStyle]::Bold)
Draw-RoundedCard $g ($px + 26) ($py + 456) 226 32 7 $ColorBg $ColorBorder 1
Draw-Text $g "https://cdn.example.com/loop.mp4" ($px + 36) ($py + 463) 8.5 $ColorMuted
Draw-Pill $g "Apply URL" ($px + 260) ($py + 456) 92 32 $ColorAccent $ColorBg 9

Save-Png $c1 "screenshot-1-popup-scanner-1280x800.png"

# 2. Screenshot 2: Hover Apply & Toast (1280x800)
$c2 = New-Canvas 1280 800
$g = $c2.Graphics
Draw-Text $g "1-Click Hover Badge & Instant Toast Confirmation" 64 42 22 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "Hover over any web video, GIF, or HD image to set it as your Windows wallpaper without leaving the page." 64 80 12 $ColorMuted
Draw-BrowserChrome $g 64 128 1152 620 "https://pinterest.com/explore/animated-wallpapers"

# 3-column gallery
$gallery = @(
    @{ X = 96;  Y = 200; W = 340; H = 240; C1 = [System.Drawing.Color]::FromArgb(255, 30, 64, 175);  C2 = [System.Drawing.Color]::FromArgb(255, 109, 40, 217); Featured = $false },
    @{ X = 464; Y = 200; W = 352; H = 280; C1 = [System.Drawing.Color]::FromArgb(255, 99, 102, 241); C2 = [System.Drawing.Color]::FromArgb(255, 16, 185, 129); Featured = $true },
    @{ X = 844; Y = 200; W = 340; H = 240; C1 = [System.Drawing.Color]::FromArgb(255, 190, 18, 60);  C2 = [System.Drawing.Color]::FromArgb(255, 245, 158, 11); Featured = $false },
    @{ X = 96;  Y = 464; W = 340; H = 240; C1 = [System.Drawing.Color]::FromArgb(255, 15, 118, 110); C2 = [System.Drawing.Color]::FromArgb(255, 59, 130, 246); Featured = $false },
    @{ X = 464; Y = 502; W = 352; H = 202; C1 = [System.Drawing.Color]::FromArgb(255, 88, 28, 135);  C2 = [System.Drawing.Color]::FromArgb(255, 236, 72, 153); Featured = $false },
    @{ X = 844; Y = 464; W = 340; H = 240; C1 = [System.Drawing.Color]::FromArgb(255, 51, 65, 85);   C2 = [System.Drawing.Color]::FromArgb(255, 14, 165, 233); Featured = $false }
)
foreach ($item in $gallery) {
    $border = if ($item.Featured) { $ColorAccent } else { $ColorBorder }
    $bw = if ($item.Featured) { 2.0 } else { 1.0 }
    Draw-RoundedCard $g $item.X $item.Y $item.W $item.H 12 $ColorBg $border $bw
    Draw-ThumbArt $g ($item.X + 10) ($item.Y + 10) ($item.W - 20) ($item.H - 20) $item.C1 $item.C2
    if ($item.Featured) {
        Draw-Pill $g "Set as Wallpaper" ($item.X + 24) ($item.Y + 24) 158 34 $ColorAccent $ColorBg 10
        Draw-Pill $g "HD VIDEO" ($item.X + $item.W - 102) ($item.Y + 24) 78 26 ([System.Drawing.Color]::FromArgb(190, 10, 11, 14)) $ColorText 8.5
    }
}

# Bottom-right Option 3 Toast
Draw-RoundedCard $g 826 648 360 72 12 $ColorSurface $ColorBorderHi 1.6
$eb = New-Object System.Drawing.SolidBrush($ColorEmerald)
$g.FillEllipse($eb, 848, 678, 12, 12)
$eb.Dispose()
Draw-Text $g "Applied to Desktop Wallpaper" 872 664 11 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "Sent to RustWallpaper (127.0.0.1:24242)" 872 688 9 $ColorMuted

Save-Png $c2 "screenshot-2-hover-apply-1280x800.png"

# 3. Screenshot 3: Desktop Companion (1280x800)
$c3 = New-Canvas 1280 800
$g = $c3.Graphics
Draw-Text $g "Seamless Windows Desktop & Browser Companion" 64 42 22 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "Hardware-accelerated live wallpapers, floating desktop widgets, and isolated browser profile integration." 64 80 12 $ColorMuted

# Simulated Windows Desktop Monitor Frame
Draw-RoundedCard $g 64 128 1152 620 14 $ColorSurface $ColorBorder 1.5
Draw-ThumbArt $g 78 142 1124 554 ([System.Drawing.Color]::FromArgb(255, 24, 24, 58)) ([System.Drawing.Color]::FromArgb(255, 16, 78, 92))

# Floating Clock + PC Performance Widgets on desktop left
Draw-RoundedCard $g 110 176 260 112 14 ([System.Drawing.Color]::FromArgb(215, 18, 20, 28)) $ColorBorder 1.2
Draw-Text $g "12:48" 132 192 28 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "Wednesday, Dec 9" 134 248 10.5 $ColorMuted

Draw-RoundedCard $g 110 306 260 126 14 ([System.Drawing.Color]::FromArgb(215, 18, 20, 28)) $ColorBorder 1.2
Draw-Text $g "PC PERFORMANCE" 132 322 9 $ColorAccent ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "CPU  4%   •   GPU  12% (D3D11VA)" 132 350 10 $ColorText
Draw-Text $g "RAM  6.4 / 32 GB   •   60 FPS" 132 378 10 $ColorMuted

# RustWallpaper Control Panel window on right
Draw-RoundedCard $g 420 172 748 492 14 $ColorBg $ColorBorderHi 1.6
Draw-RoundedCard $g 420 172 180 492 14 $ColorSurface $ColorBorder 1
Draw-Text $g "RustWallpaper" 444 198 13 $ColorText ([System.Drawing.FontStyle]::Bold)
$tabs = @("Overview", "Library", "Widgets", "Monitors", "Extension", "Appearance", "Settings")
for ($t = 0; $t -lt $tabs.Count; $t++) {
    $ty = 248 + ($t * 44)
    $isExt = ($tabs[$t] -eq "Extension")
    $bg = if ($isExt) { [System.Drawing.Color]::FromArgb(42, 124, 124, 255) } else { [System.Drawing.Color]::Transparent }
    $tc = if ($isExt) { $ColorAccent } else { $ColorMuted }
    if ($isExt) {
        Draw-RoundedCard $g 434 $ty 152 34 8 $bg $ColorBorderHi 1
    }
    Draw-Text $g $tabs[$t] 452 ($ty + 7) 10.5 $tc ([System.Drawing.FontStyle]::Bold)
}

# Extension Tab Content
Draw-Text $g "Browser Companion Extension" 628 198 16 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Pill $g "Bridge Online :24242" 986 200 156 26 ([System.Drawing.Color]::FromArgb(35, 52, 211, 153)) $ColorEmerald 8.5

Draw-RoundedCard $g 628 244 514 134 10 $ColorSurface $ColorBorder 1
Draw-Text $g "1-Click Setup & Isolated Profile Launch" 648 260 11.5 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "Launch Chrome, Brave, or Edge in an isolated profile with v1.1.0 preloaded, or copy the unpacked folder." 648 286 9.5 $ColorMuted -MaxWidth 470
Draw-Pill $g "Launch Isolated Profile" 648 330 184 32 $ColorAccent $ColorBg 9
Draw-Pill $g "Copy Extension Path" 844 330 166 32 $ColorSurface2 $ColorText 9 $ColorBorder

Draw-RoundedCard $g 628 394 514 238 10 $ColorSurface $ColorBorder 1
Draw-Text $g "Local-Only Loopback Architecture" 648 410 11.5 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "• Zero external servers, zero analytics, zero tracking cookies" 648 446 10 $ColorText
Draw-Text $g "• Active-tab media scanner for MP4, WebM, GIF, and HD images" 648 478 10 $ColorText
Draw-Text $g "• Quick toolbar playback controls (Pause, Mute, Next, Monitor)" 648 510 10 $ColorText
Draw-Text $g "• Chrome Web Store ready — works on Chrome, Brave, Edge, Opera, Vivaldi" 648 542 10 $ColorEmerald

# Windows taskbar strip
$tb = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(235, 10, 11, 14))
$g.FillRectangle($tb, 66, 704, 1148, 42)
$tb.Dispose()
Draw-Text $g "Windows 11 Desktop  •  Live Wallpaper Active (D3D11VA)" 92 716 10 $ColorMuted

Save-Png $c3 "screenshot-3-desktop-companion-1280x800.png"

# 4. Small Promo Tile (440x280)
$c4 = New-Canvas 440 280
$g = $c4.Graphics
Draw-RoundedCard $g 16 16 408 248 16 $ColorSurface $ColorBorderHi 1.5
# Emblem
Draw-RoundedCard $g 38 42 54 54 12 ([System.Drawing.Color]::FromArgb(45, 124, 124, 255)) $ColorAccent 1.5
$playBrush = New-Object System.Drawing.SolidBrush($ColorAccent)
$pts = @(
    (New-Object System.Drawing.PointF(58, 57)),
    (New-Object System.Drawing.PointF(58, 81)),
    (New-Object System.Drawing.PointF(78, 69))
)
$g.FillPolygon($playBrush, $pts)
$playBrush.Dispose()

Draw-Text $g "RustWallpaper" 108 42 17 $ColorText ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "Companion" 108 70 14 $ColorAccent ([System.Drawing.FontStyle]::Bold)
Draw-Text $g "Turn any web video, GIF, or HD image into a live Windows desktop wallpaper in one click." 38 118 10.5 $ColorMuted -MaxWidth 364
Draw-Pill $g "Videos  •  GIFs  •  HD Images" 38 196 206 30 ([System.Drawing.Color]::FromArgb(35, 124, 124, 255)) $ColorAccent 9 $ColorBorderHi
Draw-Pill $g "v1.1.0" 332 196 68 30 ([System.Drawing.Color]::FromArgb(35, 52, 211, 153)) $ColorEmerald 9

Save-Png $c4 "promo-small-440x280.png"
