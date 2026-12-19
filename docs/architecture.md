# CADCraft architecture

How CADCraft is built today. This describes the code on `main`, not plans; plans live in
[roadmap.md](roadmap.md). Agents: the rules that keep this shape (layering, never-crash,
everything-is-a-command, clean-room) are in [AGENTS.md](../AGENTS.md).

## Workspace

Use `cargo xtask layers` for the current graph and `cargo xtask stats` for sizes.
External `craft-dxf` and `craft-dwg` are pinned in the root manifest, not workspace crates.

| Layer | Crate | What it does |
|---|---|---|
| L0 | `geom` | f64 2D/3D vectors, `Mat3`/`Mat4`, bounds, lines, arcs and bulges, circles, ellipses, (rational) B-splines with fit-point interpolation, line/arc intersections, tessellation, planar region tracing for HATCH/BOUNDARY (`region.rs`) |
| external | `craft-dxf` | Standalone DXF tag reader/writer: ASCII and binary, tag-count limits for hostile input |
| L0 | `color` | AutoCAD Color Index table, true colour, ByLayer/ByBlock |
| L1 | `doc` | The drawing database: header, symbol tables (layers, linetypes, text/dimension/table/multileader styles), blocks, model space, layouts, constraints; copy-on-write `EntityStore`; our own hatch pattern and linetype library (`library.rs`) |
| L2 | `fonts` | Our single-stroke drafting font, TrueType/OpenType/`.ttc` outlines through `skrifa`, TEXT and MTEXT layout and formatting codes, per-character fallback and FONTALT |
| L2 | `render` | Display lists (polylines, triangles, points tagged with entity handles): linetypes, hatches, gradients, text, block expansion, dimension geometry, paper-space clipping; CPU rasteriser (`tiny-skia`) for PNG, plot preview and tests |
| L2 | `constraints` | Own parametric solver: damped Gauss–Newton / Levenberg–Marquardt (`lm.rs`), 12 geometric and the dimensional constraints, expressions and parameters, AutoConstrain inference |
| L3 | `io` | DXF ⇄ document mapping (`dxf_read.rs`, `dxf_write.rs`, CADCraft xdata in `dxf_ext.rs`), PDF plotting, SVG and PNG export |
| external | `craft-dwg` | DWG through the shared byte bridge: `acadrust` (MPL-2.0, pinned fork) converts DWG ⇄ DXF bytes; the IO layer maps the resulting DXF into its document model. Native only |
| L4 | `engine` | `Session`, the command registry (`cmd/*`), command-line parser and prompt machines, object snaps and polar/ortho (`snap.rs`), selection (`select.rs`), grips (`grips.rs`), associativity (`assoc.rs`), system variables, units, undo, R-tree spatial index (`spatial.rs`) |
| L5 | `ui-egui` | The swappable egui front end: GPU canvas (`gpu.rs`, wgpu), menus and shortcuts (`menus.rs`), command line, palettes, Layer Properties Manager and other dialogs, ViewCube, icons drawn in code, themes, the interface string catalog (`i18n/`), JSON control channel (`control.rs`) |
| L5 | `mcp` | MCP server (JSON-RPC 2.0 over stdio) on a headless session or bridged to a running app |
| L5 | `cadcraft-host` | Shared file adapters in `apps/cadcraft-host`, installed by the desktop, CLI and browser |
| app | `cadcraft` | Desktop app (eframe/wgpu; DirectX 12 by default on Windows) |
| app | `cadcraft-cli` | `info`, `convert`, `run` (scripts), `commands`, `sample`, `mcp` |
| app | `cadcraft-web` | WASM build of the same UI (no DWG) |
| tool | `xtask` | `ci`, `layers`, `assets`, `wasm`, `parity`, `version`, `stats`, icon generation |

`cargo xtask layers` checks direct dependencies. UI toolkits belong at L5 or above.
Within `cadcraft-engine`, `cadcraft-io` is a dev-dependency only. Desktop-specific cancellable
reads and system printers, and Web-specific delivery, stay in the individual applications.

## Data model

- A `Drawing` owns header variables, symbol tables, block definitions, model space and paper-space
  layouts. Entities carry a handle, layer, colour, linetype, lineweight and transparency. The
  [EntityKind enum](../crates/doc/src/entity.rs) is authoritative, including `MLine`, `Tolerance`,
  `PolyfaceMesh`, `Region` and `Unknown` (raw DXF tags). Representation does not imply full editing
  or file-format support.
- Entity collections are copy-on-write; undo snapshots share unchanged data.
- Geometry uses f64 world coordinates. [UCS frames](../crates/engine/src/ucs.rs) describe current
  and named coordinate systems; commands perform conversions at their input/output boundaries.

## Commands

Drawing actions use [CommandSpec](../crates/engine/src/cmd.rs). `command_specs()` registers
stable lower-case IDs with a JSON handler and, where supported, an interactive prompt machine.
The command line, menus, toolbars, scripts, CLI, control channel and MCP share engine behaviour.
JSON execution never opens a dialog. Reusable UI-only actions live in `menus::UI_COMMANDS`.
Use `cargo run -p cadcraft-cli -- commands` to enumerate the current engine registry.

Imported drawings can retain more constraints than the solver accepts. Above
`cadcraft_constraints::MAX_CONSTRAINTS`, solving and DOF analysis fail rather than processing
just the first constraints. `constraints.inspect` still lists all constraints, but reports
`truncated: true`, `satisfied: false`, `dof: null` and a message explaining the limited glyph preview.

## Rendering

`render::build` turns a space into a display list. A multi-viewport screen build shares
model-space entity bounds within that build, but clips and styles each viewport separately.
`render::mesh` packs the vertex streams and indexes consecutive groups in draw order. The
UI (`gpu.rs`) uploads the buffers once and submits visible ranges when panning and zooming;
rotations and transformed previews use the full buffers. For settled, untwisted desktop views,
`gpu/pan.rs` resolves the main vectors with 4x MSAA into a bounded, device-resolution texture
when supported. Dense layout overviews can translate it by whole pixels during a pan. Zoom
never stretches a cached image; overlays remain live. Deep zoom keeps the complete sheet
resident while a separate screen-only detail pass omits off-screen viewport contents.
Leaving its padded window immediately restores the complete sheet and its picking index.
For complete continuous circles under similarity transforms, the screen list also retains
centre and radius. The GPU computes coverage from radial distance; clipping, picking and
CPU drawing still have the sampled path. Tessellation tolerance follows the view.
The R-tree (`spatial.rs`) is patched per changed store chunk after an edit. PNG, PDF,
SVG and plot preview reuse the same display list through the CPU rasteriser or vector writers.
A render limit sets `DisplayList::truncated`. Noted exports and plots warn separately about
omitted geometry or plot details (`omitted`) and dashed runs drawn continuous (`undashed`).

## Files

DXF is the native path: `craft-dxf` parses tags, `io::dxf_read` maps them to the document, and
`io::dxf_write` uses R2000 DXF structure with the chosen version's `$ACADVER` (2000–2018),
version-specific groups and UTF-8 text from 2007. New drawings default to 2018 (AC1032).
Native reads can parse regular, medium-sized UTF-8/GBK tag streams in parallel, falling back
to the standard parser for other encodings or irregular input. File access, locking and document
construction still run on every open. `cadcraft-host` publishes one static `FileServices` bundle through
`engine::cmd::file::install_services`. Reinstalling the same bundle is idempotent. A different
provider or an earlier standalone hook (for example in an isolated test binary) rejects the
whole installation. Desktop-only reservations and cancellable reads stay with the desktop host;
browser delivery stays with the web host. The open
worker checks text styles using the renderer's font resolver; only the UI reports substitutions,
after the drawing has been installed. Escape bypasses the prompt without remembering a
choice. Manual selection pairs main and big fonts by style, asking once per missing name
and role. Confirming a pair installs the selected SHX files and replacements together.
A matching filename can be reused only for identical contents. Originals take priority
over process-wide replacements, which in turn precede FONTALT. Replacements are shared
by sessions in one process, not saved into a drawing. `cadcraft_fonts::geometry_generation()`
tracks TTF, SHX and replacement changes. The main canvas, active viewport and overlays
(including COMPARE) include these generations in `GeometryKey`; rollover uses the same counters.
The canvas and comparison overlays retain display lists until their geometry keys or view-detail
bands change; pending worker builds are cancelled when no longer applicable.

In the app's Save dialog, File ▸ Default Save Format (also Options ▸ Open and Save,
`saveVersion`, default 2018) sets the version Save As and Export write, for opened drawings
too; Save (QSAVE) of an opened file keeps its own version,
subject to supported-version mapping and the DWG minimum. SAVEAS `version`
overrides this choice and is remembered for later saves.
Without an explicit save version, `io::save_version` uses the drawing's `$ACADVER`, keeping
supported versions, mapping older files to 2000 and newer files to 2018 (missing or invalid
codes also default to 2018). DWG is converted to DXF in memory by shared `craft-dwg` and read through
the same path; saving DWG converts an internal R2000 DXF to the chosen DWG version, not
necessarily R2000. DWG defaults to at least 2004 to retain true colours, transparency, table
styles and gradients; an explicit save version can still request 2000. CADCraft-only data
(constraints, associativity details, table flags) travels in xdata under our own application
name. Detail and gaps: [file-format-parity.md](file-format-parity.md).

The Windows desktop reserves writable drawings using Windows file sharing. A sharing
conflict or denied write access offers a read-only tab; QSAVE in the UI requests a copy,
and the engine refuses to overwrite the original through saves or exports, even with
`overwrite: true`. OPEN and in-place RECOVER reserve before reading and record the
bytes read for independent disk-change checks. `cmd::file::DrawingSource` installs the path,
access, on-disk stamp and binary DXF flag for synchronous OPEN, background OPEN and RECOVER.
The pending background lease is consumed only when installing the result. Recovery copies keep neither the
reservation nor the source path. Cancelling a background open releases its pending
reservation without waiting for decoding. A save releases the reservation for atomic
rename and reacquires it afterwards, including on failure. CADCraft heartbeats and DWL/DWL2
information are owner hints, not authority to write. Headless sessions do not reserve
inputs by default.

## Agent control

`engine::control` normalizes command and file requests, formats command-line responses and
renders the active drawing for both hosts. The UI adapter supplies its buffer and history state;
the headless adapter advances suspended LISP routines and scopes file access to its roots.

- **Control channel:** `cadcraft --control PORT` accepts JSON lines (`cmdline.input`,
  `engine.execute`, `ui.screenshot`, `ui.render` …); see [control-protocol.md](control-protocol.md).
- **MCP:** `cadcraft-cli mcp` (headless) or `--connect HOST:PORT` (drive the running app); see
  [mcp.md](mcp.md).
- **CLI:** `cadcraft-cli run --script … --export out.png` for headless batch work. A reader that
  closes stdout early (`… | head`) drops the rest of the output but keeps the work — later
  commands, `--save`, `--export` — and the exit status still reports failures; another stdout
  write error is reported and makes it 1.

## Safety

Production crates deny `unwrap`/`expect`/`panic!` and forbid `unsafe`. `Session::execute` and
interactive input run under `catch_unwind`, restoring the drawing if a panic escapes. Input-sized
allocations are capped (DXF tag counts, DWG size limits, hatch segment and island limits,
`MAX_BLOCK_DEPTH`).

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-19 | minor | Refresh crate boundaries, entity and UCS references, shared host adapters, source state and cache invalidation |
| 2026-10-18 | minor | Clarify 2018 defaults, opened-drawing version selection, the DWG 2004 minimum unless explicitly overridden, and R2000 DXF structure versus output version |
| 2026-10-10 | major | First committed architecture doc, measured from the code (crate sizes, entity kinds, command counts) |
