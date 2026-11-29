# Contributing to FCam

Thank you for helping. FCam writes G-code for real machines, so the rules below put safety and
tests first.

## Reporting problems

Open an issue on the project's GitHub page. Please give:

- the FCam version (FCam's `about` entry or FCam-Fenster's title bar) and the SolidCraft version,
- what you did, what you expected and what happened,
- for a toolpath or G-code problem: the design (`.sc`), the operation's settings, the machine and
  tool, and the program FCam wrote.

**A program that moves differently from its toolpaths or the simulation is a safety problem.**
Mark the issue as such; it is fixed first. See `SAFETY.md`.

Please report problems with SolidCraft itself to SolidCraft, not here.

## Changing code

1. Read `README.md` and `AGENTS.md` (the rules there apply to people too).
2. One topic per pull request. Keep it small.
3. **A change that can alter a toolpath or a program needs a test that pins the motion** (the
   coordinates, depths and feeds), not only the text of the program.
4. Code, comments, identifiers and commit messages in English.
5. FCam-Fenster's UI text goes through `t!("…")` with the English text; add the translation to
   every `crates/fcam-fenster/locales/<lang>.json`. A test fails for a missing one.
6. Run before you open the pull request:

   ```powershell
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```

   With a SolidCraft CLI at hand, also run the plugin's host tests:

   ```powershell
   $env:SOLIDCRAFT_CLI = '<path to solidcraft-cli>'
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -Test
   ```

7. Every new plugin entry needs a test case in `plugin/tests/`.

## Translations

Translations of FCam-Fenster are welcome. Copy `crates/fcam-fenster/locales/de.json` to
`<language code>.json`, translate the values (keep the keys and the `{placeholders}`), add the
language to `LANGUAGES` in `crates/fcam-fenster/src/i18n.rs`, and run `cargo test -p fcam-fenster`.

## Licence of contributions

FCam is under MIT OR Apache-2.0. Unless you say otherwise, any contribution you submit is
dual-licensed under the same terms, without additional terms or conditions (Apache-2.0, section
5). Only contribute code you wrote yourself or may contribute under these licences, and name its
source in `NOTICE.md` if it comes from elsewhere.

## Conduct

Be friendly and factual. Criticise code, not people.
