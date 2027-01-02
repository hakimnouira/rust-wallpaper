# Signs a release installer on a trusted machine. Never put the secret key in CI.
#
# One-time setup:  minisign -G -p rustwallpaper.pub -s rustwallpaper.key
#   then set the repository variable UPDATE_PUBLIC_KEY to the second line of rustwallpaper.pub.
#
# Per release:     download the Setup.exe from the draft release, run
#   .\scripts\sign-release.ps1 -Installer .\RustWallpaper-2.2.0-Setup.exe -Version 2.2.0 -SecretKey .\rustwallpaper.key
#   upload the .minisig file to the draft, then publish it.
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$SecretKey
)
$ErrorActionPreference = "Stop"
minisign -S -s $SecretKey -m $Installer -t "rustwallpaper $Version"
if ($LASTEXITCODE -ne 0) { throw "Signing failed" }
