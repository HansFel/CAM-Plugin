# Preview and output workflow

The FCam plugin stores the job in the SolidCraft design. FCam-Fenster is the optional detailed
viewer. Use matching plugin and window versions; SolidCraft 0.59.0 or later is required.
Existing setup/tool command labels may still be German while the plugin translation work is
completed; the preview/output actions described here use the labels below.

## From setup to program

1. Open a part and enter **Fertigung**. Create a job with **Aufspannung** and define its stock,
   tool direction, work zero and control. Add a machine if its travel, cutting limits and output
   folder should be checked. The work offset is distinct from the model's zero point.
2. Add a compatible **Werkzeug** to the job or machine tool set. Select the intended geometry
   and add an operation. Check start/end heights, depth and clearance before accepting the form.
3. Select the operation in the **FCam** panel and click **Preview sketch**. Select its setup
   instead to draw all active operations. A selected job uses its current setup. Tool rows are
   not preview/output targets. Viewing a different setup does not change the current setup.
4. Inspect the sketch on the model. The ribbon's **Paths** / menu's **Toolpath preview sketch**
   form also accepts explicit job, setup and operation fields; **Include rapids** adds rapid
   segments, but the sketch does not color them differently from feed moves.
5. Use FCam-Fenster for direction arrows, colored operations/rapids, 2D/3D views and the optional
   height-field material simulation. Its warnings are useful checks, not a fixture/holder
   collision guarantee. Paths show planned tool centres, not every machine macro in posted NC.
6. Select a setup or operation and click **Write program…**. The output form names the owning
   job and setup. An operation row still outputs the **whole setup**, not just that operation.
   Check machine/control, work offset and destination. FCam replans and reads the NC back
   against its planned motion before writing it and its setup sheet.
7. Follow [SAFETY.md](../../SAFETY.md) before running any program on a real machine.

## Prerequisite messages in FCam-Fenster

Setup warnings appear beside the machine selector: choose or add an unknown machine, add the
first operation, or include an operation if all are skipped. Tool warnings appear beside the
operation's tool and **Change** controls. Select an available, compatible tool, or add the missing
tool to the job or machine tool set. A warning on a skipped operation explains what to fix before
including it; it does not mean that the skipped operation will be machined.

The jobs panel can report **Missing T…** when no machine is assigned and the job lacks that tool.
With a machine assigned, the full overview in FCam-Fenster and the planner check its tool set;
an empty panel status alone does not confirm that all prerequisites are satisfied.

The window's drawing limit and the material simulation have separate status. A drawing can
exceed its point limit while all exact operations are still simulated. A planning failure marks
the simulation incomplete. Neither status replaces the safety checks before running a program.

## Preview sketches are snapshots

A sketch preview is saved in model history. After changing geometry, a tool, depth, stock or
zero, click **Preview sketch** again. The old snapshot is replaced in the same host transaction;
undo restores the previous state. No continuous native overlay is implied.

In the ribbon's **Paths** form choose **Remove preview sketch**, then enter the job and setup.
Leave the operation number empty to clear that setup's recorded snapshots, or give one number
to clear only that operation's snapshot. FCam only removes feature IDs it recorded, even if you renamed the
sketch. A same-name sketch you created is kept. Removing, replacing or renaming an owning job,
or removing an empty setup, cleans previews made by this version.

Previews from older versions have only a name/ID record and no owning job/setup metadata. They
are replaced or explicitly removed when their exact preview context is selected. Remove these
legacy previews before renaming/deleting their job; uncertain old ownership is never guessed
from an `FCam` name prefix. A legacy sketch left behind can be removed using SolidCraft's normal
model history. Individual legacy previews must be selected by operation number.

The sketch backend allows at most 20,000 points across the selected operations, with 0.01 mm
arc sampling tolerance. If it exceeds the budget, it reports the limit and leaves the previous
preview intact. Select one operation or use FCam-Fenster; no partial sketch is presented as complete.

## Program snapshots and machine output

The program panel keeps the text that was generated, together with the source document/revision,
job inputs, external tool/machine lists and plugin version used to check it. Its status says:

- **Current at last check:** matches the latest checked inputs; this is not machine approval.
- **Out of date:** inputs or plugin version have changed. Use **Make again** for the same document.
- **Source unavailable:** disconnected, refreshing or unable to verify inputs. Reconnect and
  select the setup to calculate a new program if the original source is no longer available.

External lists are polled while a program is displayed, and checked again before machine output.
A changed list can conservatively mark a snapshot out of date even if the changed tool is not used.
The check does not poll by recalculating the toolpaths or simulation.

**Write to machine** uses a fresh post and read-back, verifies the source and selected machine
folder again, then writes the program and sheet. It cannot redirect a snapshot from another
document to a same-name job in the current document. A changed destination or input refuses the
write. **Write into the cam folder** also replans the setup; it retains the existing configured
machine-copy behavior after successful checks.

**Save snapshot as …** deliberately saves exactly the displayed text, even when it is old or
disconnected. It does not recalculate or certify that snapshot for the current model. The existing
read-back result belongs to that text and its original inputs. Use it as an explicit archived
snapshot, not as evidence that the current job was checked.

## Repeatable example for contributors

Use the repository's `plugin/tests/fixtures/platte-kontur.sc` on a disposable copy. It contains
job `Platte`, setup `Aufspannung 1`, T1 and a rectangle contour. The automated host cases
`preview`, `panel-preview-selected` and `preview-explicit-setup` exercise that context.

1. Select the setup and use **Preview sketch**. The reply identifies `Platte` and `Aufspannung 1`.
2. Repeat the preview: it replaces its recorded sketch. Create your own same-name sketch and
   repeat: your sketch must remain. In **Paths**, choose **Remove preview sketch**, then undo in SolidCraft.
3. In FCam-Fenster choose **Show program**, change the operation depth in its existing form,
   and observe the snapshot become out of date. **Make again** must show the revised motion.
4. Switch to another design with a same-name job. The previous snapshot must not be written
   as current output for that other design. Saving it explicitly as a snapshot remains possible.

The host cases and Rust tests automate context/motion/ownership checks. The visual steps above
are a manual smoke-test recipe; passing headless tests alone does not certify screen layout.

For verification, `scripts/package.ps1 -Test -Fenster` creates only local artifacts. Test mode
never copies to `FCAM_ABLAGE`, even if that variable is set. Do not install a test package into a
running production session merely to inspect the panel.
