# Notices

FCam is not part of SolidCraft and is not affiliated with or endorsed by the SolidCraft
maintainers.

- `crates/fcam-core` was written for the CAM fork of SolidCraft
  (<https://github.com/HansFel/SolidCraftCam>, crate `solidcraft-cam`) and moved here. It is under
  MIT OR Apache-2.0.
- `crates/fcam-geom` holds files from SolidCraft's `solidcraft-geom` crate
  (<https://github.com/tangency-labs/solidcraft>, MIT OR Apache-2.0, copyright the SolidCraft
  contributors): `aabb2.rs`, `arcfit.rs`, `chain.rs`, `plane.rs`, `profile.rs`, `unit_vec3.rs` and
  `vec.rs`. They are kept as they were, apart from the crate name.
- `solidcore-record` is used as a dependency from <https://github.com/tangency-labs/solidcore>
  under Apache-2.0.
- `crates/fcam-plugin/src/edge.rs` ports the chamfer/engrave geometry from the fork's
  `chamfer_path` and engrave arm in `C:/dev/solidcraft/crates/engine/src/cmd/cam.rs` (the
  user's own SolidCraftCam code): the cone's tip runs `tip_offset` below where the chamfer
  meets the wall and `width / tan(half angle)` below the top face, the tool centre runs on a
  contour offset by the cone's radius at the wall in one pass, and engraving is one pass of a
  slot as wide as the tool along the curves.
- The command icons in `plugin/icons/` (`cam_chamfer`, `cam_contour`, `cam_drill`, `cam_face`,
  `cam_helix`, `cam_machine`, `cam_pocket`, `cam_setup`, `cam_slot`, `cam_tool`) are the original
  CAM icon masters of the CAM fork (`crates/look/icons/design/svg/model/cam_*.svg` in
  <https://github.com/HansFel/SolidCraftCam>, the user's own artwork), copied unchanged, under
  MIT OR Apache-2.0.
- `crates/fcam-plugin/wit/plugin.wit` is SolidCraft's plugin interface `craft:plugin@0.2.0`
  (`crates/craft-plugin/wit/plugin.wit` in <https://github.com/tangency-labs/solidcraft>, MIT OR
  Apache-2.0, copyright the SolidCraft contributors), copied unchanged so FCam's bindings match
  the app's.
- `crates/fcam-fenster/fonts/` holds IBM Plex Sans (variable) and IBM Plex Mono Regular, copyright
  IBM Corp., under the SIL Open Font License 1.1 (the `OFL.txt` beside each font). FCam-Fenster's
  colours, sizes and layout are FCam's own (`crates/fcam-fenster/src/style.rs`); no SolidCraft
  theme, UI kit or look material is used.
