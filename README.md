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

Licence: MIT OR Apache-2.0. See `NOTICE.md` for where the code comes from.
