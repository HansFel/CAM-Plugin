# FCam

2.5D CAM for SolidCraft, written from scratch: contour, pocket, facing, slot, drilling and
tapping, helix and thread milling, plasma cutting, holding tabs and lead-ins. Programs are posted
for LinuxCNC (and other controls as data) and read back against the toolpaths they were written
from.

FCam is meant to run as a SolidCraft plugin (`craft:plugin`, RFC 0002/0015). It is an independent
project, **not affiliated with or endorsed by the SolidCraft maintainers**; see
<https://github.com/tangency-labs/solidcraft> for SolidCraft itself.

Needs SolidCraft 0.50.0 or later (`min_host_version`, `craft:plugin@0.2.0`). The **FCam** button
in the Model tab's Plugins group opens:

| Entry | What it does |
|---|---|
| `contour-from-face` | Pick a planar face that looks up (+Z) in the viewport; FCam cuts round it. Lines and arcs of upright cylinders are taken exactly; any other edge is refused as unsupported, not approximated. With **Save as** it also saves the program, once it has read back, into the programs folder (below). |
| `contour` | The same cut from an outline given as numbers (`polygon` or `regions`), for scripts and agents. Read-only: it returns the program and saves nothing. |

**Programs folder.** FCam asks for one folder, `programs`, for writing only. Choose it in the
install review (Preferences › Plugins); without it, Save as is refused with a permission error
and nothing is written. A name without an extension gets the control's (`.ngc` for LinuxCNC,
`.mpf` for Sinumerik, …), and a file of the same name is replaced. Because it may write a file,
`contour-from-face` is an `edit` entry; it does not change the model.

Build the package with `scripts\package.ps1`; test it on the real host with
`solidcraft-cli plugin test target\package\fcam --require-cases`.

| Crate | What it is |
|---|---|
| `fcam-geom` | 2D profile, arc-fitting and vector helpers on solidcore's record types, no kernel |
| `fcam-core` | tools, toolpaths, posts, G-code read-back, height-field simulation |

Licence: MIT OR Apache-2.0. See `NOTICE.md` for where the code comes from.
