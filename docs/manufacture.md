# Manufacture (2.5D CAM)

Planning three-axis milling and drilling from a design's sketches, posting G-code for a machine,
and simulating the cut. Everything is a command (`manufacture.*`), so scripts, the CLI, the
control channel and the windows drive it the same way.

The job lives in the design (`manufacture`), so it saves, reopens and undoes with it. A design
without one saves exactly as before. Units are millimetres, Z is the tool axis (up is positive),
feeds are mm/min.

## Where the code is

| Crate | Layer | What |
|---|---|---|
| `solidcore/crates/manufacture-geom` | solidcore, open maths | offsets (arc-preserving), the toolpath IR, planners, path safety checks, the read-back comparison, the simulation. Builds and tests without SolidCraft. |
| `crates/manufacture-model` | L1 | the job a design saves: tools, setups, operations; one operation to one toolpath |
| `crates/manufacture-post` | L1 | machine definitions, post files, G-code writing and reading back |
| `crates/engine-manufacture` | L4 | the `manufacture.*` commands (contracts in `crates/engine/src/schema/manufacture.rs`) |

## Job

- **Tool** (`manufacture.tool.set`): number (the controller's `T` and `H`), kind, diameter,
  flutes, corner radius, point angle, and optionally `flute_length` and `shank_diameter`.
  Kinds: `flat_end_mill`, `ball_end_mill`, `bull_nose_end_mill`, `shell_mill`, `face_mill`
  (these mill) and `drill`, `spot_drill`, `reamer` (these drill). A new tool starts with its
  kind's usual flutes and point angle. Its library cutting data (`cutting`: `spindle_rpm`,
  `feed`, `plunge_feed`, `stepdown`, `stepover`) is what a new operation with it starts from;
  the operation keeps its own values after that.
- **Setup** (`manufacture.setup.set`): a work frame (`plane` XY/XZ/YZ and `origin`, or a full
  `frame`), a work offset (`54` or `"G54"` up to G59; saved as `"G54"`), an optional stock box
  in work coordinates and the clearance height, and the built-in `machine` it runs on
  (posting uses it when no machine is given). Sketch planes must be parallel to the setup's
  XY.
- **Operation** (`manufacture.operation.set`): a setup, a tool, a kind, `top` and `bottom`
  (work Z), retract, stepdown, spindle speed, feed, plunge feed and coolant. A `suppressed`
  operation is left out of posting and simulating; a `locked` one refuses changes other than
  its name and these two flags until it is unlocked.

| Kind | Cuts |
|---|---|
| `face` | zig-zag over the stock top, with margin and stepover |
| `contour` | around sketch profiles: `outside`, `inside` or `on`, climb or conventional, allowance, entry |
| `pocket` | rings offset inwards from the walls, islands kept, optional finish pass on the walls, entry |
| `drill` | at the centres of a sketch's circles or at given points; optional peck and dwell |

Stepovers are fractions of the tool diameter. Deleting a tool or setup that an operation uses
is refused.

**Climb and conventional.** The spindle turns clockwise (`M3`). Climb milling keeps the wall on
the tool's right, so a climb contour runs clockwise around a part and counter-clockwise around
the inside of a pocket or hole; conventional runs the other way.

**Entry.** Each depth is entered by `plunge` (straight down at the plunge feed), `ramp`
(slanting down along the outline at `ramp_angle`, then a lap at depth) or `helical` (a spiral
of `helix_diameter` at `helix_angle`, written as arcs). A helix that fits nowhere ramps instead,
and the plan says so in its warnings.

## Toolpaths

`manufacture.toolpath {operation}` plans one operation and returns its move count, lengths, time
estimate, bounds and warnings; `moves: true` lists the moves. The moves are the toolpath IR
(version 1): `rapid`, `feed`, `arc` (about a centre in XY, a helix when Z changes), `drill` (a
canned cycle: top, bottom, retract, peck, dwell) and `dwell`. Every plan is checked before it is
returned: no rapid below the retract plane, no cut below the bottom, nothing outside the
heights.

Embedding the planner without the session, as the window does to plan off its own thread:
`solidcraft_engine_manufacture::plan_inputs(&session, operation, tolerance)` copies out what an
operation needs, and its `run()` plans it.

## Machines and posts

A machine is described by two JSON files:

- the **machine definition**: kinematics (`mill_3_axis` for now), each axis's travel, the
  spindle's speed range, the fastest feed, the rapid rate, the tool changer's pockets, coolant,
  how many work offsets, and the post it uses. Simulation, toolpath checks and the post all read
  it.
- the **post file**: how the code is written and nothing else. Line templates for the header,
  tool change, work offset, spindle, coolant, the start and end of each operation and the
  footer; number formats (decimals, a decimal point on whole numbers, `G01` or `G1`), units,
  comments, line numbers, arcs and helical arcs, the dwell, and canned drilling cycles.
  Placeholders such as `{tool}`, `{rpm}`, `{clearance}` and `{work_offset}` are filled in; an
  unknown one is refused when the file is read.

Built in (`manufacture.machines` lists them): `haas-3-axis` (the default), `fanuc-3-axis`,
`linuxcnc-3-axis` and `grbl-router`, with posts `haas`, `fanuc`, `rs274` and `grbl`. **The
built-in machines' limits are placeholders**: copy one and enter your machine's own.

`manufacture.post` takes `machine` (a built-in name or a definition object) and optionally `post`
(a post file object). It checks the program against the machine (spindle speeds, tool numbers,
work offsets and the size of the work against the travel are errors; a feed above the fastest
or coolant the machine lacks are warnings), writes it, **reads the text back and holds it
against the toolpaths**: a program that strays further than the post's own rounding explains is
refused. The reply has the program (or writes it to `path`), the read-back figures and a run
time estimate; `map_steps: true` adds the program line each simulation step runs from.

## Simulation

`manufacture.simulate` cuts the setup's stock away along its operations' toolpaths and checks
the tool against the model. The stock is a height map and the model a column of solid intervals
per cell, from the bodies' display meshes (close enough for a preview of what a cutter would
hit). Collisions: **gouge** (the flutes cut into the model), **shank** (the shank above
`flute_length` meets stock or the model), **rapid** (a rapid runs into stock or the model) and
**floor** (the tip goes below the stock). The reply has volumes, counts per kind, the
collisions, and with `surface` the stock top for drawing; `until` stops part way.
`solidcraft_engine_manufacture::watch_run` gives the step-by-step runner for an animated view.

## Limits

Three axes, a vertical tool, 2.5D strategies only. The simulation does not model undercuts,
holders or fixtures. Sizes and work are capped, and bad numbers are errors, never panics.
