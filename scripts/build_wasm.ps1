$ErrorActionPreference = "Stop"
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $repoRoot "target" }
# A relative CARGO_TARGET_DIR must be anchored here so Join-Path below and cargo agree on the directory.
if (-not [System.IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) { $env:CARGO_TARGET_DIR = Join-Path $repoRoot $env:CARGO_TARGET_DIR }

Write-Host "[1/4] Building arch_wasm_boq for wasm32-unknown-unknown (release)..."
cargo build -p arch_wasm_boq --target wasm32-unknown-unknown --features wasm --release --jobs 2
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$wasmPath = Join-Path $env:CARGO_TARGET_DIR "wasm32-unknown-unknown\release\arch_wasm_boq.wasm"
$webOut   = Join-Path $repoRoot "dist\wasm"
$nodeOut  = Join-Path $env:CARGO_TARGET_DIR "wasm_parity_node"
New-Item -ItemType Directory -Force -Path $webOut, $nodeOut | Out-Null

Write-Host "[2/4] Generating zero-install browser ES bundle -> $webOut"
wasm-bindgen --target web --out-dir $webOut --out-name archos_boq $wasmPath
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[3/4] Generating Node.js parity harness bundle -> $nodeOut"
wasm-bindgen --target nodejs --out-dir $nodeOut --out-name archos_boq_node $wasmPath
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[4/4] Verifying 20/20 Native vs WASM SHA-256 bit-for-bit parity..."
cargo run -p arch_wasm_boq --example native_parity_dump -- $nodeOut
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
node (Join-Path $repoRoot "scripts\verify_wasm_parity.mjs") $nodeOut
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
