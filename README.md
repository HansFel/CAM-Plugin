# FCam

2.5D CAM for SolidCraft, written from scratch: contour, pocket, facing, slot, drilling and
tapping, helix and thread milling, plasma cutting, holding tabs and lead-ins. Programs are posted
for LinuxCNC (and other controls as data) and read back against the toolpaths they were written
from.

FCam is meant to run as a SolidCraft plugin (`craft:plugin`, RFC 0002/0015). It is an independent
project, **not affiliated with or endorsed by the SolidCraft maintainers**; see
<https://github.com/tangency-labs/solidcraft> for SolidCraft itself.

| Crate | What it is |
|---|---|
| `fcam-geom` | 2D profile, arc-fitting and vector helpers on solidcore's record types, no kernel |
| `fcam-core` | tools, toolpaths, posts, G-code read-back, height-field simulation |
| `fcam-plugin` | the `craft:plugin@0.1.0` command plugin: the dialog's entries `about`, `rect` (a contour or a pocket by `kind`), `hole-pattern`, and from the open design `model-holes`, `model-face` and `sketch` (a contour or a pocket by `kind`); scripts may also call `contour`, `pocket`, `drill` and the old names `rect-contour`, `rect-pocket`, `sketch-pocket` and `sketch-contour` |

Every entry takes its shape in work coordinates (mm) and returns the posted G-code, how far the
program reads back from its toolpath, and its estimated time. Each entry that makes a program also takes
`file`, a plain name such as `part.ngc`: FCam then writes the program to the folder the user grants
as `ngc` when installing it (`runtime.permissions.files`), and the app publishes the file only
when the entry succeeds. `scripts/package.ps1` builds the
plugin package (`target/package/fcam-<version>.zip`, with `plugin.json` and `fcam.wasm`).

Licence: MIT OR Apache-2.0. See `NOTICE.md` for where the code comes from.
