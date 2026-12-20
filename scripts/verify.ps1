$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

Write-Host "[1/4] Deterministic guardrails (boundaries, bot MD cap, URL-only suppressions)..."
node "$root\scripts\guardrails.mjs" @args
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[2/4] Review pack generator tests..."
node --test "$root\scripts\review-packs\test_packs.mjs"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[3/4] Desktop typecheck, build & security tests..."
npm --prefix "$root\desktop" run build
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
node --test "$root\desktop\test\*.test.mjs"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[4/4] Rust workspace tests..."
cargo test --manifest-path "$root\Cargo.toml" --workspace
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "VERIFY OK"
