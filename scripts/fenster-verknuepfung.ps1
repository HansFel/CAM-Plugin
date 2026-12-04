# Legt eine Verknüpfung „FCam-Fenster“ mit dem FCam-Symbol auf dem Desktop und im Startmenü an.
# Vorher bauen: cargo build --release -p fcam-fenster
# Das Symbol schreibt das Programm selbst (fcam-fenster --icon) neben die exe.
param([switch]$OhneStartmenue)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$exe = Join-Path $root 'target\release\fcam-fenster.exe'
if (-not (Test-Path $exe)) { throw "$exe fehlt: zuerst cargo build --release -p fcam-fenster" }
$ico = Join-Path $root 'target\release\fcam-fenster.ico'
& $exe --icon $ico
$deadline = (Get-Date).AddSeconds(10)
while (-not (Test-Path $ico) -and (Get-Date) -lt $deadline) { [System.Threading.Thread]::Sleep(100) }
if (-not (Test-Path $ico)) { throw "$ico wurde nicht geschrieben" }

$shell = New-Object -ComObject WScript.Shell
$ziele = @([Environment]::GetFolderPath('Desktop'))
if (-not $OhneStartmenue) { $ziele += [Environment]::GetFolderPath('Programs') }
foreach ($ordner in $ziele) {
    $lnk = $shell.CreateShortcut((Join-Path $ordner 'FCam-Fenster.lnk'))
    $lnk.TargetPath = $exe
    $lnk.WorkingDirectory = Split-Path $exe
    $lnk.IconLocation = "$ico,0"
    $lnk.Description = 'FCam-Fenster: die FCam-Jobs neben SolidCraft'
    $lnk.Save()
    "Verknüpfung: $(Join-Path $ordner 'FCam-Fenster.lnk')"
}
