# Production build and packaging script for Rust Wallpaper
$ErrorActionPreference = "Stop"

Write-Host "==========================================================" -ForegroundColor Cyan
Write-Host "  Building Rust Wallpaper Production Release Artifacts" -ForegroundColor Cyan
Write-Host "==========================================================" -ForegroundColor Cyan

$RootDir = Split-Path -Parent $PSScriptRoot
Set-Location $RootDir

# Build only: do not terminate running applications or modify user data.
# 1. Compile all production binaries in release mode
Write-Host "`n[1/4] Compiling release binaries with optimizations (LTO, strip)..." -ForegroundColor Yellow
cargo build --release -p wallpaper-ui -p wallpaper-daemon -p wallpaper-installer -p wallpaper-cli

if ($LASTEXITCODE -ne 0) {
    Write-Error "Release build failed."
    exit 1
}

# 2. Prepare output distribution directory
Write-Host "`n[2/4] Assembling production distribution in dist/..." -ForegroundColor Yellow
$DistDir = Join-Path $RootDir "dist"
$DistBinDir = Join-Path $DistDir "bin\mpv"
$DistAssetsDir = Join-Path $DistDir "assets"

if (Test-Path $DistDir) {
    try {
        Remove-Item -Recurse -Force $DistDir -ErrorAction Stop
    } catch {
        throw "Could not clear '$DistDir'. Close Rust Wallpaper and MPV, then run the build again. $($_.Exception.Message)"
    }
}
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
New-Item -ItemType Directory -Force -Path $DistBinDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $DistAssetsDir "wallpapers") | Out-Null

# 3. Copy compiled binaries and assets
Write-Host "`n[3/4] Copying executables, engine components, and assets..." -ForegroundColor Yellow
$ReleaseDir = Join-Path $RootDir "target\release"

# Unified single executable: RustWallpaper.exe
Copy-Item (Join-Path $ReleaseDir "RustWallpaper.exe") (Join-Path $DistDir "RustWallpaper.exe") -Force -ErrorAction Stop

# Installer executable: RustWallpaper-Setup.exe
Copy-Item (Join-Path $ReleaseDir "RustWallpaper-Setup.exe") (Join-Path $DistDir "RustWallpaper-Setup.exe") -Force -ErrorAction Stop

# Companion daemon, CLI, and uninstaller
Copy-Item (Join-Path $ReleaseDir "wallpaper-daemon.exe") (Join-Path $DistDir "wallpaper-daemon.exe") -Force -ErrorAction Stop
Copy-Item (Join-Path $ReleaseDir "wallpaper-cli.exe") (Join-Path $DistDir "wallpaper-cli.exe") -Force -ErrorAction Stop
Copy-Item (Join-Path $ReleaseDir "uninstall.exe") (Join-Path $DistDir "uninstall.exe") -Force -ErrorAction Stop

# Assets and bundled demo media
Copy-Item (Join-Path $RootDir "assets\icon.ico") (Join-Path $DistAssetsDir "icon.ico") -Force -ErrorAction Stop
Copy-Item (Join-Path $RootDir "assets\icon.png") (Join-Path $DistAssetsDir "icon.png") -Force -ErrorAction Stop
Copy-Item (Join-Path $RootDir "assets\app.manifest") (Join-Path $DistAssetsDir "app.manifest") -Force -ErrorAction Stop
Copy-Item (Join-Path $RootDir "assets\wallpapers\sample-nature.mp4") (Join-Path $DistAssetsDir "wallpapers\sample-nature.mp4") -Force -ErrorAction Stop
Copy-Item (Join-Path $RootDir "assets\wallpapers\sample-abstract.webm") (Join-Path $DistAssetsDir "wallpapers\sample-abstract.webm") -Force -ErrorAction Stop
$DistLocalesDir = Join-Path $DistDir "locales"
New-Item -ItemType Directory -Force -Path $DistLocalesDir | Out-Null
Copy-Item (Join-Path $RootDir "locales\*") $DistLocalesDir -Force -ErrorAction Stop

# Copy the bundled MPV/FFmpeg playback and thumbnail engine.
$UserMpvDir = Join-Path $env:USERPROFILE ".mpv"
$MpvExe = Join-Path $UserMpvDir "mpv.exe"
$FfmpegExe = Join-Path $UserMpvDir "ffmpeg.exe"
if (-not (Test-Path $MpvExe)) {
    throw "Bundled MPV was not found at '$MpvExe'. Install a trusted Windows MPV build before packaging."
}
if (-not (Test-Path $FfmpegExe)) {
    throw "Bundled FFmpeg was not found at '$FfmpegExe'. Thumbnail/metadata extraction requires it."
}
foreach ($file in @("mpv.exe", "ffmpeg.exe", "d3dcompiler_43.dll")) {
    $src = Join-Path $UserMpvDir $file
    if (Test-Path $src) {
        Copy-Item $src (Join-Path $DistBinDir $file) -Force -ErrorAction Stop
    }
}

# Package Browser Extension with the locally protected signing key + Chrome Web Store ZIP
$ExtManifestPath = Join-Path $RootDir "extensions\chrome\manifest.json"
$ExtManifest = Get-Content -Path $ExtManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
$ExtVersion = $ExtManifest.version
if (-not $ExtVersion) {
    throw "Could not determine extension version from '$ExtManifestPath'."
}
$CwsZipName = "RustWallpaper-ChromeWebStore-v$ExtVersion.zip"
$CwsZipPath = Join-Path $DistDir $CwsZipName

python (Join-Path $PSScriptRoot "package-extension.py") --cws-zip $CwsZipPath
if ($LASTEXITCODE -ne 0) {
    throw "Browser extension packaging failed."
}
$DistExtDir = Join-Path $DistDir "extension"
$DistExtUnpackedDir = Join-Path $DistExtDir "unpacked"
New-Item -ItemType Directory -Force -Path $DistExtDir | Out-Null
New-Item -ItemType Directory -Force -Path $DistExtUnpackedDir | Out-Null
Copy-Item (Join-Path $RootDir "extensions\chrome\*") $DistExtUnpackedDir -Recurse -Force
if (Test-Path (Join-Path $RootDir "extensions\chrome.crx")) {
    Copy-Item (Join-Path $RootDir "extensions\chrome.crx") (Join-Path $DistExtDir "chrome.crx") -Force
}
Compress-Archive -Path "$DistExtUnpackedDir\*" -DestinationPath (Join-Path $DistDir "RustWallpaper-Extension.zip") -Force

# 4. Summary, validation and release archive
Write-Host "`n[4/4] Verifying production artifacts..." -ForegroundColor Yellow

$RequiredFiles = @(
    "RustWallpaper.exe",
    "RustWallpaper-Setup.exe",
    "wallpaper-daemon.exe",
    "wallpaper-cli.exe",
    "uninstall.exe",
    "bin\mpv\mpv.exe",
    "bin\mpv\ffmpeg.exe",
    "assets\icon.ico",
    "assets\icon.png",
    "assets\wallpapers\sample-nature.mp4",
    "assets\wallpapers\sample-abstract.webm",
    "extension\chrome.crx",
    "extension\unpacked\manifest.json",
    "extension\unpacked\icons\icon-16.png",
    $CwsZipName
)
foreach ($relativePath in $RequiredFiles) {
    $path = Join-Path $DistDir $relativePath
    if (-not (Test-Path $path -PathType Leaf)) {
        throw "Release package is missing required file '$relativePath'"
    }
}

$Version = (Select-String -Path (Join-Path $RootDir "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches.Groups[1].Value
if (-not $Version) {
    throw "Could not determine release version from Cargo.toml"
}
$ZipPath = Join-Path $DistDir "RustWallpaper-$Version-windows-x64.zip"
$StagingDir = Join-Path $env:TEMP ("RustWallpaper-release-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $StagingDir | Out-Null
try {
    foreach ($runtimeItem in @("RustWallpaper.exe", "RustWallpaper-Setup.exe", "wallpaper-daemon.exe", "wallpaper-cli.exe", "uninstall.exe", "assets", "bin", "extension", "locales")) {
        Copy-Item (Join-Path $DistDir $runtimeItem) $StagingDir -Recurse -Force
    }
    Compress-Archive -Path (Join-Path $StagingDir "*") -DestinationPath $ZipPath -Force
} finally {
    Remove-Item -Recurse -Force $StagingDir -ErrorAction SilentlyContinue
}
$ChecksumPath = "$ZipPath.sha256"
$Checksum = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
"$Checksum  $(Split-Path -Leaf $ZipPath)" | Set-Content -Path $ChecksumPath -Encoding ascii

# Build standalone self-extracting Setup.exe via Windows iexpress.exe
$IexpressStage = Join-Path $env:TEMP ("RustWallpaper-iexpress-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $IexpressStage | Out-Null
try {
    Copy-Item $ZipPath (Join-Path $IexpressStage "package.zip") -Force
    $CmdContent = "@echo off`r`nsetlocal`r`nset `"EXTRACT=%TEMP%\RustWallpaper-Setup`"`r`nif exist `"%EXTRACT%`" rmdir /s /q `"%EXTRACT%`"`r`nmkdir `"%EXTRACT%`" >nul 2>&1`r`ntar.exe -xf `"%~dp0package.zip`" -C `"%EXTRACT%`" >nul 2>&1`r`nif errorlevel 1 (`r`n  powershell -NoProfile -ExecutionPolicy Bypass -Command `"Expand-Archive -LiteralPath '%~dp0package.zip' -DestinationPath '%EXTRACT%' -Force`"`r`n  if errorlevel 1 exit /b 1`r`)`r`n`"%EXTRACT%\RustWallpaper-Setup.exe`"`r`nrmdir /s /q `"%EXTRACT%`" 2>nul`r`n"
    [System.IO.File]::WriteAllText((Join-Path $IexpressStage "run-setup.cmd"), $CmdContent, [System.Text.Encoding]::ASCII)

    $SetupName = "RustWallpaper-$Version-Setup.exe"
    $SetupPath = Join-Path $DistDir $SetupName
    $SedLines = @(
        '[Version]'
        'Class=IEXPRESS'
        'SEDVersion=3'
        '[Options]'
        'PackagePurpose=InstallApp'
        'ShowInstallProgramWindow=1'
        'HideExtractAnimation=0'
        'UseLongFileName=1'
        'InsideCompressed=0'
        'CAB_FixedSize=0'
        'CAB_ResvCodeSigning=0'
        'RebootMode=N'
        'InstallPrompt='
        'DisplayLicense='
        'FinishMessage='
        "TargetName=$SetupPath"
        "FriendlyName=RustWallpaper v$Version Setup"
        'AppLaunched=cmd.exe /c run-setup.cmd'
        'PostInstallCmd=<None>'
        'AdminQuietInstCmd='
        'UserQuietInstCmd='
        'SourceFiles=SourceFiles'
        '[Strings]'
        'FILE0="package.zip"'
        'FILE1="run-setup.cmd"'
        '[SourceFiles]'
        "SourceFiles0=$IexpressStage\"
        '[SourceFiles0]'
        '%FILE0%='
        '%FILE1%='
    )
    $SedPath = Join-Path $IexpressStage "installer.sed"
    [System.IO.File]::WriteAllText($SedPath, ($SedLines -join "`r`n"), [System.Text.Encoding]::ASCII)
    $IexpressProc = Start-Process "C:\Windows\System32\iexpress.exe" -ArgumentList "/N", "/Q", $SedPath -Wait -PassThru
    if ($IexpressProc.ExitCode -ne 0) {
        throw "iexpress.exe failed with exit code $($IexpressProc.ExitCode)"
    }
    $SetupHash = (Get-FileHash -Path $SetupPath -Algorithm SHA256).Hash.ToLowerInvariant()
    "$SetupHash  $SetupName" | Set-Content -Path "$SetupPath.sha256" -Encoding ascii
} finally {
    Remove-Item -Recurse -Force $IexpressStage -ErrorAction SilentlyContinue
}

$Artifacts = Get-ChildItem -Path $DistDir -Filter "*.exe"
Write-Host "`nSuccessfully generated and validated release binaries in dist/:" -ForegroundColor Green
foreach ($item in $Artifacts) {
    $sizeMb = [math]::Round($item.Length / 1MB, 2)
    Write-Host "  - $($item.Name) ($sizeMb MB)" -ForegroundColor White
}

Write-Host "`nRelease package: $ZipPath" -ForegroundColor Cyan
Write-Host "SHA-256: $Checksum" -ForegroundColor Cyan
Write-Host "Standalone installer: $SetupPath" -ForegroundColor Cyan
Write-Host "SHA-256: $SetupHash" -ForegroundColor Cyan
