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
| `crates/manufacture-catalog` | L1 | tool makers' published tool libraries read into one catalogue (see Tool catalogue) |
| `crates/manufacture-model` | L1 | the job a design saves: tools, setups, operations; one operation to one toolpath |
| `crates/manufacture-post` | L1 | machine definitions, post files, G-code writing and reading back |
| `crates/engine-manufacture` | L4 | the `manufacture.*` commands (contracts in `crates/engine/src/schema/manufacture.rs`) |

## Job

- **Tool** (`manufacture.tool.set`): number (the controller's `T` and `H`), kind, diameter,
  flutes, corner radius, point angle, and optionally `flute_length` and `shank_diameter`.
  Kinds: `flat_end_mill`, `ball_end_mill`, `bull_nose_end_mill`, `shell_mill`, `face_mill`
  (these mill) and `drill`, `spot_drill`, `reamer` (these drill). A new tool starts with its
  kind's usual flutes and point angle.
- **Setup** (`manufacture.setup.set`): a work frame (`plane` XY/XZ/YZ and `origin`, or a full
  `frame`), a work offset (`54` or `"G54"` up to G59; saved as `"G54"`), an optional stock box
  in work coordinates and the clearance height. Sketch planes must be parallel to the setup's
  XY.
- **Operation** (`manufacture.operation.set`): a setup, a tool, a kind, `top` and `bottom`
  (work Z), retract, stepdown, spindle speed, feed, plunge feed and coolant.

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

## Tool catalogue

`solidcraft_manufacture_catalog` reads tool makers' published tool library files and merges them
into one catalogue, one entry per maker and catalogue number (EDP). Each reader takes the file's
text; there are no dependencies (a small JSON reader and XML scanner of its own, nesting bounded).

| Reader | File | Gives |
|---|---|---|
| `read_etl(text, maker, group)` | ESPRIT technology library (`.etl`) | the master: identity, kind, geometry |
| `read_nx(text, file_name, group)` | NX tool library (`.dat`) | identity, kind, geometry, barrel profiles; units from the file name (`IMPERIAL_`, `METRIC_`) |
| `read_fusion(text, group)` | Fusion tool library (`.json`) | identity, kind, geometry, product link |
| `read_gdml(text, maker)` | ESPRIT TNG library (`.gdml`) | outlines only: revolved solids of lines and arcs |

An entry holds the maker, EDP, description line, group (the file's family), kind, the units it was
listed in, the cutting diameter and, when the file gives them, corner radius, corner chamfer leg,
tip diameter, flutes, length of cut, reach (necked tools only), neck, overall length and shank
diameters, taper (per side), included and helix angles, coating, a barrel profile, the product
link, an outline and the formats it came from. Kinds: flat, ball, corner radius, corner chamfer,
tapered flat, ball and corner radius, chamfer mill, spot drill, drill, lens, oval and taper
barrels, other. Values are millimetres and degrees.

A tool that fails a check (lengths finite, 0 to 10 m and the main ones above 0; taper and helix
0–90°, included 0–180°; corner radius at most half the diameter; 1–64 flutes; an EDP of at most 64
characters) is skipped with its reason, and the rest of the file is read.

`Catalogue` merges any number of files in any order: entries match on the maker's name squashed
to lowercase letters and digits (a trailing "solutions", "tools" or "tool" taken off) and the
EDP. ESPRIT outranks NX, which outranks Fusion: the higher-ranked value stands and a lower one
only fills an empty field. Where two sources both have a value and they differ by more than
0.005 mm or 0.01° (or in kind or flute count), the catalogue records both. A tool listed both as a
barrel and as a plain ball is the barrel, the more specific kind (still recorded). Outlines attach by maker
and EDP; the shank the `.gdml` files draw at a holder-size placeholder is dropped when it is wider
than the tool's own shank.

The catalogue carries no cutting data: none of these formats has real speeds and feeds. To check
the readers against real files (kept outside the repository), run
`cargo run --release -p solidcraft-manufacture-catalog --example catalog_report -- --maker
"Harvey Tool" <files> --maker Helical <files>`.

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
