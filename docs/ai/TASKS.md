# Task board

Goal of this round: make FCam ready to be published (multilingual, English base, user guide,
project goals and legal pages). Reserve a task by filling in owner, branch and date.

| ID | Task | Owner | Branch / folder | Status |
| --- | --- | --- | --- | --- |
| T1 | FCam-Fenster multilingual: English source text in the code, `locales/de.json`; language "automatic" = SolidCraft's language, else the system's, else English; choice in the window | Claude | `kimi/fcam-0.33-simulation` in `C:\dev\fcam-simulation` | review (0.39.5, 2026-11-29); sending `lang` to the plugin follows T2 |
| T2 | Plugin in English: manifest, messages, replies; German kept as a catalog for FCam-Fenster's `lang` | Codex | `codex/plugin-english` in `C:\dev\fcam-plugin-english` | open — `HANDOFF_CODEX_PLUGIN_ENGLISH.md` |
| T3 | User guide in English (`docs/guide/`), for people installing and using the plugin | Codex | after T2, same worktree | open — `HANDOFF_CODEX_USER_GUIDE.md` |
| T4 | Repo pages: project goals, safety notice and disclaimer, imprint template, contributing | Claude (drafts) | main worktree | review (2026-11-29): `GOALS.md`, `SAFETY.md`, `DISCLAIMER.md`, `IMPRINT.md` (template, maintainer fills in), `CONTRIBUTING.md` |
| T5 | FCam-Fenster in a calmer, professional CAD look (own theme, IBM Plex fonts, neutral cards, toolbar and status bar); FCam's own design, not SolidCraft's brand material | Claude | `kimi/fcam-0.33-simulation` in `C:\dev\fcam-simulation` | review (2026-11-30, FCam 0.39.6): `src/style.rs`, neutral cards in `palette.rs`, top and status bar in `app.rs` |
| T6 | Facing strategies (zigzag, one-way, spiral in/out) and directions (X, Y, angle); pocket "Bohrungen überfräsen" (only inner circles over a model bore down to the floor); "Oberkante bei" (`top_at`, the cut's top picked on the model) | Claude | `kimi/fcam-0.33-simulation` in `C:\dev\fcam-simulation` | review (2026-12-01, FCam 0.40.0). Touches `plugin/plugin.json` and German refusal texts in `selection.rs`: T2 (plugin English) must merge these new fields and texts |
| T7 | FCam as a docked SolidCraft panel and "Fertigung" workspace (SolidCraft 0.53, `ui@0.1`, listeners, `forms.open` from the table); FCam-Fenster keeps simulation and G-code view | Claude | `kimi/fcam-0.33-simulation` in `C:\dev\fcam-simulation` | plan approved (2026-12-01): `docs/ai/PLAN_FCAM_PANEL.md`. P1 done (FCam 0.41.0, committed). P2 in review (FCam 0.42.0: jobs table and toolbar, `src/panel/jobs.rs`, entries `panel*`; texts German, T2 translates them) |
| R1 | Review T1 (missing catalog keys, untranslated strings, wrong German/English) | Mistral | read-only | open |
| R2 | Review T2 (meaning kept in every message, tests, manifest) | Mistral | read-only | waits for T2 |
| R3 | Review T3 and T4 (clarity for new users; legal pages complete, no personal data) | Mistral | read-only | T4 part open now; T3 part waits for T3 |

Order: T1 and T2 run in parallel in separate worktrees. T1 then switches FCam-Fenster to send
`lang` once T2 is merged. T3 starts when T2's English terms are settled.

Merge: the maintainer decides. No push, tag or release without the maintainer's word.
