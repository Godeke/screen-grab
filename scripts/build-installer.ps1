<#
.SYNOPSIS
    Builds the ScreenGrab release binary, portable ZIP, and Inno Setup Windows installer into .\dist\
#>
[CmdletBinding()]
param(
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
Push-Location $RepoRoot

try {
    if (-not $Version) {
        $cargoToml = Get-Content "Cargo.toml" -Raw
        if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
        } else {
            throw "Could not parse version from Cargo.toml"
        }
    }

    Write-Host "Building ScreenGrab v$Version (release)..." -ForegroundColor Cyan
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }

    $DistDir = Join-Path $RepoRoot "dist"
    New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

    # 1. Build Portable ZIP
    $PortableZip = Join-Path $DistDir "ScreenGrab-Portable-$Version-x64.zip"
    if (Test-Path $PortableZip) { Remove-Item $PortableZip -Force }
    Compress-Archive -Path @(
        "target\release\screen-grab.exe",
        "LICENSE",
        "README.md"
    ) -DestinationPath $PortableZip -CompressionLevel Optimal
    Write-Host "Created portable package: $PortableZip" -ForegroundColor Green

    # 2. Build Inno Setup Installer (if ISCC.exe is available)
    $IsccCandidates = @(
        (Get-Command "iscc" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    ) | Where-Object { $_ -and (Test-Path $_) }

    $Iscc = $IsccCandidates | Select-Object -First 1
    if ($Iscc) {
        Write-Host "Compiling Windows installer via $Iscc..." -ForegroundColor Cyan
        & $Iscc "/DAppVersion=$Version" "installer\ScreenGrab.iss"
        if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }
        Write-Host "Created installer in $DistDir" -ForegroundColor Green
    } else {
        Write-Warning "Inno Setup 6 (ISCC.exe) not found locally. Install via 'winget install JRSoftware.InnoSetup' or push a git tag (v$Version) to let GitHub Actions build the installer automatically."
    }
}
finally {
    Pop-Location
}
