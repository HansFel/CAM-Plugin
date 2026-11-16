#requires -Version 7.0
[CmdletBinding()]
param(
    [string]$CliPath = 'C:/dev/solidcraft-cam-app/target/release/solidcraft-cli.exe',
    [string]$PackagePath = (Join-Path $PSScriptRoot ('../../target/package/fcam-' + (Get-Content -Raw (Join-Path $PSScriptRoot '../../plugin/plugin.json') | ConvertFrom-Json).version + '.zip')),
    [string]$TempFolder = (Join-Path ([IO.Path]::GetTempPath()) ('fcam-e2e-' + [guid]::NewGuid().ToString('N'))),
    [string]$NativeDeps = (Join-Path $PSScriptRoot '../../target/debug/deps'),
    [string]$NativeRunner = '',
    [string]$Coordinator = 'C:/dev/solidcraft/plan/cam-coordination/coordinate.py',
    [switch]$NormalizeZipForDiagnosis
)
$ErrorActionPreference = 'Stop'
$utf8 = [Text.UTF8Encoding]::new($false)
function Write-Utf8($Path, $Text) { [IO.File]::WriteAllText($Path, $Text, $utf8) }
function Assert($Condition, $Message) { if (-not $Condition) { throw $Message } }
$savedEnv = @{}
$timings = [ordered]@{}
$buildHeld = $false
$tempCreated = $false
$agent = 'fcam-e2e-script-' + [guid]::NewGuid().ToString('N')
try {
    $CliPath = (Resolve-Path -LiteralPath $CliPath).Path
    $PackagePath = (Resolve-Path -LiteralPath $PackagePath).Path
    $TempFolder = [IO.Path]::GetFullPath($TempFolder)
    Assert (-not (Test-Path -LiteralPath $TempFolder)) 'TempFolder must not exist; use a new isolated folder.'
    New-Item -ItemType Directory -Path $TempFolder | Out-Null
    $tempCreated = $true
    Write-Host "Results: $TempFolder"
    foreach ($key in @('LOCALAPPDATA', 'APPDATA', 'SOLIDCRAFT_RECOVERY_DIR', 'SOLIDCRAFT_CRASH_DIR')) {
        $savedEnv[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
        $value = Join-Path $TempFolder $key
        New-Item -ItemType Directory -Path $value | Out-Null
        [Environment]::SetEnvironmentVariable($key, $value, 'Process')
    }
    Assert ($IsWindows) 'This isolation harness currently supports Windows only.'
    function Invoke-HostStep($Name, $Command, $Params, [switch]$ExpectError) {
        $script = Join-Path $TempFolder "$Name.script.json"
        $output = Join-Path $TempFolder "$Name.result.json"
        Write-Utf8 $script (ConvertTo-Json -Depth 30 -InputObject @(@{command=$Command; params=$Params}))
        $timer = [Diagnostics.Stopwatch]::StartNew()
        & $CliPath --debug run $script --results --timings --json-out $output 1> "$TempFolder/$Name.stdout.txt" 2> "$TempFolder/$Name.stderr.txt"
        $code = $LASTEXITCODE
        $timer.Stop()
        $timings[$Name] = @{exit_code=$code; wall_ms=$timer.Elapsed.TotalMilliseconds}
        $errorText = [IO.File]::ReadAllText("$TempFolder/$Name.stderr.txt")
        if ($ExpectError) {
            Assert ($code -ne 0) "$Name unexpectedly succeeded"
            return $errorText
        }
        Assert ($code -eq 0) "$Name failed (exit $code): $errorText"
        $data = Get-Content -Raw -LiteralPath $output | ConvertFrom-Json
        if ($null -ne $data.results) { return $data.results[0] }
        return $data[0]
    }
    if ($NormalizeZipForDiagnosis) {
        # Diagnostic only: preserve every payload byte, change ZIP entry separators.
        $normalized = Join-Path $TempFolder 'normalized.zip'
        $inputZip = [IO.Compression.ZipFile]::OpenRead($PackagePath)
        $outputZip = [IO.Compression.ZipFile]::Open($normalized, [IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($entry in $inputZip.Entries) {
                $copy = $outputZip.CreateEntry($entry.FullName.Replace('\', '/'))
                $src = $entry.Open(); $dst = $copy.Open()
                try { $src.CopyTo($dst) } finally { $src.Dispose(); $dst.Dispose() }
            }
        } finally { $inputZip.Dispose(); $outputZip.Dispose() }
        $PackagePath = $normalized
    }
    $dry = Invoke-HostStep 'dry-run' 'plugin.install' @{path=$PackagePath; dry_run=$true}
    $expectedFolder = Join-Path $env:LOCALAPPDATA 'SolidCraft/plugins/fcam'
    Assert ([IO.Path]::GetFullPath($dry.folder) -eq [IO.Path]::GetFullPath($expectedFolder)) 'Host did not select the isolated plugins folder.'
    Assert (-not $dry.installed) 'Dry run reported an installation.'
    Assert (-not (Test-Path -LiteralPath $expectedFolder)) 'Dry run wrote the plugin folder.'
    $installed = Invoke-HostStep 'install' 'plugin.install' @{path=$PackagePath}
    Assert ($installed.installed -and $installed.id -eq 'fcam') 'FCam was not installed.'
    $inspection = Invoke-HostStep 'inspect' 'plugin.inspect' @{path=$expectedFolder}
    Assert ($inspection.within_host_limits) 'Manifest limits exceed host ceilings.'
    $limits = $inspection.manifest.runtime.limits
    Assert ($limits.fuel -eq 20000000000 -and $limits.memory_mib -eq 128 -and $limits.deadline_ms -eq 30000) 'Unexpected manifest budgets.'
    $common = @{path=$expectedFolder; approval=$inspection.approval}
    $about = Invoke-HostStep 'about' 'plugin.run' ($common + @{entry='about'; params=@{}})
    Assert ($about.result.name -eq 'FCam') 'Wrong plugin name.'
    $manifestEntries = @($inspection.manifest.runtime.entries | ForEach-Object { $_.name })
    Assert ((@($about.result.entries) -join ',') -eq ($manifestEntries -join ',')) "about lists other entries than the manifest: $($about.result.entries -join ', ')"
    Assert ('linuxcnc' -in $about.result.posts) 'Missing the LinuxCNC post.'
    $fixture = @{kind='contour'; length=40; width=30; depth=5; stepdown=2.5; tool_number=1; tool_diameter=6; flute_length=20; feed=600; spindle_rpm=12000}
    $fixturePath = Join-Path $TempFolder 'fixture.json'
    Write-Utf8 $fixturePath ($fixture | ConvertTo-Json -Depth 10)
    $contour = Invoke-HostStep 'rect' 'plugin.run' ($common + @{entry='rect';params=$fixture})
    $result = $contour.result
    $gcode = @($result.gcode) -join "`n"
    foreach ($word in @('G43 H1','S12000','Z-5')) { Assert ($gcode.Contains($word)) "Missing G-code word: $word" }
    Assert ($result.readback.within -eq $true -and $result.seconds -gt 0) 'Readback or estimated machining time failed.'
    Write-Utf8 "$TempFolder/host.nc" $gcode
    $bad = $fixture.Clone(); $bad.length = -40
    $badError = Invoke-HostStep 'bad-input' 'plugin.run' ($common + @{entry='rect';params=$bad}) -ExpectError
    Assert ($badError -match 'plugin: invalid input length:' -and $badError -match 'above 0 mm' -and $badError -notmatch 'trap') 'Bad input did not return the expected field refusal.'
    # The host runs only the entries its manifest names; the functions they build on are not reachable.
    $hidden = Invoke-HostStep 'hidden-entry' 'plugin.run' ($common + @{entry='contour';params=@{}}) -ExpectError
    Assert ($hidden -match 'unknown entry') 'A function outside the manifest ran in the host.'
    # Link the real native entry against the existing build, never recreate CAM logic.
    if (-not $NativeRunner) {
    $rlib = Join-Path $NativeDeps 'libfcam_plugin.rlib'
    Assert (Test-Path -LiteralPath $rlib) "Build fcam-plugin natively first; missing $rlib"
    Assert (Test-Path -LiteralPath $Coordinator) 'Shared build coordinator is required before rustc.'
    $nativeCheckout = (& git -C $NativeDeps rev-parse --show-toplevel).Trim()
    Assert ($LASTEXITCODE -eq 0) 'NativeDeps must belong to the FCam checkout.'
    & python $Coordinator claim --task CAM-BUILD --agent $agent --checkout $nativeCheckout --files plan/cam-coordination/resources/heavy-build
    Assert ($LASTEXITCODE -eq 0) 'CAM-BUILD reservation failed; inspect coordinator output and retry when available.'
    $buildHeld = $true
    Write-Utf8 "$TempFolder/native.rs" @'
use std::{error::Error, io::Write};
fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args().nth(1).ok_or("missing fixture")?;
    let input = std::fs::read_to_string(path)?;
    let result = fcam_plugin::execute("rect", &input)
        .map_err(|e| format!("{}: {}", e.field, e.reason))?;
    std::io::stdout().write_all(result.as_bytes())?;
    Ok(())
}
'@
    & rustc +1.99.1 --edition=2024 --extern "fcam_plugin=$rlib" -L "dependency=$NativeDeps" "$TempFolder/native.rs" -o "$TempFolder/native.exe" 2> "$TempFolder/rustc.stderr.txt"
    $compileExit = $LASTEXITCODE
    & python $Coordinator release --task CAM-BUILD --agent $agent --outcome handoff --summary "Native E2E runner rustc exit $compileExit"
    Assert ($LASTEXITCODE -eq 0) 'Could not release CAM-BUILD.'
    $buildHeld = $false
    Assert ($compileExit -eq 0) 'Native runner compile failed; see rustc.stderr.txt.'
    $NativeRunner = "$TempFolder/native.exe"
    }
    $NativeRunner = (Resolve-Path -LiteralPath $NativeRunner).Path
    & $NativeRunner $fixturePath > "$TempFolder/native.json"
    Assert ($LASTEXITCODE -eq 0) 'Native rect failed.'
    $native = Get-Content -Raw "$TempFolder/native.json" | ConvertFrom-Json
    Write-Utf8 "$TempFolder/native.nc" (@($native.gcode) -join "`n")
    $hostBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes("$TempFolder/host.nc"))
    $nativeBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes("$TempFolder/native.nc"))
    Assert ($hostBytes -ceq $nativeBytes) 'Native and Wasm G-code differ byte for byte.'
    Write-Host "PASS: about, rect, invalid length, hidden entry refused, host budgets, native G-code parity. Diagnostic ZIP: $NormalizeZipForDiagnosis"
} catch {
    Write-Error -ErrorAction Continue $_
    exit 1
} finally {
    try {
        if ($buildHeld) { & python $Coordinator release --task CAM-BUILD --agent $agent --outcome handoff --summary 'Native runner interrupted or failed' }
        if ($tempCreated) { Write-Utf8 "$TempFolder/timings.json" ($timings | ConvertTo-Json -Depth 10) }
    } finally {
        foreach ($key in $savedEnv.Keys) { [Environment]::SetEnvironmentVariable($key, $savedEnv[$key], 'Process') }
    }
}
