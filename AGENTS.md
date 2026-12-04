# FCam: rules for agents

FCam is a 2.5D CAM plugin for SolidCraft (`crates/fcam-plugin`, a WASM component, manifest
`plugin/plugin.json`), its toolpath and G-code core (`crates/fcam-core`), and FCam-Fenster
(`crates/fcam-fenster`), a native egui window that drives the running SolidCraft over its
control channel. Generated G-code moves a real machine: **safety-critical**. A change that can
alter a toolpath or a program needs a test that pins the motion, not only the text.

## Work

- Read `README.md` and the task board `docs/ai/TASKS.md` first. Reserve your task there (owner,
  branch, date) before you start, and update it when you hand over. `docs/ai/` (task board,
  handoffs, reviews) is the maintainer's local working folder: git ignores it, it is not published.
- One task per branch. Codex works in its own worktree (see the task's handoff file), never in
  `C:\dev\fcam-simulation` while another agent works there.
- Do not revert uncommitted changes you did not make. Do not push, tag, publish a release or open
  a pull request unless the maintainer asks for it in so many words.
- Review agents (Mistral) only report findings, in `docs/ai/reviews/`; they never edit code.
- Never write personal data (names, addresses, e-mail, phone) into the repo unless the maintainer
  gives it for that purpose. Use `<PLACEHOLDER>` markers instead.

## Language

- Code, comments, identifiers, commit messages from now on, `README.md` and the user guide:
  **English**.
- FCam-Fenster's UI text is English in the code, always through `t!("…")` (or `n!("…")` in a
  `const`, shown with `i18n::tr`); `crates/fcam-fenster/locales/<lang>.json` maps each English text
  to its translation. The test `every_catalog_translates_exactly_the_texts_of_the_code...` fails
  for a text without translation, so add the German with every new or changed text.
- The plugin speaks English (manifest titles, descriptions, messages). See
  the local `docs/ai/HANDOFF_CODEX_PLUGIN_ENGLISH.md` for the plan to localise its messages.

## Verification (before every handoff)

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
$env:SOLIDCRAFT_CLI = 'C:\dev\SolidCraft-aktuell\solidcraft-cli.exe'
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Test
git diff --check
```

`package.ps1 -Test` runs `solidcraft-cli plugin check` on the zip and
`plugin test target\package\fcam --require-cases` (every entry needs a case in `plugin/tests/`).
If you cannot run a step, say so in the handoff.

- A running `target\release\fcam-fenster.exe` is locked: move it aside
  (`fcam-fenster.altN.exe`) before `cargo build --release -p fcam-fenster`.
- SolidCraft gives a dialog hook no file grants: never read files from a hook (see `NoFiles` in
  `crates/fcam-plugin/src/dialog.rs`).

## Versions

Every change the maintainer installs bumps the version in `Cargo.toml` (workspace) and
`plugin/plugin.json` together, with a paragraph in `docs/HISTORY.md` saying what changed.
