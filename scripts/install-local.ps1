$ErrorActionPreference = "Stop"

$repo = Split-Path -Parent $PSScriptRoot
$installDir = Join-Path $env:LOCALAPPDATA "Hover"
$targetExe = Join-Path $installDir "reflexdesk.exe"
$builtExe = Join-Path $repo "src-rust\target\release\reflexdesk.exe"

if (Test-Path "$env:USERPROFILE\.cargo\bin") {
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
}

Push-Location $repo
try {
    Write-Host "Building Hover frontend assets..." -ForegroundColor Cyan
    npm run build

    Write-Host "Building standalone Hover release binary..." -ForegroundColor Cyan
    cargo build --release --locked --manifest-path src-rust/Cargo.toml --features custom-protocol --bin reflexdesk

    Write-Host "Stopping running Hover instance (if any)..." -ForegroundColor Cyan
    Get-Process -Name "reflexdesk" -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 500

    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
    Copy-Item -Force $builtExe $targetExe
    Write-Host "Installed custom Hover to $targetExe" -ForegroundColor Green

    Start-Process -FilePath $targetExe
    Write-Host "Launched Hover!" -ForegroundColor Green
} finally {
    Pop-Location
}
