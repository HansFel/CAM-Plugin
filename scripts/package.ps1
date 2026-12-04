# Builds FCam's plugin package: target\package\fcam-<version>.zip with plugin.json and fcam.wasm.
# Needs the wasm32-unknown-unknown target and wasm-tools (path in $env:WASM_TOOLS, or on PATH).
# target\package\fcam also gets the icons, the panel layouts (plugin\layouts) and the host test cases
# (plugin\tests); the zip has no tests.
# -Test runs them afterwards with `solidcraft-cli plugin test --require-cases`
# (path in $env:SOLIDCRAFT_CLI, or on PATH).
# -Fenster also builds FCam-Fenster as target\package\fcam-fenster-<version>-windows-x64.exe, the
# second file of a release (an .exe, not a .zip: "Install from URL…" takes the only plugin zip).
param([switch]$Test, [switch]$Fenster)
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
# robocopy /MIR keeps the folder exactly like the source; exit codes below 8 are success.
foreach ($sub in 'icons', 'layouts', 'tests') {
    robocopy "plugin\$sub" "$dir\$sub" /MIR /NFL /NDL /NJH /NJS /NP | Out-Null
    if ($LASTEXITCODE -ge 8) { exit $LASTEXITCODE }
}
$global:LASTEXITCODE = 0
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
    # The panels' layouts (`"layout": {"file": "layouts/<panel>.json"}`, FCam 0.49.2).
    foreach ($layout in Get-ChildItem plugin\layouts -Filter *.json) {
        [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $layout.FullName, "fcam/layouts/$($layout.Name)", 'Optimal') | Out-Null
    }
} finally {
    $archive.Dispose()
}
"package: $zip"
if ($Fenster) {
    cargo build --release -p fcam-fenster
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $exe = "target\package\fcam-fenster-$version-windows-x64.exe"
    Copy-Item target\release\fcam-fenster.exe $exe -Force
    "fenster: $exe"
}
if ($Test) {
    $cli = if ($env:SOLIDCRAFT_CLI) { $env:SOLIDCRAFT_CLI } else { 'solidcraft-cli' }
    & $cli plugin check $zip
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $cli plugin test $dir --require-cases
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
