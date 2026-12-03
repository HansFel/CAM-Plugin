# Plan: FCam as a docked panel and workspace in SolidCraft

Status: plan (2026-12-01). It needs the maintainer's approval before work starts. Task row: T7 in
`TASKS.md`.

## Goal

Manage FCam jobs inside SolidCraft, with no second window:

- a docked **FCam panel** that lists jobs, setups, operations and tools, and edits them;
- an **FCam workspace** ("Fertigung") whose ribbon holds the operation entries;
- the panel stays current while the model changes.

FCam-Fenster stays for what SolidCraft cannot show yet: the material-removal simulation, the
toolpath view and the G-code viewer.

## What SolidCraft 0.53.0 offers (`craft:plugin@0.2.0`)

- World `panel-dialog-plugin`: `command-plugin`, plus `import ui`, `export ui-provider` and
  `dialog-provider`. Capability `ui@0.1`. Manifest: `runtime.ui {ui_version, panels, workspaces}`.
- Widgets: group, tabs, split, toolbar, button, form, item-list, item-tree, table, chart, text,
  progress, empty-state. **Trees and charts draw only a placeholder for now.**
- Tables: `bind`, `row_id`, `columns`, `select`, `on_select`, `on_edit`. A row's `indent` (0–8)
  shows nesting, which is how the job hierarchy is shown until trees draw. Data goes in through
  `ui.set-data(panel, [datum{path, value}])` with typed scalars; there are also `clear-data` and
  `show-panel`.
- Panel events run ordinary `fcam.<entry>` commands with
  `{"panel","event","path","row","value"}`. A button carries the last selected row.
- `forms@0.1`: `forms.open(entry, params)` opens an entry's normal form with stored values. This
  is how a stored operation is edited from the table (`on_edit`).
- Workspaces: at most 2 per plugin. Each has `ribbon` (at most 6 tabs and 60 entries),
  `panels` per zone, `builtin_panels` (for example `browser`) and `on_enter`/`on_exit` read
  entries with a 1 s budget.
- Listeners: `runtime.listeners: [{"entry": "...", "on": ["design.changed"]}]` with
  `design@0.1`. The entry must be a read entry. Calls are coalesced to about 10 per second.
  Each call gets 100 ms, 16 MiB of memory and 1,000,000 fuel. Listeners run only while the
  panel or workspace is open.
- Limits: 8 panels per plugin, 512 widgets per layout, 1 MiB of data per panel, 100,000 rows.
  A layout may live in its own file (`"layout": {"file": "layouts/jobs.json"}`, at most
  256 KiB).
- `ui_version: 2` (the UI kit's own controls) is a preview and works only from `plugin.json`.
  FCam stays on version 1.

## Phases

Each phase ends green (fmt, clippy, workspace tests, `package.ps1 -Test` against the 0.53 CLI)
and with its own version bump.

### P1 — Base: WIT 0.53 and the `ui@0.1` capability (FCam 0.41.0)

- Replace `crates/fcam-plugin/wit/plugin.wit` with the v0.53.0 text and target the world
  `panel-dialog-plugin`.
- Add `ui@0.1` to `capabilities`. Implement `ui-provider.describe` so it returns exactly the
  layout in `plugin.json`.
- Extend the `Host` trait and `testhost.rs` with `set_data`, `clear_data` and `show_panel`, so
  that entry tests can see what a panel receives.
- No visible change yet, apart from an empty FCam panel under View.
- Minimum SolidCraft version: 0.53.0. Say so in the README and `min_app_version`.

### P2 — Jobs panel (FCam 0.42.0)

- One table, `jobs`, with indented rows: Job → Setup → Operation, and the setup's tools as
  rows below their setup. Columns: Name, Art, Werkzeug, Tiefe, Status (skipped, error, OK).
- Row ids are stable paths (`job/<job>/setup/<i>/op/<n>`), so a selection survives a refresh.
- Toolbar buttons, each a small new edit entry that takes the selected row:
  New job (`setup` form), New operation (menu of the operation entries), Skip/Use, Up, Down,
  Remove, Write program (`job`), Preview (`preview`).
- `on_edit` on an operation row runs `panel-edit`, which calls
  `forms.open(<entry>, <stored params>)` with `form_guard`, so the normal form opens with the
  stored values. `on_select` only remembers the row.
- Edits go through the existing job document code (`job.rs`) with the design token
  (`expected_design`), so a stale panel is refused with `stale_revision` and never writes over
  newer data.
- Refresh: every edit entry ends with `ui.set-data` for the jobs table. The data comes from a
  shared `panel::rows(&JobDocument)`, which `overview` uses as well.

### P3 — Live refresh (FCam 0.42.1, done differently than planned)

- Planned: the listener reads FCam's document and builds the rows. Measured with SolidCraft
  0.53, that does not fit: a listener gets 1,000,000 fuel, reading the document costs about 180
  fuel a byte and a row about 40,000, and the host's `describe` call alone took 3.6 million.
- Done instead: every FCam entry that changes FCam's data refreshes the panel itself and keeps
  the rows as the cache file `panel` (same undo step). The listener (entry `panel` with
  `{"design": ...}`) only hands those cells over after checking the document's length; without
  a fitting file, or with more than 300 cells, it shows a one-row hint to press "Aktualisieren".
  `describe` is built in code. See README, FCam 0.42.1.
- Plan status ("neu planen") is not shown yet: it would need the last planning result stored
  per operation. Left for later.

### P4 — FCam workspace "Fertigung" (FCam 0.44.0; 0.43.0 went to the open contour's start point)

- Workspace `fcam` with `builtin_panels: ["browser"]` and the jobs panel docked on the right.
- Ribbon tabs (at most 6): Job (setup, machine, tool, job, preview), Bohren (hole-pattern,
  model-holes, model-bore), Fräsen (model-face, rect, sketch, sketch-slot, sketch-edge),
  Ausgabe (job, preview, about).
- `on_enter` shows the panel and refreshes it. `on_exit` does nothing (1 s budget, read only).
- Done in FCam 0.44.0, in review. Each entry appears once in the ribbon: Job (setup, machine,
  tool), Bohren (hole-pattern, model-holes, model-bore), Fräsen (model-face, rect, sketch,
  sketch-slot, sketch-edge), Ausgabe (job, preview, about). The icon is the app's `cam` and the
  workspace applies to part designs. `on_enter` is the `panel` entry, which takes the cached
  path like the listener. The 0.53 CLI's `plugin check` validates the workspace: a wrong ribbon
  entry is refused.

### P5 — More panels (FCam 0.45.0)

- Werkzeuge: the tool library as a table, with `on_edit` → `forms.open("tool", …)`.
- Maschinen: the machine list, with `on_edit` → `forms.open("machine", …)`.
- Both stay within 8 panels and read files only from edit entries, never from a listener or a
  hook (no file grants there).
- Done in FCam 0.45.0, in review: `src/panel/lists.rs`. Werkzeuge lists the library; Maschinen lists
  the machines with their tool sets indented. Toolbars: Aktualisieren, Neu, Bearbeiten (Maschinen also
  "Werkzeug dazu"). No listener: the read entries `panel-tools` / `panel-machines` fill them, and
  `execute_with` refreshes them after a run wrote their file. Both dock right in "Fertigung".
  Removing stays in the forms; the panels write no file.

### P6 — The role of FCam-Fenster

- FCam-Fenster keeps the simulation, the toolpath view and the G-code viewer. Its job tree
  becomes read only, with a hint pointing to the panel, once P2 is in use.
- It is dropped only when SolidCraft gives plugins viewport overlays or drawn charts. That is not
  planned in this round.

## Safety

- Panels only change how jobs are edited. Toolpaths and G-code come from the same `fcam-core`
  code as before, and no motion code changes in P1–P5.
- Reordering, skipping and removing operations change the program. Each of these entries gets a
  test that pins the resulting operation order in the written program.
- "Write program" from the panel runs the same `job` entry, with the same checks and the same
  simulation report.

## Tests

- Guard test: the panel layout in `plugin.json` is valid, stays within the limits and names only
  existing entries; `describe()` equals the manifest.
- Entry tests on `testhost` for each panel event (select, edit, buttons), including a stale
  design token.
- Listener test: `panel-refresh` makes no file reads and no edits, and its timing stays under the
  budget.
- `plugin/tests/` cases for the new entries, run with `package.ps1 -Test` against the 0.53 CLI.
- Manual: install in SolidCraft 0.53, open the workspace, edit an operation from the table, undo,
  and check the refresh.

## Risks and open points

- Trees and charts are placeholders, so the hierarchy is an indented table until trees draw.
- `ui@0.1` is 0.x, and a later SolidCraft may change it. FCam then has to follow, and users must
  update both together.
- A plugin update needs a SolidCraft restart, so testing iterations are slower than with
  FCam-Fenster.
- Coordination with T2 (plugin in English): the panel's column titles and button texts are new
  user-visible strings. They should be written in English with the German catalog from the
  start, or T2 merges them. Decide before P2.
- Open: whether the panel should send `lang` (as FCam-Fenster will) or follow SolidCraft's
  language directly.
