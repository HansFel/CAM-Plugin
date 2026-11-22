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
$version = (Get-Content plugin\plugin.json -Raw | ConvertFrom-Json).version
$zip = "target\package\fcam-$version.zip"
if (Test-Path $zip) { Remove-Item $zip }
# Not Compress-Archive: Windows PowerShell 5.1 writes `fcam\fcam.wasm`, and SolidCraft refuses
# zip entries with a backslash. The entries are named here, with forward slashes.
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$archive = [System.IO.Compression.ZipFile]::Open((Join-Path (Get-Location) $zip), 'Create')
try {
    foreach ($name in 'plugin.json', 'fcam.wasm') {
        $file = Join-Path (Get-Location) "$dir\$name"
        [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file, "fcam/$name", 'Optimal') | Out-Null
    }
    # The commands' icons (`x-solidcraft-icon` in plugin.json), as fcam/icons/<name>.svg.
    foreach ($icon in Get-ChildItem plugin\icons -Filter *.svg) {
        [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $icon.FullName, "fcam/icons/$($icon.Name)", 'Optimal') | Out-Null
    }
} finally {
    $archive.Dispose()
}
"package: $zip"
