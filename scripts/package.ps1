# Builds FCam's plugin package: target\package\fcam-<version>.zip with plugin.json and fcam.wasm.
# Needs the wasm32-unknown-unknown target and wasm-tools (path in $env:WASM_TOOLS, or on PATH).
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$wt = if ($env:WASM_TOOLS) { $env:WASM_TOOLS } else { 'wasm-tools' }
cargo build --release --target wasm32-unknown-unknown -p fcam-plugin
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$dir = 'target\package\fcam'
New-Item -ItemType Directory -Force $dir | Out-Null
& $wt component new target\wasm32-unknown-unknown\release\fcam_plugin.wasm -o "$dir\fcam.wasm"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Copy-Item plugin\plugin.json "$dir\plugin.json"
if (Test-Path "$dir\icons") { Remove-Item -Recurse -Force "$dir\icons" }
Copy-Item -Recurse plugin\icons "$dir\icons"
if (Test-Path "$dir\tests") { Remove-Item -Recurse -Force "$dir\tests" }
$version = (Get-Content plugin\plugin.json -Raw | ConvertFrom-Json).version
$zip = "target\package\fcam-$version.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $dir -DestinationPath $zip
# The host test cases go into the folder only after zipping, so the zip users install has none:
# solidcraft-cli plugin test target\package\fcam
Copy-Item -Recurse plugin\tests "$dir\tests"
"package: $zip"
"tests:   solidcraft-cli plugin test $dir"
