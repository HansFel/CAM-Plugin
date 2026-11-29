# Safety notice

**FCam writes G-code that moves a real machine.** A wrong program can break the tool, the
workpiece, the fixture or the machine, and it can injure people. FCam checks a lot, but it cannot
know your machine, your clamping or your material.

You are responsible for every program you run. Before you run a program from FCam:

1. **Check the machine set-up in FCam:** the right machine, the right control (post), the travel
   limits, the units (FCam works in mm), the tool numbers as they are in your tool changer.
2. **Check the tools:** diameter, length, flute length, type and tool number must match the tools
   in the machine. Measure tool lengths on the machine.
3. **Check the work offset (setup):** where the zero point is and which face is up. Set it on the
   machine as the setup sheet says.
4. **Look at the toolpaths and the simulation** in FCam: depths, the safe height, rapid moves
   over clamps and fixtures. FCam's simulation does not know your clamps and vices.
5. **Read the program's read-back result.** FCam reads every program back and compares it with its
   toolpaths; a deviation is a reason to stop and find out why.
6. **Simulate the program in your control** (e.g. LinuxCNC's preview) before cutting.
7. **First run carefully:** single block, reduced feed and rapid override, the tool above the
   part first ("air cut"), the hand on the emergency stop.
8. **Wear protective equipment** and follow the rules of your machine and your workshop.

Never run a program you do not understand.

## Known limits

- The simulation is a height field: it shows what is left from above, not undercuts, and it does
  not check holders, spindles or fixtures for collisions.
- Cutting data (feeds, speeds, depths) are what you enter. FCam does not check them against the
  material or the machine's power.
- Posts for controls other than LinuxCNC are less tested. Check their output line by line.
- FCam is under development. Behaviour can change between versions; read the changes in
  `README.md` before you install a new version.

## Reporting a safety problem

If FCam writes a program that moves differently from what its toolpaths or the simulation show,
please report it at once (see `CONTRIBUTING.md`), with the design, the operation's settings and
the program. Safety problems are fixed before anything else.

FCam comes **without any warranty**; see `DISCLAIMER.md` and the licences.
