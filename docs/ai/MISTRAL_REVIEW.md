# Review tasks for Mistral

Mistral reviews read-only and writes findings only, one Markdown file per review in
`docs/ai/reviews/` (`R<n>-<yyyymmdd>.md`): each finding with file, line, what is wrong, why it
matters, a suggested fix. Mistral never edits code or docs. Start it on this repo with the
reviewer GUI (`C:\Users\HTFel\OneDrive\Mistral\start_agro_mistral_reviewer.ps1`) and point it at
the folder named per task. Put the task text below into the review prompt.

## R1 — FCam-Fenster multilingual (T1), folder `C:\dev\fcam-simulation`

- Every user-visible string of `crates/fcam-fenster/src/**` comes from
  `crates/fcam-fenster/locales/*.json`; list literal German or English UI text still in code.
- English is the source text in the code; `de.json` maps it to German. List German entries whose
  meaning differs from the English, and English that is unclear or inconsistent.
- English: natural, consistent with the term table in `HANDOFF_CODEX_PLUGIN_ENGLISH.md`; German
  unchanged in meaning from before.
- Language choice: "automatic" follows SolidCraft's language, else the system's, else English;
  check the code path and the case of an unreadable SolidCraft settings file.

## R2 — Plugin in English (T2), folder `C:\dev\fcam-plugin-english`

- Every message kept its meaning in English (compare with the German in `locales/de.json`),
  especially safety-relevant ones (depths, travel limits, tool checks, read-back).
- No `const`/enum value or field key of `plugin/plugin.json` changed.
- Tests still check behaviour, not only text; list tests weakened by the change.

## R3 — User guide and repo pages (T3, T4)

- A new user can install FCam and make a first program with `docs/guide/` alone; list gaps.
- Safety notice, disclaimer, imprint template, goals: complete and clear; **no personal data**
  (names, addresses, e-mail) except where the maintainer filled in a placeholder.
- Statements match the code (no promised feature that does not exist).
