# FCam development history

Notes per FCam version: what changed, why, and how FCam uses SolidCraft's plugin interface. They
were the project's README until FCam 0.49.5; the README now describes FCam for its users. New
versions add a paragraph here (`AGENTS.md`).

## 0.62.0 — "Aus Skizze" opens with its rarely used sections folded

- **The "Aus Skizze" dialog (`fcam.sketch`) folds**: its sections can be opened and closed
  (`"x-solidcraft-sections": "collapsible"`, as "Aufspannung" already does). Contour, kind, side
  and entry stay on top without a heading; "Boden", "Start", "Schnitt" (was a plain divider),
  "Werkzeug" and "Job" open as before. **"Ecken und Restmaterial"** (overmill bores, dog bone,
  rest material), **"Ein- und Ausfahren"** (ramp, lead-in arc) and **"Haltestege"** start
  closed (`"x-solidcraft-section-open": false`, SolidCraft 0.65, #27079). A folded field keeps
  its value and is sent; a field with an error is still shown. The manifest test allows the
  key only as `false`, on a field that opens a named section, in a dialog that folds.
- **Needs SolidCraft 0.65.0** (`min_host_version`; older hosts refuse the new key). The help's
  first row, the README and the plugin's description say so. Checked with SolidCraft 0.64.0,
  0.65.0, 0.66.0 and 0.67.0, which change nothing else in the plugin interface.

## 0.61.0 — FCam-Window, and SolidCraft started from it

- **FCam-Fenster is now FCam-Window**, so it reads the same in every language: the crate
  `crates/fcam-window`, the program `fcam-window.exe` (release file
  `fcam-window-<version>-windows-x64.exe`, `fcam-window.exe` in `FCAM_ABLAGE`), the title bar,
  the plugin's texts and the docs. `scripts\window-shortcut.ps1` (was
  `fenster-verknuepfung.ps1`) makes the shortcut "FCam-Window" and removes an old "FCam-Fenster"
  one. `package.ps1 -Window` builds it; `-Fenster` still works. The window's settings move from
  `fenster.json` to `window.json` in the same folder; an existing `fenster.json` is taken over
  once.
- **"SolidCraft starten"**: while no SolidCraft is connected, the window's top bar has a button
  that starts it, as its own shortcut does (no `--control`: the channel opens as the app's
  setting says, and the window connects as usual). It finds SolidCraft on the system itself:
  `SOLIDCRAFT_EXE` when set, else every `solidcraft.exe` Windows' registry knows (programs
  started from Explorer, portable ones too: MuiCache and the compatibility assistant's store;
  Uninstall and App Paths entries; the program `.sc` opens with), the installer's
  `%ProgramFiles%\SolidCraft`, `%LOCALAPPDATA%\Programs\SolidCraft`, beside FCam-Window, on
  `PATH`, and the one last chosen with "…". Of those still there, the highest file version wins
  (read from the program's version resource without loading it), then the newest file; copies
  in the temp folder are left out. The button's tooltip names the version and path it starts.
  Only when none is found does it ask for `solidcraft.exe`. It waits 45 s for the app.
  **"Konstruktion öffnen …"** beside it picks a design (`.sc`, also STEP) and starts SolidCraft
  with it open; the dialog starts in the folder of the last design opened from here (setting
  `design_folder`). New dependency on Windows: `winreg` (MIT).
- Checked with SolidCraft 0.63.0, which changes nothing in the plugin interface.

## 0.60.1 — Fixes from the acceptance test in SolidCraft 0.62

Found running 0.60.0 in the SolidCraft 0.62 app (a plate with a sketch pocket, a rectangle and
a hole pattern):

- **A drilled hole "durch das Teil" now really goes through.** The breakthrough was measured to
  the drill's tip, so a Ø5 drill (118°) in a 20 mm plate with 1 mm breakthrough stopped its
  full diameter at Z −19.5 and left a burr. The full diameter now goes the breakthrough below
  the part: the tip goes deeper by the drill's point (`through_point`). The stock floor check
  already allows the point.
- **"Boden Z" not under the start** is refused on "Boden Z" in the work Z both were given in
  ("der Boden Z 5 liegt nicht unter dem Start Z 0"), not on the hidden "Boden bei" in model Z.
- **G53 with Heidenhain** is refused when the setup is applied, not only when the program is
  written.

## 0.60.0 — The approach height: per setup, by default the machine's

FCam 0.59.0 approaches every operation up, across, down, at the program's highest move. Where
"up" is can now be chosen:

- **Machine** ("Anfahrhöhe", mills only): "höchster Punkt des Programms" (the default, as in
  0.59), "Sicherheitshöhe Z" (`approach_z`, work Z) or "G53 G0 Z0 (Maschine ganz oben)". It is
  the default of the setups that run on the machine. Heidenhain has no G53 and refuses it.
- **Setup** ("Anfahrhöhe"): "wie die Maschine" (the default; without a machine the program's
  highest move) or one of the three. A change that leaves the field out keeps the choice.
- A fixed height below the program's highest move is refused on "Sicherheitshöhe Z" when the
  program is written, naming both heights; the approach never runs lower than 0.59's.
- With `G53 G0 Z0` each operation's approach is `G53 G0 Z0`, across, then down, with Z stated
  again on the way down. After a tool change macro that already went up (`G53 G0 Z0` there),
  the first operation goes across and down without another G53.
- The setup sheet says how each operation is approached ("Anfahrt").

In `fcam-core`: `Approach` (`Program`, `Height { z }`, `MachineZero`) on `Program` and on
`Machine`, both left out of the JSON at the default, so older files read as before; the
G-code writer and the Klartext writer use it (`Approach::height`).

## 0.59.1 — Rectangle and hole pattern with "Boden" and "Start"

The rectangle and the hole pattern ask for their heights as the other operations do (FCam
0.59.0): "Boden" first ("Tiefe unter Start", the default, "angeklickt", "durch das Teil" with
"Durchbruch", "Z-Wert"), then "Start" (automatic: the stock top, else the model top; "Körper-
Oberkante", "angeklickt", "Z-Wert"). They have no face or sketch plane of their own, so their
depth counts from the start, and "Fläche / Skizzenebene" is refused on both fields. Before, the
top was typed (default work Z 0), so in a setup with the zero at the bottom of the part a new
rectangle cut into the table.

Rectangles and hole patterns from before plan exactly as before: without `start` and `end`
nothing changes, and their form opens with "Start: Z-Wert" at their top (default 0) and
"Boden: Tiefe unter Start", which plan the same moves (`heights::legacy_choices`, pinned by a
test comparing the G-code). Without a job both now plan through `plan_entry` too. `RectInput`
reads `zero_z` for the model Z of a start or bottom.

## 0.59.0 — Simpler, safer heights: "Boden", a safe approach, a stock floor

The heights of the milling and facing operations were asked in two questions ("Start bei",
"Ende bei") whose depth counted from the start, so a depth typed for a sketch counted from the
stock top and cut too shallow or too deep. FCam 0.59 asks for one thing first: where the cutter
ends.

- **"Boden"** replaces "Ende bei" in `sketch`, `sketch-slot`, `sketch-edge` and `model-face`,
  first in the dialog: "Tiefe unter Fläche / Skizzenebene" (the default; the depth counts from
  the sketch plane or the picked face, never from the stock), "auf Fläche / Skizzenebene",
  "angeklickt" ("Boden bei"), "durch das Teil" (the lowest point of the body plus "Durchbruch",
  0.5 mm by default) and "Z-Wert" ("Boden Z", work Z like "Oberkante Z"). The old "Tiefe ab
  Start" stays for operations that have it and is offered only there; such operations plan
  exactly as before. A new depth below the plane reaches the plan as `plane_depth`
  (`Flat::on_plane`: bottom = plane − depth).
- **"Start"** comes second and is automatic: the stock top, and without a job (no stock) the
  highest model top instead of a refusal.
- **Picked heights on round edges.** "Boden bei" and "Oberkante bei" take an arc or a circle
  edge (the rim of a hole or a boss) when it lies flat: three distinct points of it at one Z
  (start, middle, end; for a full circle the click point is the third).
- **A safe approach.** Every operation, the first after a tool change included, now goes up to
  the highest height of the whole program first, then across to its first plunge point, then
  down (`gcode` and `klartext` writers: `safe_height`, `entering`). Before, an operation moved
  across at its own clearance height, which can lie below the clearance of another operation
  and so below a higher part of the model.
- **No cut into the table.** An operation whose lowest cutting point lies more than 1 mm (or its
  "Durchbruch") plus the tool's point below the stock's bottom is refused on "Boden" when it is
  applied and where the job is planned (`job::above_stock_floor`).
- **Flute length.** A cut deeper into the stock than the tool's flutes are long is warned (not
  refused) when it is applied and when the job's program is written (`job::flute_warnings`).
- The operation rows and the dialog say "Boden … · Start …"; the help names the new fields and
  rules.

## 0.58.0 — For SolidCraft 0.62: tools by name, own button words, no empty dialogs

FCam needs SolidCraft 0.62 (`min_host_version`); older versions refuse the manifest's new entry
field `host_ui`.

- **Tools by name.** The operation dialogs' "Werkzeug" lists the tools that suit as
  "T3 Schaftfräser Ø6 · im Job", "T7 … · Werkzeugliste, kommt in den Job", a tool that does not
  suit as "⚠ T2 Bohrer Ø5 · passt nicht". `$defs/tool` is a plain string marked
  `"x-solidcraft-choices": "hook"` (SolidCraft 0.61, upstream #30332); the dialog hook lists the
  choices with their titles, up to 200 tools, then "andere Nummer". Up to 0.57 the manifest listed
  "T1" … "T99" without names and the hook could only narrow them; the cap of 99 is gone, so T120
  is listed like any other. The value stays the number as text: forms, scripts and the job record
  are unchanged.
- **Button words.** The dialogs of the operations and of "Aufspannung" say "Übernehmen", "Bahnen
  zeigen" says "Bahnen zeichnen", instead of "Ausführen" (`x-solidcraft-submit-label`, #30416).
- **No empty dialogs.** "FCam Hilfe" and "Übersicht" (ribbon "Panels") have no fields; their
  buttons run at once (`"x-solidcraft-dialog": false`, #30769).
- **Panel commands off the Plugins menu.** The 16 entries the panels' buttons run (`panel`,
  `panel-new` … `panel-machines-tool`, `tools-filter`) and `overview` (FCam-Fenster, agents) set
  `"host_ui": false` (#30327): they stay commands for panels, scripts and agents, but no longer
  fill the Plugins menu.

SolidCraft 0.62 also shows a failed or stopped plugin run in a banner at the top of FCam's panels,
with **Copy** (#30452), and "Vorschau wird erstellt…" under a slow dialog preview (#29631); FCam
needs no change for either. The manifest test checks the new keys: a submit label of one line and
at most 60 characters, `x-solidcraft-dialog` only on entries without fields or hook that have a
button, `host_ui` only on entries without slots, and the hook's choices only on the tool field.

## 0.57.3 — Facing a chamfered boss top

The top of a chamfered or filleted boss can be faced again. SolidCraft names a
chamfer's face after the two faces it replaced, `F14:blend(F8:side:c1|F8:top)`, and the edge under
it `F14:blend(F8:side:c1|F8:top)|F8:side:c1`. FCam split edge names at every `|` and matched a
picked face by `contains`, so that edge at the chamfer's foot (Z 22) seemed to lie on the picked
top `F8:top` (Z 25), and "Planen" refused: "die gewählten Flächen liegen nicht auf einer Höhe
(Z 25 und Z 22)". `edges::name_parts` now splits only at a `|` outside `(…)` and `[…]`, and a
face matches only by its whole name; every place that reads edge names uses it (facing, edges
from a face, walls, bores).
First made as 0.55.1 on `rest-pocket`; 0.57.3 is 0.57.2 with this correction.

## 0.57.2 — Integrated planning, display and prerequisite corrections

This version combines the DATA-01 follow-up with the prerequisite and simulation corrections.
Sketch previews, the window view and posted programs share the same ordered planning result;
tests compare motion targets, rapid/feed/arc kinds, arc centres and feed rates. The window
validates the display contract and design revision, and display point/byte limits remain
independent of exact stock simulation. Machine tool sets and localized setup/operation
diagnostics retain the 0.57.1 corrections. Both sets of regression tests are included, and
the plugin and FCam-Fenster are built together as a matching 0.57.2 pair.

## 0.57.1 — Correct prerequisite and simulation status

Reaching the toolpath display limit no longer marks an otherwise fully planned stock simulation
incomplete; failed planning still does. The jobs panel only declares a tool missing when it can
prove that from the job without reading machine files in a hook. The full overview resolves the
effective machine tool set. FCam-Fenster now shows setup and operation prerequisite messages
beside their controls, including guidance for skipped operations. Additive diagnostic codes
provide English and German messages while preserving legacy and unknown host diagnostics.
Regression tests cover simulation removal, machine tool resolution, hook file access, and message
compatibility. Toolpath planning and posting are unchanged; test packages stay local.

## 0.57.0 — Shared planning seam and guided setup rows

Posted programs and the FCam-Fenster view now plan through one shared seam (`plan_setup`): each
operation of a setup is planned once, in order, against the current model, and the post and the
window read the same moves from it; a failing operation is named in its own place. The window's
paths reply is a typed, bounded display contract that counts the encoded JSON bytes of the moves
next to the points and marks each operation complete or not. The jobs panel rows show the height
semantics of "Start bei"/"Ende bei" and flag an operation whose tool the job does not have; the
overview lists per-setup problems (unknown machine, no or all-skipped operations) and a
per-operation problem (missing or incompatible tool). The motion planner and posts are unchanged:
the existing motion and read-back tests pass unmodified, and new tests pin that the seam, the
sketch preview and the window view represent the same planned moves within their declared display
errors. The sketch preview plans through the same seam as well, so sketch, window and post all
show the same moves; the paths reply names its display contract (`fcam-paths` version 1) and the
design revision it was planned from, and enforces a byte budget (768 KiB of moves) next to the
point budget, omitting an operation with an error when either is exceeded. The window checks the
contract's name and version and that the paths' design revision matches the tree's before drawing;
an older reply without a contract stays readable. A drawing omitted by a display budget no longer
marks the exact simulation incomplete.

## 0.56.0 — Context-aware preview and program snapshots

The jobs panel previews the selected setup or operation and opens output for the selected setup
without changing the current setup. Both buttons reuse existing entries to respect the host's
32-entry limit. The Paths form can remove FCam-owned preview sketches. Preview sketches
are explicitly saved snapshots; ownership includes the job/setup and is cleaned with their
removal or job rename. FCam-Fenster records program provenance, marks stale/unavailable snapshots,
and recalculates and checks source, machine and read-back before machine-folder output. Explicit
snapshot saving remains available. The guide distinguishes sketch preview, simulation and NC
read-back. Packaging with `-Test` always stays local even when `FCAM_ABLAGE` is set; an integration
check tests this with an isolated destination. The motion planner and posts are unchanged.

2.5D CAM for SolidCraft, written from scratch: contour, pocket, facing, slot, drilling and
tapping, helix and thread milling, plasma cutting, holding tabs and lead-ins. Programs are posted
for LinuxCNC (and other controls as data) and read back against the toolpaths they were written
from.

FCam is meant to run as a SolidCraft plugin (`craft:plugin`, RFC 0002/0015). It is an independent
project, **not affiliated with or endorsed by the SolidCraft maintainers**; see
<https://github.com/tangency-labs/solidcraft> for SolidCraft itself.

**Generated G-code moves a real machine: read [`SAFETY.md`](SAFETY.md) before you run a program.**
Where the project is going: [`GOALS.md`](GOALS.md). Contributing: [`CONTRIBUTING.md`](CONTRIBUTING.md).
No warranty, privacy and legal notes: [`DISCLAIMER.md`](DISCLAIMER.md); imprint: [`IMPRINT.md`](IMPRINT.md).

| Crate | What it is |
|---|---|
| `fcam-geom` | 2D profile, arc-fitting and vector helpers on solidcore's record types, no kernel |
| `fcam-core` | tools, toolpaths, posts, G-code read-back, height-field simulation |
| `fcam-fenster` | FCam-Fenster: the jobs as a tree in a window beside SolidCraft, over the app's control channel |
| `fcam-plugin` | the `craft:plugin@0.2.0` command plugin: the dialog's entries `about`, `rect` (a contour or a pocket by `kind`), `hole-pattern`, and from the open design `model-holes`, `model-face` and `sketch` (a contour or a pocket by `kind`); scripts may also call `contour`, `pocket`, `drill` and the old names `rect-contour`, `rect-pocket`, `sketch-pocket` and `sketch-contour` |

Every entry takes its shape in work coordinates (mm) and returns the posted G-code, how far the
program reads back from its toolpath, and its estimated time. Each entry that makes a program also takes
`file`, a plain name such as `part.ngc`: FCam then writes the program to the folder the user grants
as `cam` when installing it (`runtime.permissions.files`), and the app publishes the file only
when the entry succeeds.

Jobs (setups, tools, operations) are kept in the design itself as FCam's plugin data
(`storage@0.1`), so they travel with the file and each change is one undo step. This needs
SolidCraft 0.46.1 or later: FCam reads its data through the storage interface of
`craft:plugin@0.2.0`, in parts of 1 MiB, so all jobs in a design together may be up to the
app's 16 MiB. A job file `<job>.fcam.json` that FCam up to 0.13 wrote into the `cam`
folder is read once and moved into the design by its next change.

FCam 0.30 declares the `job` entry a long job (`"job": true`). From SolidCraft 0.48.0 on, writing
a program may then take up to ten minutes and a million host calls instead of 30 seconds and 256; the app shows it
in its operations panel as "FCam: job" with "Bearbeitung 3 von 7: …" and a bar, and its red X
cancels it before the next operation, writing nothing. A job has no preview in its dialog.
SolidCraft 0.47 installs and runs FCam 0.30 as before, with the ordinary limits (tried with its
`plugin check` and a headless run).

FCam 0.34 gives every dialog its fields in the order `plugin.json` declares them
(`"x-solidcraft-field-order": "declared"`, SolidCraft 0.49.1): the geometry and the kind first,
then the sizes and depths, the tool, and the job last; and the first selection field in that
order, "Geometrie" before "Tiefe bis", takes what is selected when the dialog opens. SolidCraft
0.47 and 0.48.1 accept the package (their `plugin check` says so) and keep their own order:
required fields first, then alphabetical.

FCam 0.36 needs SolidCraft 0.50.0: "Aufspannung" (`setup`) folds its fields into the sections
Job, Lage, Nullpunkt, Rohteil, Steuerung and Entfernen (`x-solidcraft-section`,
`"x-solidcraft-sections": "collapsible"`), and its choices show German titles (`oneOf`) instead
of the stored values (`model_box`, `+z`, `min`, …), which stay what scripts send. An older app
cannot draw a field with a section and offers the entry only to the CLI. While a dialog is open
its hook marks what Run would refuse with "⚠" at the field at fault: the setup entry runs on a
host that reads only FCam's own data and keeps every change to itself (a job the design lacks,
removing the only setup, a zero typed against its mode, …); a tool number the job lacks is
marked too. The hook never asks the app about the model: SolidCraft gives it 10 M fuel, also
when it runs it before each Run, and in 0.36.0 reading `model.faces` of a part with 325 faces
for a "Tiefe bis" check used it all and failed the Run ("used all 10000000 fuel"). What needs
the model (the stock against the part, picked zero geometry, a "Tiefe bis" pick along the tool)
is refused by Run, the pick with the setup's tool direction. A refusal after Run names the
field by its title (`Feld „Tiefe bis“: …`), and the dialog stays
open with what was entered.

FCam 0.37: "Aus Skizze" takes several planar faces as Geometrie, and each becomes its own pocket
(or contour) in one operation. The faces must lie at one height. With "Tiefe bis" on one of
those faces, they are floors: they are cut from the top of the part down to that face, e.g. the
seven pocket floors of a part picked at once. SolidCraft 0.50 gives `model.edges` lengths from
its tessellation, so a curved edge comes out a little short of its arc (an R5 quarter circle as
7.803 mm instead of 7.854). Such an edge is taken as an arc only when a cylinder face named in
the edge's name (from `model.faces`, read once) runs along the tool axis and matches the radius
and centre of the circle through the edge's start, mid and end points. Otherwise it stays
refused.

FCam 0.38: `job` with `kind: delete` deletes a whole job from the design. This is one undo step,
and the other jobs, the library and the machines stay. `kind: tool` with `number` and `tool` makes an operation cut
with another of the job's tools. It is refused when that tool is of a kind the operation does
not cut with, or when the operation does not plan with it (a drill of another size than the
holes). The overview's data names, for each operation, the tool kinds it cuts with, and, for
each operation entry, the kinds a new one cuts with (`model-bore`: per bore kind). FCam-Fenster
uses these to show each operation's tool as a list of the job's tools, under its full
description, with the ones that do not suit greyed out. The same holds in "+ Neue Bearbeitung",
where the tool is chosen before the form opens, and a job has "Job löschen". SolidCraft's own
dialog cannot list tools by name: a dialog hook's choices are only a subset of the manifest's
fixed ones, and it hides the others instead of greying them out. There, the hint under
"Werkzeugnummer" names the other tools of the job that suit, and warns about a tool of the
wrong kind.

Also in 0.38, "Aus Skizze" (`sketch`) takes sketch curves as well as profiles: picked curves
fill `curves`. With `complete` (on by default), each curve brings along the curves joined to it
end to end, up to a branch or the end of the chain, so one picked curve stands for its whole
contour. A chain that closes is cut as the sketch's profile of the same curves, with its
islands. A chain that stays open is cut as an open contour, with the tool on `open_side`
(`left`, `right` or `on`, seen in the direction the first picked curve is drawn); climb milling
sets the cutting direction. With `close_open`, an open chain is instead closed by a line and can
be pocketed. Picked model edges work the same way. With `complete`, an edge brings along the
flat edges at its height where exactly two of them meet, so two edges of a face's outline stand
for the whole outline. Open and closed chains in one operation are refused. The new field "Skizze" takes a
sketch's name for all its profiles, and FCam-Fenster offers the design's sketches (from the
overview's `sketches`) under "+ Neue Bearbeitung → Kontur / Tasche".

"Übersicht" (`overview`) shows everything FCam knows as one tree: every job of the design with
its setups (control, work offset, zero, orientation, stock), their operations in order with the
number to edit them by, tool, depth, stepdown, the stock they leave and whether they are the
finishing pass, and the job's tools; then the personal tool library and the machines from the
`cam` folder. It only reads. SolidCraft has no docked plugin panels yet (RFC 0015, PR #19516),
so the tree is the entry's result and is not kept open; FCam moves it into a panel once a
release has them.

FCam-Fenster names its version in its title and, under the connection line, the FCam plugin it fits (the same major and minor version: both are built from this workspace) and the one installed (`plugin_version` of `plugin.tools`); a plugin that does not fit is shown in orange with what to install or build.

Until then **FCam-Fenster** (`crates/fcam-fenster`, `cargo build --release -p fcam-fenster`)
keeps the tree open beside SolidCraft, in its own window. `scripts/fenster-verknuepfung.ps1`
puts a shortcut with FCam's icon on the desktop and in the Start menu (`fcam-fenster --icon
DATEI.ico` writes the icon). It talks to the running app over its
control channel (`docs/control-protocol.md` in SolidCraft), as an agent's MCP bridge does: it finds
the most recently started app through `control/current.port` and its launch token (`--port N`
picks another; `--bahnen JOB/AUFSPANNUNG` opens that setup's toolpath view at start), asks `overview` with `data: true` (FCam 0.26 on: the tree as data, with each
operation's form fields and the design's revision through `design@0.1`), and follows
`control.subscribe`, so the tree is reloaded after every change, wherever it was made. Its buttons
are ordinary FCam calls: "Ändern" opens the operation's form in SolidCraft (`ui.start`
`plugin.edit`, the same form as the app's own edit), "Überspringen"/"Einschließen", "früher",
"später" and "Entfernen" (asked twice) are `job` actions, "Aktuell machen" chooses the setup new
operations go into, and "Programm schreiben" posts the setup into the `cam` folder. Each change
is sent with the revision the tree showed (`expected_design`): when the design changed in
between, the app refuses it and the window reloads instead of acting on the wrong operation.
Every change of a job is one undo step in SolidCraft.
The tools and machines can be changed there as well (FCam 0.27 on): each tool of a job or of
the library and each machine has "Ändern", which opens the `tool` or `machine` form filled with
it, and "Entfernen" (asked twice; a job's tool an operation still uses is refused); "Neues
Werkzeug" and "Neue Maschine" open an empty form, and a library tool goes into a job with "In den
Job …". The library and the machine list are files in the `cam` folder and send no design event,
so after such a click the window looks at them again every two seconds for three minutes, until a
form applied in the app shows. A tool whose kind the form does not offer (T-slot cutter, plasma
torch) and a lathe have no "Ändern". Changing a job's tool is one undo step in SolidCraft.
The window also starts a new job with an unused name, adds a setup with an unused name and opens
any operation family into the current setup. "Aufspannung ändern" opens that setup's complete form,
with its actual control, work offset, zero, orientation and stock, not the manifest's defaults.
"Bahnen zeigen" on a setup (FCam 0.28 on) opens the toolpath view below the tree: the setup's
operations as FCam plans them for the program, in work coordinates with the setup's zero at 0,
from above (X/Y), from the front (X/Z) or from the side (Y/Z), with the stock, the zero's axes,
the rapids dashed, and on request each cut as wide as its cutter, which roughly shows what it takes
away. The wheel zooms about the cursor, dragging moves the picture, a double click fits it again;
each operation can be hidden in the legend, and pointing at it fades the others. The window asks
`overview` with `paths: {job, setup}` for this, on every reload, so the view follows each change.
The paths are planned again from the model, the same way the program is; they are not read back
from a written program, which FCam checks when it writes one. With "Modell" enabled (0.32 on), the body
selected in SolidCraft also appears as shaded display triangles behind the paths, transformed from
`model.mesh` into the setup's exact work frame and polled in the background. Assembly occurrences
are currently refused rather than drawn at a guessed placement. The body is display geometry, not a
collision check.

With "Simulation" enabled (0.33 on; off by default, since it runs every planned operation again)
the window adds `simulate: true` to `paths`, and FCam also cuts the planned operations from the
setup's stock in job order as a height field (`fcam-core`'s stock map, about 250 000 cells, or
`cell` in mm, at least 0.05). The reply's `simulation` gives the volume removed in all and per
operation, the moves where a rapid runs through stock or material reaches above the flutes, a
warning for each, and the stock left as at most 1200 display triangles in work millimetres, which
the window draws in a warm tint behind the paths and checks before it draws (bounds, finite points,
indices). An operation that does not plan makes the simulation "unvollständig". It checks no
fixtures, holders, undercuts or the finished part, and a bar or tube across the tool axis is
refused. An FCam before 0.33 refuses the field: the window then turns the box off and keeps the
paths. Arcs come as points within 0.02 mm,
to 0.01 mm, at most 25 000 points per setup; past that an operation says so instead of its path.
An operation that does not plan says why in the legend, and the others still show.
"3D" (window of FCam 0.35) shows the same data in space, to see how the part lies in its stock:
the selected body shaded and lit, the stock as light glass with its edges (the hidden ones
dashed; a bar or tube as its circles and outline), the work zero's three axes, an arrow where the
tool comes from (work +Z: a turned setup turns the part, not the tool) and the paths. With
"Simulation" on, the stock left replaces the glass. Dragging turns the view, Shift+drag or the
right mouse button moves it, the wheel zooms, a double click fits it again; "Iso", "Oben",
"Vorne" and "Rechts" are the usual views ("Oben" and "Vorne" match the flat views). It is an
orthographic picture painted back to front with egui (`crates/fcam-fenster/src/view3d.rs`),
large triangles split first so they sort right; display only, no collision check.
"Programm anzeigen" on a setup (window of FCam 0.30) makes the setup's program as "Programm
schreiben" would (`job kind post`, `save: false`) and shows it below the tree, line by line with
its numbers, its length, the estimated time and how it read back against its toolpaths;
"Programm schreiben" shows the program it wrote the same way. Below it, "Neu erzeugen" makes it
again from the job as it is now (the shown program does not follow later changes by itself),
"In cam-Ordner schreiben" writes it through FCam with its setup sheet, "Speichern unter …" saves
exactly the shown text anywhere through the system's file dialog (no setup sheet, and FCam does
not know about it), and "Kopieren" puts it on the clipboard. `--programm JOB/AUFSPANNUNG` shows
a setup's program at start. A case-insensitive search filters the shown lines and keeps their
original line numbers. The
app's channel must be on (Preferences ›
Assistant › "Let AI agents connect", the default, or `--control PORT`).

A setup can have the part turned (`orientation`, "Werkzeug von"): the tool then comes from model
−Z, ±X or ±Y instead of from above, so cross bores and side faces are cut on a 3-axis machine in a
second setup. FCam turns every model coordinate it reads into the setup's frame (an exact axis
swap, `crates/fcam-plugin/src/turn.rs`), and the program name says how the part lies.

A setup's work zero (`zero`, "Nullpunkt aus") is the model origin, a picked point, one pick or
number per axis, or a corner, edge middle or centre of the box around every body
(`model_box` with `box_x`, `box_y`, `box_z`). A box zero that follows the model (`follows`) is
found again from the design before each program is written, so a part that grows keeps its zero
on the same corner; without `follows` it stays where the setup was last written. Job version 3
stores the zero as this object; a version 2 zero (three numbers) is read as one per axis, so no
program changes.

The `machine` entry ("Maschine") keeps a personal machine list in the `cam` folder
(`maschinen.fcam-machines.json`): travel, spindle range, fastest feed, power, post, program folder
and ending, and the torch data of a plasma table. From FCam 0.38.3 a job names the machine that
runs it (`machine` in the job, an FCam before 0.38.3 refuses such a job): `setup` takes `machine`
(a name of the list; empty: unchanged; `keine`: none) and `job` takes `kind: machine` with
`machine` (empty: none). Every setup then posts for the machine's control (another post is refused
while the job runs on it), each program is checked against its travel, spindle range and fastest
feed before it is written, and it gets the machine's program ending; the reply names `machine` and
`machine_folder`. The setup form's hint lists the machines and takes the machine's control as the
post's default. FCam-Fenster shows "Maschine:" on each job as a list to choose from, and writes
only into the job's own machine's folder. The program folder ("Programmordner") is a plain
name (a folder in the `cam` folder) or, from FCam 0.38.1, a whole path such as `C:\CNC\Fräse` or
`\\nas\cnc`, without `..`. The plugin writes only into the `cam` folder, so a whole path is for
FCam-Fenster: its program panel then has "Nach `Maschine` schreiben", which writes exactly the
shown program there under its name (making the folder if needed). From FCam 0.39.3 a machine's
own folder gets every program and its setup sheet as well, beside the copy in `cam` itself: a
folder name is written by the plugin as `cam/<folder>/` (the reply names `machine_file` and
`machine_sheet`, or why not in `machine_note`); for a whole path the reply carries the sheet
(`sheet_file`, `sheet_html`), and FCam-Fenster's "Programm schreiben" writes the program and the
sheet into that folder, as does "Nach `Maschine` schreiben". A machine without a folder of its
own writes only into `cam`. "Programm schreiben" in SolidCraft's own dialog cannot reach a whole
path; use FCam-Fenster for that.
From FCam 0.38.2 the machine form's name field says which machines there are and whether the name
is one of them (Run changes it, and its values come in as defaults) or new (Run adds it).
FCam-Fenster's machines section has a name field with the machines as a list and as suggestions
while typing; "Neue Maschine" opens the form with the typed name, or "Maschine ändern" the machine
of that name.

From FCam 0.39.0 the job's machine is the default for its setups, and a setup may run on a machine
of its own (`machine` in the setup; an FCam before 0.39.0 refuses such a job). For an existing
setup, the `setup` entry's `machine` is now the setup's own machine: empty: unchanged; `job` or
`keine`: back to the job's. For a new job it is still the job's machine. `job` with
`kind: setup_machine`, `setup` and `machine` sets it as well. A setup posts for the control of
the machine it runs on and is checked against that machine. When the job changes its machine,
only the setups without one of their own follow.

Each machine keeps a tool set (`tools` in the machine list, which is then written as version 2;
a list without tool sets stays version 1). Use `tool` with `ziel: machine` and `machine` to
define, change, remove or take a tool from the library into it. Removing a tool is refused while
an operation on that machine uses it and its job has no tool of its own under that number. A
setup cuts with its machine's tool set first and with the job's own tools for the numbers the set
lacks. Its spindle speeds are held to that machine's spindle. Changing a machine in its form keeps
its tool set.

Tools and machines can be copied:

- `tool` with `action: copy` copies every tool, or tool `only`, from a job (`from_job`), a
  machine's tool set (`from_machine`) or the library (neither) into the job, the machine or the
  library that `ziel` names. A tool under the same number is replaced.
- `machine` with `copy_from` adds `name` as a copy of that machine, with its tool set, folder and
  ending. A name in the list or one of the words meaning "as the job" is refused.

FCam-Fenster shows "Maschine:" on every setup ("wie Job (…)" or a machine of the list). There and
on the job, "Kopieren nach …" copies the machine into the job's other setups, as another job's
machine, or into a setup of another job. Each machine has its "Werkzeugsatz" with
"+ Neues Werkzeug". Every tool (job, tool set, library) has "Kopieren nach …", and a whole set has
"Ganzen Satz kopieren nach …" / "Alle kopieren nach …". "Kopieren als „Name“" copies a machine
under the name typed in the machines' name field. An operation's tool list and "+ Neue
Bearbeitung" offer the tools of the setup's machine and job.

From FCam 0.39.1 a job can be duplicated and renamed. `job` with `kind: copy` and `name` adds a
copy of the whole job (setups, operations, tools, machine) under that name, and
`kind: rename_job` with `name` renames the job. Each is one undo step. A name another job of the
design has, in any case, is refused. FCam-Fenster has "Duplizieren / Umbenennen …" on every job,
which opens a name field starting at a free "`Job` Kopie".

From FCam 0.39.4 a tool gets another number with `tool` `action: renumber`, `number` and
`to_number` ("Nummer ändern"), and the operations cutting with it follow in the same change.
With `ziel: job` it is the job's own tool (the operations of its setups that take it from the
job; a setup whose machine has its own tool under that number keeps that one); with
`ziel: machine` a machine's tool set and the operations on it in every job of the design; with
`ziel: library` the library alone, as jobs keep their own copies. The library stays as it is when
a job's or a machine's tool is renumbered. A number already used there is refused, and for a job
also one of the tool sets of its setups' machines (and for a machine one of the jobs on it), so no
operation silently cuts with another tool. The reply names the operations in `renumbered`.
FCam-Fenster has "Nummer ändern …" on every tool. Designs that are not open keep the old number
of a renumbered machine tool.

From FCam 0.39.5 FCam-Fenster speaks English and German. The English text in the code is the
source; `crates/fcam-fenster/locales/de.json` maps each English text to its German (a test checks
that every text of the code is there, with the same `{placeholders}`, and nothing else), and a
further language is one more file and one line in `crates/fcam-fenster/src/i18n.rs`. The 🌐 list
at the top of the window chooses the language; "Automatic", the default, takes SolidCraft's
language (Preferences › General › Language), and when SolidCraft follows the system, the system's,
else English. The choice is kept in `%APPDATA%\FCam\fenster.json` (`~/.config/fcam/fenster.json`),
and `--lang en|de|auto` overrides it for one start. Numbers follow the language (`0.5` / `0,5`).
What the plugin itself writes (the tree's lines, the plugin's messages) stays in the plugin's
language until the plugin is localised too.

FCam 0.39.6 gives FCam-Fenster a calmer, CAD-style look of its own (`crates/fcam-fenster/src/style.rs`):
neutral graphite or paper surfaces in the system's dark or light theme, thin borders, one blue
accent, and IBM Plex Sans and Mono (SIL OFL 1.1, `crates/fcam-fenster/fonts/`). Each section of
the tree is a neutral card with a stripe of its colour at the left edge (job blue, setup teal,
tools amber, machines violet; the current setup framed in its colour). The top bar shows the
connection as a green or red pill, "New job" and "Write program" are the filled primary buttons,
"Remove" stays red, and the status line below shows a coloured dot with the message. egui's emoji
faces are switched on, so 🌐, ✔ and ⚠ no longer show as empty boxes. The look is FCam's own; no
SolidCraft theme, UI kit or look material is used. The plugin is unchanged apart from its version.

FCam 0.40.0 adds three things to the plugin:

- **Facing strategies and directions** (`model-face`): `strategy` is `zigzag` (the default, the
  lanes of before), `one-way` (every lane the same way, climb milling; between lanes the tool goes
  up to the clearance height and back), `spiral-in` (rectangular rings from the stock's edge to
  its middle) or `spiral-out` (from the middle out, ramping down at 3° along the middle line).
  `direction` is `x` (default), `y` or `angle` with `angle` in degrees from +X; it applies to the
  lanes. Lanes reach as far as the stock does within the tool's reach and always start and end
  clear of it; rings lie at most 1.7 tool radii apart so their corners are cleared, and the
  outermost ring takes the stock's corners. A simulation test faces a stock with every strategy,
  several directions and stepovers up to the diameter, and checks that every cell reaches the
  bottom and no rapid cuts.
- **"Bohrungen überfräsen"** (`overmill_bores`, pocket only, `sketch` entry from a sketch or a
  model face): an inner circle of the pocket is cleared over instead of left as an island only
  when a bore of the model (the hole finder of `model-holes`) has the same centre and diameter
  within 0.05 mm, opens no lower than the pocket's bottom and reaches down to it or through.
  Every other inner loop (a boss, a square, a circle with no bore, a blind hole ending above the
  floor) stays an island. The result names how many were cleared and how many islands remain.
- **"Oberkante bei"** (`top_at`, `sketch` entry): the cut's top picked on the model (a
  horizontal face, a straight horizontal edge or a point), as "Tiefe bis" picks its bottom. It
  wins over "Oberkante Z", a job keeps it as `top_z`, and an entry that cannot use a picked top
  refuses it rather than dropping it.

FCam 0.41.0 needs SolidCraft 0.53.0 (`"min_host_version": "0.53.0"`). It is the base for FCam's
own docked panel (plan: `docs/ai/PLAN_FCAM_PANEL.md`): the plugin is built against SolidCraft
0.53.0's `wit/plugin.wit` (world `panel-dialog-plugin`) and declares `ui@0.1` with one panel,
"FCam" (`jobs`, right or bottom), which for now only says that FCam-Fenster manages the jobs.
The panels are written once, in `runtime.ui` of `plugin.json`; `ui-provider.describe` returns the
same declarations, read from the manifest compiled into the plugin (`src/panel.rs`). Entries
can fill a panel through `Host::set_panel_data`, `clear_panel` and `show_panel`; a host without
panels ignores them. The entries themselves are unchanged.

FCam 0.42.0 fills the "FCam" panel (`src/panel/jobs.rs`). Its table shows every job of the
design as indented rows: the job (indent 0), its setups (1) with their operations (2), and the
job's tools (1), with the columns Name, Art, Werkzeug, Details and Status ("aktuell",
"übersprungen"). The toolbar runs seven new entries, which the panel names and so the Plugins
menu does not list: `panel` (Aktualisieren, read only), `panel-new` (opens the setup form for
a new job under a free name, `Job 1`, `Job 2`, ...), `panel-open` (Bearbeiten, and a double
click on a row: an operation's own form with its fields and picks, the setup form, the job's
"post" form or the tool form), `panel-up`, `panel-down`, `panel-skip` (Aus / Ein) and
`panel-remove` (operations only). They act through the `job` entry, so they do exactly what
`job` with `move`, `skip`/`unskip`, `remove` or `edit` does, and each one sets the table again
and returns the rows (`{"id", "name"}`) in its reply. An operation's row id carries a stamp of
its name, entry, fields and picks: it stays while the operation moves or is skipped, and when
the operation was changed elsewhere since the panel was filled, every action on that row is
refused ("das FCam-Panel zeigt einen älteren Stand") instead of acting on whatever now stands
at its place. The panel does not refresh by itself yet when the design changes; "Aktualisieren"
does.

FCam 0.42.1 keeps the panel current by itself:

- **Every FCam entry that changes FCam's data** (from the panel, the menu, the ribbon, a script
  or FCam-Fenster) shows the jobs in the panel afterwards and writes the rows it now shows as
  FCam's cache file `panel` in the design (`storage.put-blob`, part of the same undo step; format
  in `src/panel/cache.rs`).
- **A design-changed listener** (`runtime.listeners`, entry `panel` with `{"design": ...}`)
  shows those rows again after undo and redo and when another design becomes active. It gets
  only 1,000,000 fuel and 100 ms, far too little to read FCam's document (about 180 fuel a byte)
  and build the rows (about 40,000 each), so it never does: it reads the cache file, checks that
  it was made from the document as it is now (the document's length, one byte read), and hands
  the cells over. Without a fitting file (a design FCam 0.42.0 or older wrote last) the panel
  says "„Aktualisieren“ zeigt die Jobs dieser Konstruktion"; with more than 300 cells (about 50
  rows) it says "Viele Zeilen: „Aktualisieren“ zeigt sie". Measured with SolidCraft 0.53: 47
  operations (about 300 cells) take about 700,000 fuel.
- **Cheaper for every call:** SolidCraft asks `ui-provider.describe` on each call of the plugin,
  within that call's fuel. FCam read its panels from the compiled-in `plugin.json`, which took
  3.6 million fuel a call; they are now built in code (`panel::declarations`, a test checks them
  against `plugin.json`), and `about` takes about 230,000. The panel reads current jobs straight
  from their saved JSON into small records (`src/panel/view.rs`), skipping what it does not show,
  and lengths are written with whole numbers instead of `{:.3}` (`job::mm`, a test checks the
  results are the same).
- An operation's row id now stamps its saved fields but `skip` (rows of FCam 0.42.0 are
  refused as an older state once; "Aktualisieren" gives the new ones).

FCam 0.49.4 also offers the setup's material as a list (Aluminium, Stahl, Edelstahl, Messing,
Kunststoff, Holz). A material group of your own library is still set from an agent or the CLI; the
dialog leaves such a group as it is. "kein Werkstoff" (`none`, FCam 0.49.5) clears the material.

FCam 0.49.5 also gets a README for its users: that FCam is a preview, what FCam-Fenster is, and how
to install both. These notes moved here, and `scripts/package.ps1 -Fenster` builds FCam-Fenster as
the release's second file.

FCam 0.49.3 shows every choice in its dialogs in German: tool kind and material, target, machine
kind, contour or pocket, side, bore kind, facing strategy and direction, chamfer or engraving. The
values stay the same (`flat_endmill`, `pocket`, ...), so scripts, MCP calls and saved jobs keep
working; only the dialog shows titles. A test refuses a bare `enum` in a dialog.

FCam 0.49.2 is ready for SolidCraft 0.54 and still runs on 0.53.

- **A sentence on top of each dialog.** SolidCraft 0.54 no longer shows the plugin's description
  above every form. It shows the command's own `description` instead and takes the dialog's title
  from the schema's `title`. Every FCam command with a menu place now has both. The title is its
  menu name, so the dialogs keep the names they had in 0.53.
- **Help with a paragraph per tab.** Each tab of "FCam Hilfe" starts with a short paragraph (a text
  widget shows fixed text, which a table cell would cut), then the table of terms.
- **Panel layouts in files.** The four panels' layouts are in `plugin/layouts/<panel>.json`
  (`"layout": {"file": ...}`, SolidCraft 0.53 and later), packed into the zip as `fcam/layouts/`.
  plugin.json is smaller by about 7 KB and leaves 16 KiB free again. A test writes the files from
  the code with `FCAM_WRITE_LAYOUTS=1` and checks that they match it.
- The host tests pass with the SolidCraft 0.54.1 CLI and with the 0.53 CLI.

FCam 0.49.0 lets each machine move out of the work in its own way.

- **Before each tool change.** The machine dialog has a field "Vor Werkzeugwechsel" for lines in
  the control's language, separated by `|`, such as `G53 G0 Z0` (Heidenhain:
  `L Z+0 R0 FMAX M91`). FCam writes them after the spindle stops and before the tool change.
  The tool then goes across in X and Y first and comes down in Z last.
- **Park at the end.** The field "Parken am Ende" holds the lines written before the program's
  end code: first Z up in machine coordinates, then aside. Aside can be in machine coordinates
  (`G53 G0 Z0 | G53 G0 X500 Y-200`) or in the work offset (`G53 G0 Z0 | G0 X500 Y-200`), so a big
  or slow machine need not travel to its end.
- **Checked lines.** FCam only takes lines it can vouch for. Allowed: rapids in machine
  coordinates (`G53 G0`, Klartext `M91`/`M92`), rapids across in X and Y once Z is up, and codes
  that move nothing (`M5`, `M9`, `G49`). Refused: feeds, arcs, `G28`/`G91`, a spindle start, a
  program end, and a Z move in the work offset. Without macros the programs stay as they were.
  Plasma tables have no macros.
- **Help panel (0.49.1).** The menu entry "FCam Hilfe" (formerly "Über FCam", the entry `about`) opens the
  panel "FCam Hilfe". It explains FCam in German, one tab per area: Start, Job, Aufspannung,
  Bearbeitungen, Werkzeuge, Maschinen, Programm and Panels. Each tab is a table of term and
  explanation. `about` still answers with the version, the entries and the posts.
- **Job actions in German (0.49.1).** The field "Aktion" of the form "Job" shows German titles, such as
  "Anzeigen", "Programm schreiben" and "Bearbeitung ändern". Scripts still send `list`, `post`
  and the other keys.

FCam 0.48.0 suggests tools in the operation dialogs and adds a filter to the tools panel.

- **Tool dropdown.** Every operation dialog has a field "Werkzeug" above "Werkzeugnummer". It
  offers only tools that suit the operation: first the current setup's own (its machine's tool
  set and the job's tools), then the tool library's. The best one is preselected. The line under
  the field names the chosen tool and the other suitable ones. A library tool comes into the job
  when the operation runs. The hole entries also offer "automatisch", where FCam picks the first
  tool the holes plan with, as before. SolidCraft 0.53 lets a dropdown hold only fixed options, so
  the list shows T1 to T99. "andere Nummer" turns on the number field for higher numbers.
  Scripts still send `tool_number`; `tool` is optional (`"7"`, `"auto"` or `"other"`).
- **Library copy for the dialog.** The dialog hook may read no files, so FCam keeps a short copy
  of the tool library in its per-user settings (`user-storage@0.1`, a new capability: SolidCraft
  asks to approve it on install). Every edit entry that reads the library brings the copy up to
  date. A library changed in FCam-Fenster shows in the dropdown after the next FCam command that
  edits, such as an operation or "Werkzeug".
- **Tools panel filter.** The panel "FCam Werkzeuge" has filter fields between its toolbar and the
  table: Art (kind), Ø ab, Ø bis, Schneide ab (least flute length) and Suche (words in the number,
  kind or description). A row under the table says how many tools the filter hides. "Filter
  leeren" shows all again. The filter is a per-user setting, so it stays after "Aktualisieren" and
  in the next session. It is saved by the new edit entry `tools-filter` (32 of 32 entries now),
  which changes nothing in the design.

FCam 0.47.0 shortens the texts SolidCraft 0.53 cuts off. A ribbon button shows about six
characters per word, so the ribbon labels are now Aufsp., Werkz., Masch., Muster, Bohren, Helix,
Planen, Kontur, Nut, Fase, Job, Bahnen and Panels. Long dialog choices and field titles are short
now, and their details moved into the field's tooltip (`description`). The menu entry
"Übersicht" opens the docked FCam panels (`panels`); the fixed overview window (`overview`) has
no menu place any more and stays available to scripts, MCP and FCam-Fenster.

FCam 0.46.0 offers only operations made from the model or its sketches. The menu, the ribbon and
FCam-Fenster's "+ New operation" no longer offer `rect` (a rectangle from typed numbers). It stays
runnable for operations already in a job, for their edit forms and for scripts. The `hole-pattern`
dialog lost its typed grid (`x`, `y`, `columns`, `rows`, `spacing_x`, `spacing_y`). Its pick field
"Skizzenpunkte oder Kreise" gives the holes, and a new pattern Run from the dialog without picks is
refused on that field. A script that sends no `geometry` keeps its own grid or positions. No
toolpath or G-code changes for the same input.

Also in 0.46.0:
- **New operation on a picked setup.** The jobs panel has a second toolbar: "Kontur / Tasche",
  "Bohren", "Bohrbild", "Helix / Gewinde", "Planen", "Nut", "Fase / Gravur" (`panel-add-*`). With
  a setup row picked (or one of its operations), the button makes that setup current and opens the
  operation's form for it (`{"job", "add": true, "setup"}`). The form's Run refuses should another
  setup become current meanwhile.
- **Listener without `ui.clear-data`.** SolidCraft 0.53 refuses `clear-data` from a listener and a
  workspace hook ("denied: ui.clear-data from listener"). They now overwrite the rows, each with
  all its columns, and blank the rows after them. They show at most 26 rows (more: the hint to
  press "Aktualisieren"); a small job took 600,000 to 700,000 of their 1,000,000 fuel.
- **At most 32 entries.** The tools and machines panels' "Aktualisieren", "Neu" and "Bearbeiten"
  run the jobs panel's `panel`, `panel-new` and `panel-open`; the event's `panel` says which list.
  Only "Werkzeug dazu" (`panel-machines-tool`) has an entry of its own.

FCam 0.45.2 adds the menu entry "FCam-Panels zeigen" (`panels`, also in the ribbon: Job →
Panels). It opens the jobs, tools and machines panels again and fills them. SolidCraft 0.53 has
no menu of its own to reopen a plugin panel the user closed; only the plugin can.

FCam 0.45.1 keeps SolidCraft's own panels in "Fertigung": the browser, history, the sketch
palette (lines and construction lines), the assistant, the parts list, the parts library and the
2D timeline. A plugin workspace shows only the app panels it names, and 0.44.0 named only the
browser, so a sketch drawn there had no palette.

FCam 0.45.0 adds two docked panels beside the jobs panel, also placed in "Fertigung":
- **FCam Werkzeuge** (`werkzeuge`) lists the tool library (`werkzeuge.fcam-tools.json`).
  "Neues Werkzeug" opens the `tool` form on the library with the lowest free number.
  "Bearbeiten" or a double click opens the form with the tool's values.
- **FCam Maschinen** (`maschinen`) lists the machine list (`maschinen.fcam-machines.json`), each
  machine with its tool set indented below it. "Neue Maschine" opens the `machine` form with a
  free name. "Werkzeug dazu" opens the `tool` form on the picked machine's tool set. "Bearbeiten"
  opens the machine's or the tool's form.

Both lists are files, and a listener or workspace hook gets no folder grant. So these panels
have no listener: "Aktualisieren" (the read entries `panel-tools`, `panel-machines`) fills them.
They are filled again after the `tool` or `machine` entry wrote their file, but not in a form's
preview. The panels never write a file themselves; changing and removing stay in the forms.
No toolpath or G-code changes.

FCam 0.44.0 adds the workspace "Fertigung" (`plugin:fcam/fertigung`, for part designs). It
is chosen in SolidCraft's workspace switcher beside Design and Render. Its ribbon holds every
FCam entry once:
- **Job:** `setup`, `machine`, `tool`.
- **Bohren:** `hole-pattern`, `model-holes`, `model-bore`.
- **Fräsen:** `model-face`, `rect`, `sketch`, `sketch-slot`, `sketch-edge`.
- **Ausgabe:** `job`, `preview`, `about`.

The jobs panel docks on the right and the browser stays. Entering runs the read entry `panel`
with `{"workspace": "fertigung"}`. It has the listener's budget (1 s, 1,000,000 fuel), so it
shows the rows FCam keeps ready and asks for the panel to be shown. It touches no file. No
toolpath or G-code changes. After updating the plugin, SolidCraft must be restarted before the
workspace is entered again.

FCam 0.43.11 stops the setup dialog from offering an orientation that Run refuses. The dialog
hook now fills in the setup's own orientation. On a setup with operations it locks
"Werkzeug kommt von" and "Bearbeitungsfläche anklicken" with the reason. The refusal at Run
names the orientation that was asked for.

FCam 0.43.9 widens how a setup's work zero is set. A new setup that names no zero now sits on
the stock: the corner where the machine's X and Y are lowest, at the top the tool comes from,
following the stock (in a turned setup that corner is found in the turned frame). A design
without a body keeps the model origin. Existing setups keep their zero. The new mode `per_axis`
("je Achse wahlweise") takes each axis on its own, from the stock's side (min, centre, max), the
model box's side, or a picked or typed number. Picking also takes the centre of a model circle
edge or of a bore or boss (its axis gives the two coordinates across it), and two edges of one
corner give that corner. A pick while the zero sits on a box sets only the picked axes, and the
others stay on the box. From 0.43.10 each axis also has its own pick field ("X anklicken", "Y anklicken",
"Z anklicken", `zero_pick_x` to `zero_pick_z`): whatever is picked there gives only that axis,
so an edge or a point sets just the one coordinate. The new selection field "Bearbeitungsfläche anklicken"
(`orientation_face`) sets the orientation from one planar face: the tool comes from the side
the face looks to. A slanted face is refused, because a 3-axis machine cannot reach it.
SolidCraft 0.53 gives a closed edge's length as its polyline, so a circle is recognised from
its start, its half-way point and a length within 1 %.

FCam 0.43.8 changes what the FCam-Fenster draws. By default the toolpath view follows the
active setup of the current job: it shows only that setup's toolpaths and switches with it.
Choosing "Show toolpaths" on another setup, "Hide toolpaths" or "Close toolpaths" stops the
following; the "Follow the active setup" box above the view turns it back on. The "Toolpaths"
box hides or shows all toolpaths of the setup at once, and the boxes below it still show or hide
single operations. Arrows along each cut, in 2D and 3D, mark the direction the tool travels
("Direction" box). The G-code is unchanged.

FCam 0.43.7 lets a smaller drill pre-drill holes found in the model (`model-holes`): a drill
smaller than the holes is planned with its own diameter and point (a through hole goes only as
far as that point needs), the program and the job's operation are named "… predrill D6 for holes
D8", and the reply carries `predrill: true` and a warning that the holes still need their drill or
a milling operation. A drill larger than the holes is refused, as it would cut them oversize.
FCam's own tool choice (a hole operation with no tool) never takes a smaller drill: it would only
pre-drill. Choosing the tool of an operation in the job (`job kind: tool`) renames an operation
FCam named ("… holes D…") after the drill and returns the warning; FCam-Fenster shows a reply's
`warnings` in the status line. Pinned in `model/tests.rs` (depths, names, refusal) and
`toolpick/tests.rs` (choice, job tool change, names).

FCam 0.43.6 adds new tools instead of replacing one. "Neues Werkzeug" opened the `tool` form
with its default number 1 and `define`, which replaces the tool under that number: in a library
that has a T1, every new tool replaced T1. The `tool` entry has a new action `add` ("Neu anlegen",
`number_free` in `src/job.rs`): a number used in the target (library, job or a machine's set) is
refused, naming the tool there and the lowest free number; `define` ("Anlegen / ändern") still
changes a tool in place. FCam-Fenster's "+ Neues Werkzeug" (tool window, job list, job tools and
machines) opens the form with `add` and the lowest free number (`model::new_tool_form`). Pinned
in `job/tests.rs`, `model/tests.rs` and the host case `tool-bibliothek`.

FCam-Fenster 0.43.5 offers the library's tools in a setup too: an operation's tool list and
"+ Neue Bearbeitung" show, below the setup's tools, "aus der Werkzeugbibliothek, in den Job:" the
library tools whose number neither the setup's machine nor the job uses yet (`model::from_library`,
tested; those not fitting the operation greyed). Choosing one copies it into the job and then
gives it to the operation, or opens the form with it. The two steps run as one chain in the
worker (`Request::Chain`): the second only when the first went through, against the design's
revision read again after it.

FCam-Fenster 0.43.4 shows the tool library in a window of its own ("Werkzeuge" in the toolbar,
or "Werkzeugfenster öffnen" where the library was in the job list): movable, resizable, folded up
with its title bar, with a search field and "In Job:", the job tools go into (by default the one
with the current setup). Each tool says how it stands there: "+ in den Job" when neither the job
nor its machine has its number (copies it, the existing `copy` action with one tool), "im Job" or
"in Maschine …" when it is there, and "im Job: …" with "Ersetzen" when that number holds another
tool (`model::in_job`, tested). Change, renumber, copy and remove stay on each row. Whether the
window is open is kept as `tools_window` in `fenster.json`.

FCam-Fenster 0.43.3 gives the toolpath view the whole middle of the window. The job list sits
beside it, docked left or right and resizable, or as a window of its own over the view, movable,
resizable and folded up with its title bar; "☰ Jobs" in the toolbar shows or hides it, and the
choice beside it says where it sits (`src/layout.rs`, kept in `fenster.json` as `list_place` and
`list_shown`). The program opens beside the view instead of below it. The window starts at
1280 × 820.

FCam 0.43.2 takes "Tiefe bis" picked on the height of the picked edges or of the sketch itself
as the floor, as it already did for picked faces: with "Oberkante bei" and "Oberkante Z" empty
the cut runs from the design's highest point down to that height (the base of a boss), instead of
being refused because the edges' height was taken as the top (`Flat::top_over` in `src/lib.rs`;
`sketch`, `sketch-slot` and model edges; not engraving). Such picks were refused before, so no
kept operation changes. A top that is given still refuses a bottom on it.

FCam 0.43.1 cuts every outline of picked model edges. Up to 0.43.0 the closed loops of picked
edges were made one region: the largest the outline, all others its islands, also loops beside
it, so a contour around a round and a rounded square boss cut only the larger one. Now a loop is
an island only when it lies inside another picked outline (`nest` in `src/edges.rs`), as the
`sketch` entry treats separate profiles; pinned in `edges/tests.rs`.

FCam 0.43.0 lets an open contour start where you say, and keeps the tool off the material by
default (`src/open_start.rs`):

- **"Start bei"** (`start_at`, on the `sketch` entry): click an edge near the end the cut is to
  begin at, or pick a sketch point. FCam keeps it as `start_x`/`start_y` (model mm), turns each
  open chain to begin at its end nearest that point, and cuts from there, whatever "Gleichlauf"
  says: left and right are seen in that cutting direction, and climb or conventional follows
  from the side (left: climb). The reply names `open_side` and `climb`. A point about as far
  from both ends is refused. Without a start an open chain runs as it was joined (from the
  first picked edge or curve) and "Gleichlauf" picks the direction, as before.
- **"Seite bei offener Kontur" `auto`** (the form's new default): for model edges, the side the
  vertical walls beside the edges face, where there is no material (`model.faces` normals point
  out of the part); walls facing both ways, or no planar vertical wall, are refused with a hint
  to choose left or right. A sketch has no material, so `auto` is left there. A field left out
  stays left, so operations kept from before plan the same program.

FCam 0.42.3 fixes an open contour of model edges that was refused on one side ("the tool
does not fit the open contour") although the tool fits: model edges are exact to about 1e-10 mm,
so a line running into the arc it touches turned by some 1e-11 rad, which was taken for a corner,
and on the closing side the two offsets only touched. A turn up to 1e-9 rad is now no corner
(`SMOOTH` in `fcam-core/src/open.rs`; pinned with the edges of a real notch in
`edges/tests.rs`). "Tiefe bis" refused as not below the top now names both heights as model Z
and says when "Oberkante bei" was left empty.

FCam 0.42.2 keeps the form's live preview away from files. SolidCraft 0.53 previews an edit
entry while its form is open: a dry run on a scratch copy of the design without the plugin's
folder grants, where a file read fails the whole preview ("Vorschau: FCam: permission denied:
files.read:cam"), even when FCam takes the error. FCam now asks `plugin.preview` at its first
file access in a run; in a preview it reads no file (an entry that needs the machine list, the
tool library or an old job file says that the preview cannot read it and Run will) and drops
its file writes with the scratch run. Run is unchanged.

FCam 0.39.2 fixes the dialogs of `setup`, `machine` and the operations: SolidCraft runs a dialog
hook on a scratch host without file grants, and a refused read of the machine list there failed
the whole run in the app ("permission denied"). The hook now reads no file at all; the machine
names it suggested in the dialog are gone there, FCam-Fenster still offers them. The manifest
names the oldest SolidCraft it needs (`"min_host_version": "0.50.0"`) and where its updates come
from (`"updates": {"github": "HansFel/CAM-Plugin"}`): SolidCraft looks for a GitHub release tagged
`v<version>` with the plugin zip attached.

The `sketch` entry also takes climb or conventional milling, a wall allowance, a ramp angle, an
arc lead radius and holding tabs (count, width, height) for an outside contour. A ramp follows its
lead; ramping with holding tabs is explicitly unsupported and refused rather than becoming a plunge.

A setup has a stock (`stock_kind`, "Rohteil"): the box round the model plus a margin (the default),
a fixed box, a round bar, a tube, the box of a body, or the stock of the preceding setup. A stock
other than the box round the model is checked to hold the whole part when the setup is written
and again before each program, naming the axis and the millimetres missing. A work zero can sit
on the stock's box (`stock_box`) and follow it. Job version 4 stores the stock; a job without one
reads as the box round the model.

A new job or a setup whose orientation is set turns the view to look from where the tool comes
(`+z`: from above, `-z`: from below, `+x`: from the right, and so on); `turn_view: false` leaves
the view as it is. The view is display only and never an undo step.

The `tool` entry also keeps a personal tool library in the `cam` folder
(`werkzeuge.fcam-tools.json`, `ziel: library`), and copies a tool from it into a job (`take`).
An operation that names a tool the job lacks takes it from the library. `model-holes` and
`model-bore` without a tool number choose one: the job's tools first, then the library's, each
tried by planning the operation; the first that plans is taken (drills by number, milling cutters
from the largest down). `action: list` shows the library with what each tool suits: holes of its
size in the model, holes it can mill on a helix, and the job's operations that plan with it.
`action: take_suitable` takes every suitable tool into the job, except one whose number the job
already uses for another tool.
A tool changed through the entry keeps what its fields do not set (description, shank, lengths,
holder; while its kind and diameter stay, also the plunge feed, stepdown, stepover and the cutting
data by material), so a form opened on it loses nothing; a machine keeps its rotary axis.

A corner-radius end mill (`kind: bull_nose`, "Eckradius" `corner_radius`, above 0 and at most half
the diameter) cuts contours, pockets, slots and facing like a flat end mill; the contour leaves a
fillet of its radius at the foot of the wall. Its face is flat only over D − 2r, so the stepover
of a pocket, a facing pass and a slot wider than the tool is at most that: the default is held
to it and a larger one is refused, because it would leave ridges standing on the floor. A cutter
without a flat face (r = D/2) may contour and cut slots as wide as itself, but not pocket or
face. The helix of `model-bore` still wants a flat end mill. Without a job the flat entries take
the same `corner_radius` beside `tool_diameter`.

Roughing and finishing are two operations of the job, each with its own tool. The roughing
contour or pocket (`rect`, `sketch`, model edges and faces) leaves `stock_to_leave` ("Aufmaß
Wand") on the walls and `floor_stock` ("Aufmaß Boden") on the floor: it stops that far above the
bottom. The finishing pass (`finish: true`, "Schlichtgang") goes to size: a contour as before, a
pocket first its floor at the bottom in one level, then every wall, islands too, along the
boundary in the given stepdowns (by default the whole depth in one). Both go straight down
into what the roughing cleared, so the stock left should be small. A finishing pass takes no
floor stock.
The program names it (`Rectangle pocket finish`).

`job` with `kind: post` writes the program into the `cam` folder: under `file` when it is given,
otherwise under the job's name (with the setup's when the job has several) and the ending of the
setup's control, such as `Platte.ngc` or `Platte Rückseite.h`. `save: false` only shows the program
and writes nothing, also when `file` is given (from 0.31; before, a given name was still written).
Without the folder (the dialog's preview has none) the program is still shown, and `file_note`
says why it was not written.

Beside a written program FCam (0.29 on) writes its setup sheet, `<program>.einrichteblatt.html`
(`Platte.einrichteblatt.html`), and names it in `sheet` (or says in `sheet_note` why it could not).
It is one printable HTML page, with no scripts, links or pictures, for the person at the machine:
the control, work offset and how the part lies; the zero in the model and, when the stock resolves,
on the stock (how far from each edge and below the top), the stock's size and its range in work
coordinates; the tools in the order the program changes to them with kind, diameter, flute length,
stick-out, holder, speed, feed and the deepest point each cuts; the operations in order, the skipped
ones crossed out, with their depth, stepdown, stock left, deepest point and estimated time, and the
whole program's time; how far the program moves on each axis; and how it read back against its
paths. A tool whose stick-out is shorter than its deepest cut below the stock's top is named under
"Hinweise". The sheet comes from the same planning as the program. It does not show clamps,
holders or collisions beyond FCam's own checks, and says so. `save: false` writes neither file.

Speed and feed in a job (0.29.1 on): an operation runs its tool at the tool's own spindle speed and
feed; where the tool has none, at what its cutting data for the setup's stock material give (the
library's own data for that material, else the starting tables), the spindle held to the slowest
top speed of the milling machines in `maschinen.fcam-machines.json` (a setup names no machine; the
feed follows the speed reached; without a list there is no limit). Only a tool without either, or a setup without a material, falls back to
the entry's default (F600, S12000 for milling). Up to 0.29.0 the material was not looked at, so a
library tool with cutting data by material only ran at that default. A tool with its own spindle
speed but no feed (0.31 on) gets the feed for that speed: n · flutes · fz for a milling tool, n · fz
for a drill, n · pitch for a tap; an impossible feed is refused on `feed`.

Changing a setup (0.31 on) keeps its control and work offset when the call leaves them out, and the
setup dialog starts with the setup's own values; `work_offset: 0` still removes the offset. An
operation's edit form carries its setup, and FCam refuses to apply it when another setup is current.

`sketch` (contour or pocket), `sketch-slot` and the engraving of `sketch-edge` also have
`depth_at` ("Tiefe bis"): one horizontal face, straight horizontal edge or sketch point picked on
the model is the cut's bottom, instead of a typed depth. The job records it as `bottom_z` (the
model Z), so the operation is planned again without the pick. A chamfer's depth comes from its
width, so a chamfer refuses a picked bottom.

Model edges picked for `sketch` are recorded with their numbers and their names from
`model.edges` (`edge_names`). When the job plans the operation again, the name decides: an edge
the changed model numbers differently is still found, and one the model no longer has is refused
by name, so another edge is never cut in its place. Jobs of FCam up to 0.20 have numbers only, and
the numbers still decide there; pick their edges again to record the names. A picked face is kept
by its name already.

An operation keeps the picks its fields came from (`picked`, job version 5). `job` with
`kind: edit` and `number` opens that operation's form in the app (`forms@0.1`) with its fields and
its picks; SolidCraft checks the picks against the model as it is now and marks the ones that no
longer fit. Apply replaces the operation in place, keeping its name, as one undo step; its setup
becomes the current one. A script changes an operation the same way by calling its entry with
`job` and `replace: N`; outside the app `edit` says so instead of opening a form.

The dialogs show only the fields that fit the choices made (`x-solidcraft-visible-when`,
SolidCraft 0.46): a contour's side, leads and tabs, a pocket's stepover, a chamfer's or an
engraving's sizes, a helix's or a thread's fields, the cone, thread and corner-radius sizes of
the tools that have them, the stock and zero fields of the chosen stock and zero, a plasma table's torch data,
and each job action's own fields. The conditions keep a field whenever the controlling choice is
left out, so a script that leaves out `kind`, or a setup that keeps its stock "as before", loses
none of its fields.

A dialog hook (`dialog@0.1`) adds what a condition cannot work out: in "Werkzeug" the starting feed
and spindle speed for the chosen material and tool, as defaults (exactly what the entry fills in
when they are left empty), and in each operation which tool its number is in the job, or that the
job lacks it. The hook only reads.

The commands have their own icons (`plugin/icons/`, packed as `fcam/icons/`), shown on SolidCraft's
ribbon, in the menus and in the dialog's header.

`scripts/package.ps1` builds the plugin package (`target/package/fcam-<version>.zip`, with `plugin.json`, `fcam.wasm` and the icons).
`scripts/package.ps1 -Test` then runs `solidcraft-cli plugin check` on the zip and
`plugin test target/package/fcam --require-cases`, which runs every case in `plugin/tests/` on the
real host (path of the CLI in `SOLIDCRAFT_CLI`, or on PATH). The fixtures are designs that build on
each other: `platte.sc` (a 100 × 60 × 10 plate, from `fixtures/platte.json` with
`solidcraft-cli run … --save`), then the design each of the cases `setup` (job "Platte"), `tool`
(T1), `tool-bohrer` (T2) and `rect` leaves, saved with `plugin test … --out DIR` as
`platte-job.sc`, `platte-werkzeug.sc`, `platte-bohrer.sc` and `platte-kontur.sc`, and
`job-maschine` (the job on the machine "Fräse" of `fixtures/cam`, whose folder is `Fräse`) as
`platte-maschine.sc`, which `job-post` writes. When the job format changes, rebuild them in that order.

Licence: MIT OR Apache-2.0. See `NOTICE.md` for where the code comes from.

FCam 0.49.6: the tools panel's filter fields "Ø ab", "Ø bis" and "Schneide ab" are text fields in
mm ("6", "6,5", empty: no limit). SolidCraft 0.54's panel number field draws the stored value
again while a change is on its way to the plugin, so each typed digit landed beside the old "0"
(typing 6 gave 60 or 06). Its text field keeps what is typed until the plugin's answer arrives.

FCam 0.49.7: the stock "Modellkasten + Zugabe" may take a margin per side ("Zugabe je Seite":
X−, X+, Y−, Y+, Z− and Z+ in model axes, `stock.sides` in the job); off, the margin all round
holds as before. The stock zero and so the program follow it. A new setup that names no work
offset gets G54 (`work_offset` 1, the form's default); setups saved before keep theirs, and 0
still leaves it to the control. plugin.json keeps 14 KiB free instead of 16: FCam has the host's
32 entries, so the rest only has to hold new fields.

FCam 0.49.8: the design-changed listener fits its 1,000,000 fuel again. SolidCraft starts the
plugin and asks `describe` on every call within that call's fuel; on top, `dialog::edits` searched
the whole embedded plugin.json (about 50 KiB) on every call. That grew with every field, and in
0.49.7 the listener needed about 1.14 million: after each change the app said "Die Erweiterung
konnte nach der Designänderung nicht aktualisiert werden", also after each key typed in the tools
filter. `edits` now knows the read entries by name (a test checks them against the manifest); the
listener needs about 870,000. `package.ps1 -Test` runs the listener and workspace cases again on a
copy limited to 1,000,000 fuel. Measured: starting the plugin about 220,000, `describe` about
250,000.

FCam 0.50.0: facing picked faces, and dog bones. `model-face` with planar faces picked (`faces`,
all at one height) faces only them instead of the body's box (`fcam_core::face_area`). Each edge
of a face is open where the part drops away beside it and closed where a wall rises (its other
face reaches above the face, read from `model.edges`): the tool runs radius plus overrun past an
open edge and keeps its edge on a wall, with a pass along every wall that also clears the wall's
foot where it meets an open edge. Every edge of the body above the face, and the box of every
other body reaching above it, is a keep-out (`keep_clear`, 1 mm by default, from other bodies):
lanes and rings are clipped where the tool would come nearer, and the reply lists where that
shortened the overrun (`shortened`, `warnings`). Clamps not modelled as bodies are unknown to
FCam. `finish_edges` adds one round along the outline, the tool inside it. Picking a body still
faces its whole top. `dogbone` on `sketch` (contours inside or outside, pockets, from sketches or
model edges and faces) relieves every inner corner of 10° to 150°: the tool goes out along the
bisector until its edge reaches the corner, and back. plugin.json keeps 13 KiB free.

FCam 0.50.1: faces picked at several heights are faced in one operation instead of being refused,
the faces of one height together and the heights from the highest down, each from `stock_top`
above to `depth` below its own faces (`levels` in the reply). A lower level stays off the walls
below the higher faces as off any wall. Host case `model-face-zwei-hoehen`.

FCam 0.50.2: "FCam Hilfe" opened nothing in the workspace "Fertigung": a plugin workspace holds
only the panels it places, and the help was not among them. It now docks on the right beside the
jobs, tools and machines (users who rearranged the workspace may need to restart SolidCraft). The
first row of the help's "Start" names the plugin's version.

FCam 0.50.3: the tools panel's filter fields took no input: SolidCraft hands a panel field's change to the
entry as its typed value, written as serde writes it (`{"text": "6"}`), and FCam expected the
plain text, refused every diameter as "keine Länge" and the field fell back. FCam now takes both
(`lists::plain`); the unit test and the host cases send the typed form.

FCam 0.50.4: a T-slot cutter opened from the tools or jobs panel was refused ("diese Werkzeugart hat
kein Formular"). The `tool` form now offers "T-Nutenfräser" with its neck (`shank_diameter`,
"Halsdurchmesser"), and a changed tool keeps its old neck only when the form gives none. A plasma
torch still opens in no tool form: the refusal now says its data is set in the dialog "Maschine".

FCam 0.51.0 needs SolidCraft 0.55.0 (`"min_host_version": "0.55.0"`) and uses two of its plugin
additions. The help panel declares `"initially_visible": false`: it no longer docks on every
start and opens when "FCam Hilfe" calls `show-panel`; the "Fertigung" workspace keeps its place.
The host takes the flag from plugin.json, not from `describe`, so FCam's `PanelSpec` carries it
only to compare the two. The `machine` form sets `"x-solidcraft-preview": false`: it changes only
the machine list in the `cam` folder, which the form's preview may not read, so its preview line
only ever said so. `tool` and `job` also change the design's job and keep their preview.
The `dogbone` option is now called "Eckenfreischnitt" in the form, the help and the refusals (was
"Hundeknochen"); the form names "Dogbone" in its description. The field name `dogbone` is unchanged,
so stored jobs and scripts keep working.

FCam 0.52.0: rest machining for pockets. `sketch` (pockets from sketches, model edges and faces)
and the script entry `pocket` take `rest_after`, "Restmaterial nach Ø": the diameter of a larger
tool that cleared the same pocket before. The pass then cuts only what that tool left, inner
corners and passages too narrow for it (`fcam_core::pocket_rest`). It keeps the pocket's rings and
cuts the stretches of them where the smaller tool's disc is not inside one of the larger tool's;
each stretch starts and ends where the larger tool cleared, so the tool goes down in the air. The
larger pocket must come first, as deep and with the same stock to leave on its walls. Refused: a
prior tool no larger than this one, a stepover above the tool's radius, together with the
finishing pass, and a pocket the larger tool left nothing in. Host case `sketch-restmaterial`.

FCam 0.52.1: "FCam Hilfe" showed only the entry's reply, never the help. Since 0.51.0 the help
panel declared `"initially_visible": false`; SolidCraft 0.55 then remembers its place in the
"Fertigung" workspace but gives it no section, and the `show-panel` that "FCam Hilfe" sends does
not open it there. The help docks from the start again, as up to 0.50.4, as a tab beside the jobs,
tools and machines; "FCam Hilfe" fills it and brings it up.
The design-changed listener fits its 1,000,000 fuel again on larger jobs: on a design with 17 rows
it needed about 1.23 million ("Die Erweiterung konnte nach der Designänderung nicht aktualisiert
werden … used all 1,000,000 fuel"), now about 770,000. Starting the plugin and `describe` take
about 500,000 of it, reading the kept rows about 100,000. `replace_rows` sorted the kept cells
into a map of their paths, about 3,000 fuel a cell; it now puts each cell straight into its row's
slot by the row number and key its path names (`slot_of`).
`package.ps1 -Test` now runs the listener and workspace cases on a copy limited to 900,000 fuel, 10 %
below the app's budget, and with a fourth case, `panel-listener-viele`: 25 rows (22 rectangle
contours), about the most the listener hands over, which needs about 845,000.

FCam 0.53.0: corners and the X direction picked on the model. In `setup`'s fields "X / Y / Z
anklicken" an edge now gives the end it was clicked near, so a corner of the part sets that axis of
the zero; SolidCraft lets a plugin's field pick edges, faces and sketch points but no vertex, and
an edge pick carries the point it was clicked at. Across the axis the end is the edge's own
coordinate, as before; a slanted or curved edge, refused before, now gives its end. A whole circle
still gives its centre, and an edge without a click point (a script) behaves as before.
New: "X-Richtung" (`x_axis`, `auto` or `+x` … `-z`) and "X-Richtung anklicken" (`x_axis_pick`): the
model direction the machine's X runs along, for a part turned on the table. A picked straight edge
along a model axis turns setup +X towards the end it was clicked near; Y follows as Z × X. With the
six tool directions that gives all 24 right-handed signed permutations (`turn::Frame`), so every
coordinate stays exact; slanted edges are refused, as is an X along the tool's axis. The job keeps
`x_axis` only when it differs from the orientation's own X (`Frame::new`). A setup with operations
keeps its X direction as it keeps its tool direction. The tree, the setup sheet and the program
header say "X entlang +Y des Modells". Host case `setup-x-richtung`.

FCam 0.54.0: one height scheme for every milling operation. "Aus Skizze" (contour and pocket, also
on model edges and faces), "Nut", "Fase / Gravur" and "Planen" now ask "Start bei" (`start`):
Rohteil-Oberkante (the default), Körper-Oberkante, Fläche / Skizzenebene, angeklickt or Z-Wert,
with "Versatz Start" (`start_offset`) above (+) or below (−) the first three; and "Ende bei"
(`end`): Fläche / Skizzenebene, angeklickt or Tiefe ab Start ("Planen" defaults to the face, the
others to the depth; a chamfer has no end, its depth comes from its width). The choices are
resolved each time the operation is planned (`heights::apply`), so a start at the stock's top
follows the stock: `job::fill` hands the setup's stock top in the turned frame to the plan
(`stock_top_z`), and an operation outside a job cannot start there. They become the fields the
entries already took (`top_z`, `bottom_z`, `top`, `depth`) and two new ones, `top_offset` (the top
that far above the operation's own plane) and `bottom_plane` (down to that plane), which the sketch
entries resolve against the sketch plane or the picked edges' height and "Planen" against each
face. "Planen" no longer has "Aufmaß oben" (`stock_top`; refused next to `start`). The app fills
the manifest's defaults into a script's call too, so a script now starts at the stock's top unless
it says `start` (the old "Planen" is `start: face`, `start_offset: 1`, `end: face`; the host cases
`model-face*` say so). An operation kept in a job without `start` plans exactly as before, and an
edit form opens it with the choices it planned with
(`heights::legacy_choices`; for "Planen" Start bei Fläche + `stock_top`, Tiefe ab Start
`stock_top + depth`). `top_at` and `depth_at` are now on all four entries. The manifest shares the
new fields through `$defs`; it leaves 11 KiB free instead of 13.
The dialog hook shows the result under „Ende bei“ (on a chamfer under „Start bei“), e.g. "Start
Z 2,5 (Rohteil-Oberkante +0,5) → Ende Z -0,5 (3 mm tiefer)". The hook never reads the model, so
it gives numbers only where the job alone does: a typed Z, or a stock with its own sizes (box,
round bar, tube: `stock::own_shape`, without the check against the model) and a zero that needs
no model; otherwise it names the choice ("Start Rohteil-Oberkante → Ende 2 mm tiefer").

FCam 0.54.1: "Planen" from the stock's top faces the whole stock. With picked faces it cleared
only their outline (overrun past open edges, inside at walls), so from the stock's top down to
the base of a part with bosses it cut pocket-like rings around them and left the stock outside
the face standing. Now `job::fill` also hands the setup's stock in XY to the plan (`stock_xy`,
`stock_area` for `model-face` with "Start bei Rohteil-Oberkante"), and each height of the picked
faces is faced over the whole stock rectangle, from the stock's top down to it. What stands higher
is an island the tool keeps out of, its inside included (`fcam_core::Island` in `FaceArea`, new):
every face of the body that faces up and reaches above the height, planar or curved
(`edges::islands_above`; a face whose edges do not close counts as their box), the tool's edge on
it, and other bodies `keep_clear` away. Without a picked face the body's top is faced over the
stock rectangle instead of the body's box. The other starts keep facing the faces' outline.
Host case `model-face-rohteil-flaeche`.

FCam 0.55.0 needs SolidCraft 0.59.0 (`"min_host_version": "0.59.0"`) and uses three of its plugin
changes. The help panel starts hidden again (`"initially_visible": false`) and opens when
„FCam Hilfe“ calls `show-panel`: SolidCraft 0.55 kept a hidden panel that the workspace placed
closed for good, so FCam 0.52.1 to 0.54.1 docked the help from the start, and 0.59 fixed that
together with the zero-height section a newly docked panel got (upstream #26946, both reported
from FCam). The tools, machines and help panels declare the height they open at
(`"default_height"`, upstream #27293/#27406/#27463): 220, 180 and 260 points instead of the host's
320, so the jobs panel gets the most of the right column. Like `initially_visible`, the host
takes the height from plugin.json, not from `describe`; `PanelSpec` mirrors it, and the manifest
test checks that both say the same. SolidCraft 0.59 takes a plugin.json of up to 128 KiB instead
of 64 KiB (upstream #28774): the size tests use the new cap and keep a quarter of it free
(plugin.json is 54 KB). The help, the manifest's description and the README name 0.59.
`scripts\package.ps1 -Test` reads plugin.json as UTF-8 for the listener's limited copy: Windows
PowerShell read it as ANSI, so the copy's ribbon said "FrÃ¤sen" and SolidCraft 0.59 refused it as
different from `describe`. The 0.59 CLI also names the failed cases on stderr, which no longer
stops the script.
