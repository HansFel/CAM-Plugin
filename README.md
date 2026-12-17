# FCam

2.5D CAM for [SolidCraft](https://github.com/tangency-labs/solidcraft): contours, pockets,
facing, slots, drilling and tapping, helix and thread milling, chamfers and engraving, plasma
cutting, holding tabs and lead-ins. You pick the geometry in the open design; FCam writes the NC
program for your control and reads it back against the toolpaths it was written from.

FCam is an independent project, **not part of SolidCraft and not affiliated with or endorsed by
its maintainers**. Please report FCam problems here, not to SolidCraft.

> [!WARNING]
> **FCam is a preview (version 0.x), not a finished product.** It is published so that people
> can try it and give feedback. Expect the following:
>
> - **Generated G-code moves a real machine.** FCam checks a lot, but it does not know your
>   clamps, vices or tool holders: it checks no collision with them. Not every post has been run
>   on a real control. Treat every program as untested until you have checked it as
>   [`SAFETY.md`](SAFETY.md) says.
> - **Things change between versions:** dialogs, fields, results and the way jobs are stored in
>   the design. A design whose jobs a newer FCam changed may not open with an older one. Keep
>   backups of your designs and your machine and tool lists.
> - **SolidCraft changes fast**, and FCam follows its plugin interface. A new SolidCraft release
>   may need a new FCam.
> - **The user interface is German for now.** FCam-Window speaks German and English; English
>   for the plugin's dialogs and panels is planned.
> - **Windows is the tested platform.** The release files are built for Windows x64.
> - **No support promise.** Issues and feedback are welcome; answers come when there is time.
>
> FCam is provided "as is", without warranty: see [`DISCLAIMER.md`](DISCLAIMER.md).

## What you get

FCam comes in two parts:

| Part | What it is | Needed? |
|---|---|---|
| **FCam plugin** (`fcam-<version>.zip`) | Runs inside SolidCraft. Adds the commands (Aufspannung, Werkzeug, Maschine, Bohren aus Modell, Aus Skizze, Planfräsen, …), the workspace **Fertigung** with its own ribbon, and the docked panels *FCam* (jobs), *FCam Werkzeuge*, *FCam Maschinen* and *FCam Hilfe*. Stores the jobs in the design. | yes |
| **FCam-Window** (`fcam-window-<version>-windows-x64.exe`) | A separate window beside SolidCraft, see below. | optional, recommended |

### What FCam-Window is

FCam-Window is a small desktop program that runs **next to** SolidCraft and
works on the same jobs. SolidCraft can show FCam paths as saved 3D sketches; the plugin interface
does not yet offer transient CAM overlays. FCam-Window adds the detailed viewer and file dialogs:

- **Toolpaths and simulation:** the toolpaths of a setup in 2D and 3D, with direction arrows and
  rapids, and a material-removal simulation (a height field) of what is left of the stock.
- **The program:** the G-code of a setup to read, and **"Programm schreiben"** with a save
  dialog or straight into a machine's program folder anywhere on your computer or network
  (the plugin itself may only write into the folder you granted it).
- **The jobs as a tree** with buttons for the usual changes (change, skip, move, remove, make a
  setup current), the tool library in its own window, machines and tool sets. Each button opens
  SolidCraft's own form or runs an ordinary FCam command, so every change is one undo step in
  SolidCraft.

It has no own data: it reads everything from the running SolidCraft and refreshes after every
change, wherever it was made. It talks only to the SolidCraft on the same computer, over
SolidCraft's local control channel (the same one AI agents use), and sends nothing over the
network. Each FCam-Window belongs to the plugin of the same version (major and minor number);
its window says when the installed plugin does not fit.

## Requirements

- SolidCraft **0.65.0 or later**, desktop version. Package tests use CLI 0.67.0.
- Windows 10 or 11, x64, for the release files. Building from source works where SolidCraft and
  Rust do, but only Windows is tested.

## Installation

### 1. Install the plugin

**From GitHub (recommended, gets updates):**

1. In SolidCraft open **Preferences › Plugins** and choose **Install from URL…**.
2. Paste `https://github.com/HansFel/CAM-Plugin` and choose `fcam-<version>.zip` from the latest
   release.
3. SolidCraft shows what FCam asks for: its command groups and **one folder, `cam`, with read
   and write access**. Choose the folder where FCam may keep your tool library, machine list and
   the programs it writes (for example `Documents\FCam`). FCam cannot read or write anywhere
   else.
4. Click **Install**.

**From a downloaded file:** download `fcam-<version>.zip` from the
[releases](https://github.com/HansFel/CAM-Plugin/releases), then **Preferences › Plugins ›
Install plugin…**, pick the zip and continue with step 3. Do not unpack the zip.

To update, install the newer zip the same way (or let SolidCraft's plugin updates do it when you
installed from GitHub). Your `cam` folder is kept.

### 2. Install FCam-Window (optional)

1. Download `fcam-window-<version>-windows-x64.exe` from the same release as the plugin and put
   it in a folder of its own, for example `C:\Programme\FCam` or `Documents\FCam`.
   Windows SmartScreen may warn because the file is not signed: choose *More info › Run anyway*
   only if you downloaded it from this repository's releases.
2. In SolidCraft, turn on **Preferences › Assistant › "Let AI agents connect"** (on by default).
   FCam-Window uses this local connection.
3. Start SolidCraft, open a part, then start FCam-Window. Its status line says
   "connected to SolidCraft". With no SolidCraft running, **Start SolidCraft** in the window's
   top bar starts it, **Open design …** starts it with a `.sc` design, and **…** chooses which
   `solidcraft.exe`, if the window does not find it.

You can pin the exe to the taskbar or the Start menu. The window's language follows SolidCraft
(German or English) and can be changed in the window.

### 3. First steps

1. Switch to the workspace **Fertigung** (it opens the FCam panels on the right).
2. **Maschine** (optional): describe your machine, its travel, control and program folder.
3. **Aufspannung**: makes the job, with the part's position, the work zero, the stock and the
   control.
4. **Werkzeug**: add the tools, or take them from your library or the machine's tool set.
5. Add operations from the ribbon tabs **Bohren** and **Fräsen**, picking geometry in the model.
6. In the **FCam** panel select a setup or operation and click **Preview sketch**. This creates
   or updates a saved snapshot of the planned tool-centre paths in SolidCraft. In the ribbon's
   **Paths** form, choose **Remove preview sketch** to clear recorded previews. Use FCam-Window
   for colored paths, rapids and simulation.
7. With the intended setup or operation selected, **Write program…** opens the normal output
   form for that setup. Check its machine/control and destination, then write the program and
   setup sheet. Check the program as
   [`SAFETY.md`](SAFETY.md) says before it runs on the machine.

**FCam Hilfe** (ribbon tab *Ausgabe*, or the plugin menu) explains every command, field and
action in the app.

See [Preview and output workflow](docs/guide/preview-and-output.md) for the selection rules,
snapshot status, safe refresh and a repeatable example.

| View | What it shows | Lifetime and limits |
| --- | --- | --- |
| SolidCraft **Preview sketch** | Planned tool-centre paths on the model, with optional rapids | A saved sketch and undo step; recreate after changing inputs; 20,000-point limit |
| FCam-Window toolpaths | 2D/3D paths, model, arrows, rapid/operation visibility | Reloads from the running design; sampled display data, not an NC backplot |
| FCam-Window simulation | Height-field stock removal and its warnings | Approximate stock model; no holder or fixture collision check |
| FCam-Window program | Posted NC text and its read-back result | A snapshot with source status; machine output recalculates and checks current inputs |

The jobs panel targets a selected setup or operation without making that setup current. A job
row uses its current setup; a tool row or no selection asks for a job, setup or operation.
Operation output always writes the entire owning setup, including its other active operations.
Old program snapshots remain available through **Save snapshot as …**, clearly separated from
current machine output. Assign a machine to the setup/job before writing into its program folder.

## Auf Deutsch: Kurzfassung

> **FCam ist eine Vorstufe (Version 0.x), kein fertiges Produkt.** Es ist veröffentlicht, damit
> man es ausprobieren und Rückmeldung geben kann. Der erzeugte G-Code bewegt eine echte
> Maschine; FCam prüft keine Kollision mit Spannmitteln und Werkzeughaltern, und nicht jede
> Steuerung wurde an einer echten Maschine erprobt. Jedes Programm gilt als ungeprüft, bis du es
> nach [`SAFETY.md`](SAFETY.md) geprüft hast. Dialoge, Felder und die Art, wie Jobs im Design
> gespeichert sind, können sich von Version zu Version ändern: Sichere deine Designs. Keine
> Gewährleistung, kein Support-Versprechen. FCam gehört nicht zu SolidCraft.

**Plugin installieren:** In SolidCraft *Einstellungen › Plugins › Install from URL…*,
`https://github.com/HansFel/CAM-Plugin` einfügen, `fcam-<version>.zip` wählen. Beim Installieren
einen Ordner für `cam` wählen (Lesen und Schreiben): Dort liegen Werkzeugbibliothek,
Maschinenliste und geschriebene Programme. Oder die Zip von den Releases laden und mit *Install
plugin…* installieren (nicht entpacken). Mindestens SolidCraft 0.65.

**FCam-Window** ist ein eigenes Fenster neben SolidCraft. Es zeigt Werkzeugbahnen in 2D und 3D,
die Abtragssimulation und den G-Code, schreibt Programme auch direkt in den Programmordner einer
Maschine (überall auf dem PC oder im Netz) und zeigt die Jobs als Baum mit Knöpfen für die
üblichen Änderungen. Es hat keine eigenen Daten, sondern arbeitet über die lokale
Steuerverbindung von SolidCraft mit der laufenden App und sendet nichts ins Netz.
**Installieren:** `fcam-window-<version>-windows-x64.exe` aus demselben Release in einen eigenen
Ordner legen; SmartScreen warnt, weil die Datei nicht signiert ist. In SolidCraft
*Einstellungen › Assistent › „Let AI agents connect“* einschalten (Standard), SolidCraft mit
einem Teil öffnen, dann FCam-Window starten (oder zuerst FCam-Window: **SolidCraft starten**
oben im Fenster startet SolidCraft, **Konstruktion öffnen …** startet es mit einer `.sc`-Datei,
**…** daneben wählt die `solidcraft.exe`). FCam-Window und Plugin müssen dieselbe Version (erste
zwei Zahlen) haben.

**Erste Schritte:** Arbeitsumgebung *Fertigung* → *Maschine* (optional) → *Aufspannung* →
*Werkzeug* → Bearbeitungen aus *Bohren* und *Fräsen* → *Preview sketch* → *Job › Programm
schreiben* → Programm nach `SAFETY.md` prüfen. *FCam Hilfe* erklärt alle Befehle.

## Building from source

Needs Rust (see `rust-toolchain.toml`), the `wasm32-unknown-unknown` target and
[`wasm-tools`](https://github.com/bytecodealliance/wasm-tools).

```powershell
.\scripts\package.ps1            # target\package\fcam-<version>.zip
.\scripts\package.ps1 -Window    # also target\package\fcam-window-<version>-windows-x64.exe
$env:SOLIDCRAFT_CLI = 'C:\path\to\solidcraft-cli.exe'
.\scripts\package.ps1 -Test      # plugin check and the host test cases with SolidCraft's CLI
cargo test --workspace
```

`-Test` always keeps artifacts under `target/package`, including with `-Window`. It ignores
`FCAM_ABLAGE` for copying and does not change that environment variable. Non-test packaging
retains the configured automatic copy behavior.

`scripts\window-shortcut.ps1` puts a shortcut to a self-built FCam-Window on the desktop
and in the Start menu.

| Crate | What it is |
|---|---|
| `fcam-geom` | 2D profile, arc-fitting and vector helpers on solidcore's record types, no kernel |
| `fcam-core` | tools, toolpaths, posts, G-code read-back, height-field simulation |
| `fcam-plugin` | the `craft:plugin@0.2.0` command plugin (entries, dialogs, panels, storage in the design) |
| `fcam-window` | FCam-Window, over SolidCraft's control channel |

What changed in each version, and how FCam uses SolidCraft's plugin interface:
[`docs/HISTORY.md`](docs/HISTORY.md). Where the project is going: [`GOALS.md`](GOALS.md).
Contributing: [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Licence

MIT OR Apache-2.0, at your choice ([`LICENSE-MIT`](LICENSE-MIT),
[`LICENSE-APACHE`](LICENSE-APACHE)). Third-party code and fonts: [`NOTICE.md`](NOTICE.md).
Safety: [`SAFETY.md`](SAFETY.md). Disclaimer and privacy: [`DISCLAIMER.md`](DISCLAIMER.md).
Imprint: [`IMPRINT.md`](IMPRINT.md).
