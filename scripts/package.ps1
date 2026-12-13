# Builds FCam's plugin package: target\package\fcam-<version>.zip with plugin.json and fcam.wasm.
# Needs the wasm32-unknown-unknown target and wasm-tools (path in $env:WASM_TOOLS, or on PATH).
# target\package\fcam also gets the icons, the panel layouts (plugin\layouts) and the host test cases
# (plugin\tests); the zip has no tests.
# -Test runs them afterwards with `solidcraft-cli plugin test --require-cases`
# (path in $env:SOLIDCRAFT_CLI, or on PATH).
# -Window (old name: -Fenster) also builds FCam-Window as target\package\fcam-window-<version>-windows-x64.exe, the
# second file of a release (an .exe, not a .zip: "Install from URL…" takes the only plugin zip).
# With $env:FCAM_ABLAGE set, non-test builds copy the zip and FCam-Window there.
# -Test always keeps artifacts local, even when FCAM_ABLAGE is inherited.
param([switch]$Test, [Alias('Fenster')][switch]$Window)
$ErrorActionPreference = 'Stop'
$copyToAblage = -not $Test -and -not [string]::IsNullOrWhiteSpace($env:FCAM_ABLAGE)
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
# $env:FCAM_ABLAGE: a folder that gets the plugin zip and fcam-window.exe after every package.
# Each is copied under a temporary name and renamed, so a sync client never sees half a file;
# Unblock-File drops a Zone.Identifier (downloaded mark), so Windows opens it without a prompt.
function Copy-ToAblage([string]$from, [string]$name) {
    if (-not (Test-Path $env:FCAM_ABLAGE)) { "ablage: $env:FCAM_ABLAGE does not exist"; exit 1 }
    $target = Join-Path $env:FCAM_ABLAGE $name
    Copy-Item $from "$target.part" -Force
    try {
        Move-Item "$target.part" $target -Force
    } catch {
        Remove-Item "$target.part" -ErrorAction SilentlyContinue
        "ablage: $target is in use, not replaced"; exit 1
    }
    Unblock-File $target
    "ablage: $target"
}
if ($copyToAblage) { Copy-ToAblage $zip "fcam-$version.zip" }
if ($Window -or $copyToAblage) {
    cargo build --release -p fcam-window
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $exe = "target\package\fcam-window-$version-windows-x64.exe"
    Copy-Item target\release\fcam-window.exe $exe -Force
    "window: $exe"
}
if ($copyToAblage) { Copy-ToAblage target\release\fcam-window.exe 'fcam-window.exe' }
if ($Test) {
    $cli = if ($env:SOLIDCRAFT_CLI) { $env:SOLIDCRAFT_CLI } else { 'solidcraft-cli' }
    & $cli plugin check $zip
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    & $cli plugin test $dir --require-cases
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    # The design-changed listener and the workspace hook get only 1,000,000 fuel in the app,
    # whatever the manifest asks for (FCam 0.49.7 needed 1.14 million and the panel failed after
    # every change). Their cases run again on a copy limited to 900,000: 10 % below the app's
    # budget, so a version that eats into the reserve fails here before it fails in the app
    # (FCam 0.52.1 needed 1.23 million on a user's design with 17 rows; `panel-listener-viele`
    # with 25 rows, about the most the listener shows, needs about 845,000).
    $listener = 'target\package\fcam-listener'
    robocopy $dir $listener /MIR /NFL /NDL /NJH /NJS /NP | Out-Null
    $global:LASTEXITCODE = 0
    Get-ChildItem "$listener\tests\*.json" | Where-Object { $_.BaseName -notin 'panel-listener', 'panel-listener-alt', 'panel-listener-viele', 'panel-workspace' } | Remove-Item
    $limited = Get-Content "$dir\plugin.json" -Raw -Encoding UTF8 | ConvertFrom-Json
    $limited.runtime.limits.fuel = 900000
    [System.IO.File]::WriteAllText((Join-Path (Get-Location) "$listener\plugin.json"), ($limited | ConvertTo-Json -Depth 100 -Compress))
    # Entries without a case there still run once with their defaults and may fail on the small
    # budget; only the four cases count.
    # SolidCraft 0.59 also names the failed cases on stderr (upstream #26996), which Windows
    # PowerShell turns into a terminating error under 'Stop'.
    $ErrorActionPreference = 'Continue'
    $report = & $cli plugin test $listener --json 2>$null | Out-String
    $ErrorActionPreference = 'Stop'
    $global:LASTEXITCODE = 0
    $cases = ($report.Substring(0, $report.LastIndexOf('}') + 1) | ConvertFrom-Json).cases |
        Where-Object { $_.name -in 'panel-listener', 'panel-listener-alt', 'panel-listener-viele', 'panel-workspace' }
    foreach ($case in $cases) {
        "listener budget (900,000 fuel): $($case.name) $($case.status)"
        if ($case.status -ne 'passed') { "  $($case.message)"; exit 1 }
    }
    if (@($cases).Count -ne 4) { "listener budget: expected 4 cases, got $(@($cases).Count)"; exit 1 }
}
