# FCam end-to-end host check

Run in PowerShell 7 on Windows. The script installs into a fresh process-local
LOCALAPPDATA profile, inspects the exact package identity, and invokes the real
SolidCraft CLI host. It never connects to the desktop app. Environment variables
are restored, and results are retained for review. An existing results folder is
refused. Scripts, JSON results, stderr, timing evidence and both NC files stay there.

```powershell
pwsh -NoProfile -File tests/e2e/run.ps1 `
  -CliPath C:/dev/solidcraft-cam-app/target/release/solidcraft-cli.exe `
  -PackagePath C:/dev/fcam-ops/target/package/fcam-0.5.0.zip `
  -TempFolder C:/temp/fcam-e2e-new-run
```

The defaults expect the native fcam-plugin library in target/debug/deps and Rust
1.99.1. The script reserves CAM-BUILD using the shared coordinate.py before linking
a tiny temporary native runner. A failed reservation stops the test; retry when the
owner releases it. It does not rebuild FCam or the host. Override NativeDeps and
Coordinator when necessary. Native artifacts must match the package's source revision;
the script compares output but cannot establish build provenance by itself.

To reuse a runner from an earlier matching run without compilation, pass
`-NativeRunner C:/path/to/earlier-results/native.exe`. The runner takes one fixture
JSON path and writes the native entry's JSON to stdout. Only reuse a trusted runner
built from the same FCam revision.

Assertions cover the dry run (no installation), isolated installation, name, entries,
LinuxCNC post, requested budgets, G43 H1/S12000/Z-5, readback, positive machining time,
invalid polygon refusal and byte-identical UTF-8 G-code. Every mismatch exits nonzero.
The host represents the typed invalid-input error as text on stderr. Fuel consumption
is recorded in contour.stderr.txt with --debug; contour.result.json contains host
command time, while timings.json measures process wall time. The plugin's seconds
field estimates machining time, not execution time.

## Known package failure at d86fb33

The original ZIP uses backslashes in its member names. The host refuses it with:

```text
error: step 1 (plugin.install): the .zip has an unsafe entry `fcam\fcam.wasm`: a backslash in the path
```

The default test correctly fails. For downstream diagnosis only, add
`-NormalizeZipForDiagnosis`. This creates a separate ZIP in the results folder,
changes member separators to forward slashes, and preserves payload bytes. Passing
this diagnostic run does not mean the original package is installable. Fix the package
producer to emit portable ZIP member paths and rerun without this switch.

The tested host at 914cbc864 does not accept install `approve` or `approval` fields;
its install schema predates that flow. FCam requests no host commands or permissions.
Execution still uses the exact hash returned by plugin.inspect. This script does not
raise host limits or change the manifest or entries.
