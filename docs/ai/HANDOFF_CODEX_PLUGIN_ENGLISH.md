# Handoff to Codex: T2, the plugin in English

**From:** Claude, 2026-11-29. **For:** Codex. **Review afterwards:** Mistral (R2, findings only).

## Where to work

- Worktree `C:\dev\fcam-plugin-english`, branch `codex/plugin-english` (made from
  `kimi/fcam-0.33-simulation` at the commit that added this file). Work only there.
- Claude works at the same time in `C:\dev\fcam-simulation` on FCam-Fenster (T1,
  `crates/fcam-fenster/**`). **Do not touch `crates/fcam-fenster/`**, except the one `lang` change
  described under "Fenster side" below, and only after asking in `docs/ai/TASKS.md`.
- Read `AGENTS.md` and `README.md` first. Commit locally on your branch; no push.

## Why

The project goes public. SolidCraft's plugin manifest has one language only (no localised titles
in SolidCraft 0.50/0.51), and the plugin is not told the app's language. So the plugin's base
language becomes English: the SolidCraft forms and every message are English. German stays
available for FCam-Fenster, which can say which language it shows.

## What to do

1. **Manifest `plugin/plugin.json`**: every `name` of a slot (menu/ribbon), `title`,
   `description`, `oneOf` title and section name (`x-solidcraft-section`) in English. Keep every
   `const`, field key, entry name and enum value exactly as it is: jobs saved in designs and the
   window depend on them. Use one consistent term list (see "Terms").
2. **Messages**: every user-visible text the plugin makes — `refuse(...)` reasons, `EntryError`
   reasons, notes (`file_note`, `sheet_note`, `machine_note`, ...), tree lines, summaries,
   hints of the dialog hook, the setup sheet (`crates/fcam-plugin/src/sheet.rs`) — in English.
   About 600 strings across `crates/fcam-plugin/src/**`.
3. **Catalog for German**: put the texts in a catalog, `crates/fcam-plugin/locales/en.json` and
   `de.json` (embedded with `include_str!`), keys in `snake_case` grouped by module, with
   `{name}` placeholders. The German text is today's German text, unchanged. A small module
   `i18n.rs`: the language of the current call, `t(key)` and `t_with(key, &[("name", value)])`,
   English when a key or a language is missing. A test checks that both files have the same keys
   and the same placeholders per key.
4. **Choosing the language**: every entry takes an optional, undeclared parameter `lang`
   (`"en"`, `"de"`; anything else: English). Every entry schema has
   `"additionalProperties": true`, so the host passes it; strip it in `execute_with`
   (`crates/fcam-plugin/src/lib.rs`) **before** the inputs are parsed (they use
   `deny_unknown_fields`) and set the call's language from it. Do not declare `lang` in the
   manifest: it would show as a field in SolidCraft's dialog. Check with
   `solidcraft-cli plugin test` that an undeclared `lang` really reaches the plugin; if the host
   refuses it, stop and write that into this file instead of declaring it.
5. **Tests**: today's tests assert German texts. Make them pass in English, and keep a handful
   with `lang: "de"` that assert the German text, so both catalogs stay used. Add host cases in
   `plugin/tests/` where useful; `plugin test --require-cases` must stay green.
6. **Version**: bump to the next patch version in `Cargo.toml` and `plugin/plugin.json` and add an
   English README paragraph. Note in the README that the SolidCraft forms are English until
   SolidCraft supports localised manifests.

## Terms (keep them the same everywhere)

| German | English |
| --- | --- |
| Job | job |
| Aufspannung | setup |
| Bearbeitung | operation |
| Werkzeug / Werkzeugsatz / Werkzeugbibliothek | tool / tool set / tool library |
| Maschine / Maschinenliste | machine / machine list |
| Rohteil | stock |
| Nullpunkt / Nullpunktspeicher | work zero / work offset |
| Steuerung | control (post) |
| Programm / Programmordner | program / program folder |
| Einrichteblatt | setup sheet |
| Kontur / Tasche / Nut / Fase / Gravur | contour / pocket / slot / chamfer / engraving |
| Planfräsen | facing |
| Zustellung / seitliche Zustellung | stepdown / stepover |
| Aufmaß | stock to leave |
| Haltestege | holding tabs |
| Bohrbild / Tieflochbohren | hole pattern / peck drilling |
| Gewinde / Gewindefräsen | thread / thread milling |
| Vorschub / Drehzahl | feed / spindle speed |
| Eilgang | rapid |
| überspringen | skip |
| Nummer ändern | renumber |

## Fenster side (after your branch is merged; Claude does it)

FCam-Fenster will add `"lang": "<its language>"` to every call. Nothing to do for you there;
just keep the parameter name `lang`.

## Done means

- No German text left in `crates/fcam-plugin/src/**` outside `locales/de.json` and German test
  assertions (`rg -n "[äöüÄÖÜß]" crates/fcam-plugin/src` shows only tests).
- All checks in `AGENTS.md` green; host test count unchanged or higher.
- `docs/ai/TASKS.md` T2 set to "review", with the commit, and a short note here: what changed,
  what you could not do, open questions.
