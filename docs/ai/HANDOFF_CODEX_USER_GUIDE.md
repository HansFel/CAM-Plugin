# Handoff to Codex: T3, the user guide

**From:** Claude, 2026-11-29. **For:** Codex, after T2 (`HANDOFF_CODEX_PLUGIN_ENGLISH.md`).
**Review afterwards:** Mistral (R3, findings only).

## Where

Same worktree as T2 (`C:\dev\fcam-plugin-english`, branch `codex/plugin-english`), after T2 is
committed, so the guide uses the final English names of forms, fields and messages.

## Who reads it

Machinists and makers who use SolidCraft and want CAM in it. They may read it through a machine
translation, so: short sentences, one term per thing (the term table in the T2 handoff), no
idioms, numbered steps, every field named exactly as the form shows it.

## What to write (`docs/guide/`, Markdown, English)

1. `README.md` — what FCam is and is not (2.5D milling and plasma; not 3D surfacing; not
   affiliated with SolidCraft), the safety notice (link `SAFETY.md` in the repo root, which
   Claude writes in T4), and a table of contents.
2. `install.md` — SolidCraft version needed (`min_host_version` in `plugin/plugin.json`),
   installing the zip, the `cam` folder grant and what FCam keeps there (machine list, tool
   library, programs, setup sheets), updates from GitHub releases, FCam-Fenster (download, start,
   "Let AI agents connect" in SolidCraft's preferences).
3. `first-part.md` — a complete walk-through: a plate with a pocket and holes, new job, setup
   (work zero, stock, control), tools, operations, preview, the program and its setup sheet, what
   to check before running it on the machine.
4. One page per area: `jobs-and-setups.md`, `tools.md` (job tools, machine tool sets, library,
   copy, renumber), `machines.md` (travel, spindle, program folder, ending, plasma), `operations.md`
   (every entry with its fields and what each does), `programs.md` (posts, setup sheet, read-back
   check, where files go), `fenster.md` (the window: tree, actions, toolpath view, simulation,
   program panel, language choice).
5. `troubleshooting.md` — the messages users meet most (grep the English catalog for `refuse`
   reasons in the dialog paths), each with cause and fix; and the known limits (forms in
   English only; the dialog hook reads no files, so the forms do not list machines).

Source of truth: the code, `plugin/plugin.json`, the tests and `README.md`. Do not describe a
feature you cannot find there. Screenshots: leave `<!-- screenshot: ... -->` markers; the
maintainer adds them.

## Done means

- Every entry of `plugin/plugin.json` and every action of FCam-Fenster is covered.
- Links between the pages work (`rg -n "\]\(" docs/guide`).
- `docs/ai/TASKS.md` T3 set to "review", with the commit.
