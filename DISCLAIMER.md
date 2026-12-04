# Disclaimer and legal notes

> These notes are written in good faith by the project and are **not legal advice**. Where they
> differ from the licence texts, the licences (`LICENSE-MIT`, `LICENSE-APACHE`) apply.

## No warranty, use at your own risk

FCam is free software under the MIT licence or the Apache License 2.0, at your choice. It is
provided **"as is", without warranty of any kind**, express or implied, including fitness for a
particular purpose. To the extent permitted by applicable law, the authors and contributors are
not liable for any damage arising from its use, in particular damage to machines, tools,
workpieces, property or persons caused by programs FCam generates.

Liability that cannot be excluded by law (for example for intent or gross negligence, or for
injury to life, body or health where mandatory law applies) remains unaffected.

FCam is a tool for people who know how to run a CNC machine safely. Read `SAFETY.md` before you
use any program FCam writes.

## Not affiliated

FCam is an independent project. It is **not part of SolidCraft** and is not affiliated with,
endorsed by or supported by the SolidCraft maintainers. Please report problems with FCam to this
project, not to SolidCraft.

## Trademarks

Names of products, controls and companies (for example SolidCraft, LinuxCNC, Fanuc, Heidenhain,
GRBL) belong to their owners. They are used only to say what FCam works with; no endorsement is
implied.

## Third-party code

Code and artwork taken from other projects, and their licences, are listed in `NOTICE.md`.

## Privacy

- The FCam plugin runs inside SolidCraft's sandbox. It reads and writes only the folders that
  SolidCraft grants it (the design's `cam` folder). It sends nothing over the network.
- FCam-Fenster talks only to the SolidCraft running on the same computer, over its local control
  channel. It writes programs and setup sheets into the folder you give a machine, and it stores
  your language choice in a settings file in your user profile
  (`%APPDATA%\FCam\fenster.json` on Windows, `~/.config/fcam/fenster.json` elsewhere).
- FCam collects no telemetry and has no user accounts.
- Update checks for the plugin, if you enable them, are done by SolidCraft against the project's
  GitHub releases; GitHub's own privacy terms apply to that.

## Imprint

If the project is published in a way that legally needs an imprint (provider identification),
the maintainer fills in `IMPRINT.md`.
