# Project goals

FCam starts as a 2.5D CAM plugin for SolidCraft. The aim is to grow it into a complete CAM
environment that lives inside SolidCraft as far as SolidCraft's plugin interface allows, and
beside it (FCam-Fenster) where the interface does not reach yet.

This page says where the project wants to go. It is not a promise and not a schedule. What FCam
does **today** is described in `README.md`, in "FCam Hilfe" inside the app and in `docs/HISTORY.md`.

## What FCam is today

- 2.5D operations on the open design: contour, pocket, facing, slot, drilling and tapping, helix
  and thread milling, chamfer and engraving, plasma cutting, holding tabs and lead-ins.
- Jobs, setups (work offsets), a tool library, and machines with their own tool sets, travel
  limits and output folder.
- Posts for LinuxCNC, with other controls described as data.
- Every program is read back against the toolpaths it was written from, and a height-field
  simulation shows the material that is left.
- A setup sheet per program.
- FCam-Fenster: a native window beside SolidCraft that shows the jobs as a tree and drives the
  plugin over SolidCraft's control channel. It speaks English and German.

## Where it is going

### A complete CAM environment

- **More strategies:** adaptive (constant engagement) clearing, rest machining, 3D roughing and
  finishing on the model's surfaces (waterline, parallel, scallop), 3+2 indexed machining, later a
  rotary 4th axis.
- **Stock and simulation:** stock from a box, a cylinder or a model; material removal shown
  across all operations of a job; gouge and collision checks for tool, holder and fixtures.
- **Tools and holders:** a fuller library with holders, cutting data per material, import from
  common tool catalogues.
- **Machines and posts:** more controls (e.g. Fanuc-style, Heidenhain Klartext, GRBL), a post
  editor, machine kinematics and travel checks for every move.
- **Shop documents:** setup sheets, tool lists and time estimates good enough to plan a job.

### Integration with SolidCraft, as far as it allows

- Operations as part of the design: they follow the model when its parameters change.
- Toolpaths and the simulated stock drawn in SolidCraft's viewport.
- Picking edges, faces and sketches for an operation directly in the model.
- A CAM workspace with its own tree and panels inside SolidCraft, once the plugin interface offers
  that; until then FCam-Fenster fills the gap.
- Everything else FCam needs from SolidCraft is asked for upstream as a proposal, not patched into
  a fork.

### Open and multilingual

- English as the base language of code, plugin and documentation; FCam-Fenster translated into
  the languages SolidCraft supports, starting with German.
- A user guide that a new user can follow from installation to the first program.
- Contributions welcome (see `CONTRIBUTING.md`).

## What stays fixed on the way

- **Safety first.** Generated G-code moves a real machine. A change that can alter a toolpath or
  a program comes with a test that pins the motion. See `SAFETY.md`.
- **Read-back.** Every program FCam writes is read back and compared with its toolpaths.
- **Independent.** FCam is not part of SolidCraft and is not affiliated with or endorsed by its
  maintainers.
