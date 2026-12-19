<#
.SYNOPSIS
    Builds NavTune (Rust Native) for Windows: runs tests, builds release NavTune.exe,
    packages portable .zip, and builds the Inno Setup installer.
#>
param(
    [switch]$SkipTests,
    [switch]$NoInstaller
)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

function Find-Tool([string[]]$candidates) {
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path $candidate)) { return (Resolve-Path $candidate).Path }
    }
    return $null
}

$cargo = (Get-Command cargo -ErrorAction SilentlyContinue)?.Source
if (-not $cargo) { throw 'Rust/Cargo not found. Install from https://rustup.rs' }

$toml = Get-Content "$root\Cargo.toml" -Raw
$version = if ($toml -match 'version\s*=\s*"([^"]+)"') { $Matches[1] } else { '1.4.0' }
$name = "NavTune-$version-win-x64"
$dist = Join-Path $root 'dist'
$out = Join-Path $dist $name
Write-Host "NavTune $version (Rust Native) for win-x64" -ForegroundColor Cyan

Push-Location $root
try {
    if (-not $SkipTests) {
        & $cargo test --release --workspace
        if ($LASTEXITCODE -ne 0) { throw 'Tests failed' }
    }

    & $cargo build --release --bin NavTune
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
}
finally {
    Pop-Location
}

$builtExe = Join-Path $root 'target\release\NavTune.exe'
if (-not (Test-Path $builtExe)) { throw "Expected binary not found at $builtExe" }

if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory -Path $out -Force | Out-Null
Copy-Item $builtExe (Join-Path $out 'NavTune.exe')
Copy-Item "$root\..\windows\README.md" "$out\README.md"
Copy-Item "$root\..\windows\THIRD-PARTY-NOTICES.txt" "$out\THIRD-PARTY-NOTICES.txt"

$zip = Join-Path $dist "$name.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path "$out\*" -DestinationPath $zip
Write-Host "Portable: $zip ($([math]::Round((Get-Item $zip).Length / 1MB, 2)) MB)" -ForegroundColor Green

if (-not $NoInstaller) {
    $iscc = Find-Tool @($env:ISCC, "$root\..\..\.tools\innosetup\pkg\tools\ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe")
    if (-not $iscc) {
        Write-Warning 'Inno Setup 6 (ISCC.exe) not found: skipping installer.'
    }
    else {
        & $iscc /Qp "/DAppVersion=$version" "/DSourceExe=$out\NavTune.exe" "/DOutputDir=$dist" "$root\..\windows\installer\NavTune.iss"
        if ($LASTEXITCODE -ne 0) { throw 'Installer build failed' }
        $setupExe = Join-Path $dist "NavTune-Setup-$version.exe"
        Write-Host "Installer: $setupExe ($([math]::Round((Get-Item $setupExe).Length / 1MB, 2)) MB)" -ForegroundColor Green
    }
}
