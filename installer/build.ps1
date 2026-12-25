# Builds the MSI from a release build (`cargo build --release` first). Needs WiX 6.0.2 and its UI
# extension on the PATH:
#   dotnet tool install --global wix --version 6.0.2
#   wix extension add --global WixToolset.UI.wixext/6.0.2
#   installer/build.ps1 -BinDir <folder with tinycorder.exe, LICENSE, THIRD-PARTY-LICENSES.html> -Out tinycorder.msi
param(
    [Parameter(Mandatory)] [string] $BinDir,
    [Parameter(Mandatory)] [string] $Out,
    # Defaults to the version in Cargo.toml.
    [string] $Version
)
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
if (-not $Version) {
    $Version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
}
# build.rs writes the icon it embeds in the executable next to its other outputs: in
# build\tinycorder\<hash>\out since Rust 1.100, in build\tinycorder-<hash>\out before.
$icon = @('tinycorder\*\out\icon.ico', 'tinycorder-*\out\icon.ico') |
    ForEach-Object { Get-ChildItem (Join-Path $root "target\release\build\$_") -ErrorAction SilentlyContinue } |
    Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $icon) { throw 'icon.ico not found: run cargo build --release first' }
# build.rs draws the installer's pictures next to it.
$pictures = $icon.DirectoryName

wix build (Join-Path $PSScriptRoot 'tinycorder.wxs') -arch x64 -ext WixToolset.UI.wixext `
    -d "Version=$Version" -d "BinDir=$BinDir" -d "Icon=$($icon.FullName)" `
    -d "DialogBmp=$pictures\installer-dialog.bmp" -d "BannerBmp=$pictures\installer-banner.bmp" -pdbtype none -o $Out
if ($LASTEXITCODE) { throw "wix build failed with exit code $LASTEXITCODE" }
