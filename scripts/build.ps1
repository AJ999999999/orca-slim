$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

Write-Host "[1/2] Building release Rust binaries (orca-daemon, orca-cli)..."
cargo build --release --manifest-path "$root\Cargo.toml" --bins
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[2/2] Building desktop bundle & portable Windows .exe..."
npm --prefix "$root\desktop" run pack:win
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$exe = "$root\desktop\release\Orca-Slim-0.1.0-portable.exe"
$mb = [math]::Round(((Get-Item $exe).Length / 1MB), 2)
Write-Host "DONE: $exe ($mb MB)"
