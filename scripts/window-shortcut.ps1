# Legt eine Verknüpfung „FCam-Window“ mit dem FCam-Symbol auf dem Desktop und im Startmenü an
# und entfernt dort eine alte „FCam-Fenster“-Verknüpfung (der Name bis FCam 0.60).
# Vorher bauen: cargo build --release -p fcam-window
# Das Symbol schreibt das Programm selbst (fcam-window --icon) neben die exe.
param([switch]$OhneStartmenue)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$exe = Join-Path $root 'target\release\fcam-window.exe'
if (-not (Test-Path $exe)) { throw "$exe fehlt: zuerst cargo build --release -p fcam-window" }
$ico = Join-Path $root 'target\release\fcam-window.ico'
& $exe --icon $ico
$deadline = (Get-Date).AddSeconds(10)
while (-not (Test-Path $ico) -and (Get-Date) -lt $deadline) { [System.Threading.Thread]::Sleep(100) }
if (-not (Test-Path $ico)) { throw "$ico wurde nicht geschrieben" }

$shell = New-Object -ComObject WScript.Shell
$ziele = @([Environment]::GetFolderPath('Desktop'))
if (-not $OhneStartmenue) { $ziele += [Environment]::GetFolderPath('Programs') }
foreach ($ordner in $ziele) {
    $alt = Join-Path $ordner 'FCam-Fenster.lnk'
    if (Test-Path $alt) { Remove-Item $alt; "entfernt: $alt" }
    $lnk = $shell.CreateShortcut((Join-Path $ordner 'FCam-Window.lnk'))
    $lnk.TargetPath = $exe
    $lnk.WorkingDirectory = Split-Path $exe
    $lnk.IconLocation = "$ico,0"
    $lnk.Description = 'FCam-Window: die FCam-Jobs neben SolidCraft'
    $lnk.Save()
    "Verknüpfung: $(Join-Path $ordner 'FCam-Window.lnk')"
}
