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
| L3 | `io` | DWG dispatch (`dwg.rs`), direct DWG mapping (`dwg/direct.rs`), DXF ⇄ document mapping (`dxf_read.rs`, `dxf_write.rs`, CADCraft xdata in `dxf_ext.rs`), PDF plotting, SVG and PNG export |
| external | `craft-dwg` | Isolated `acadrust` (MPL-2.0, pinned fork): typed native DWG documents, same-version merges and a DXF compatibility bridge. Native targets only |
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

DXF has its own import and export path: `craft-dxf` parses tags, `io::dxf_read` maps them to the document, and
`io::dxf_write` uses R2000 DXF structure with the chosen version's `$ACADVER` (2000–2018),
version-specific groups and UTF-8 text from 2007. New drawings default to 2018 (AC1032).
On native platforms, DXF reads can parse regular, medium-sized UTF-8/GBK tag streams in parallel, falling back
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
too. For QSAVE of a DWG to its own path, the engine uses the supported version
signature recorded in `DiskStamp` on open or successful save, not the undoable
header or `Foreign::version`. SAVEAS `version` overrides the default for that save.
The UI loss preflight uses the same QSAVE decision as the encoder.
Without an explicit save version, `io::save_version` uses the drawing's `$ACADVER`, keeping
supported versions, mapping older files to 2000 and newer files to 2018 (missing or invalid
codes also default to 2018).

### Direct DWG documents

[The DWG dispatcher](../crates/io/src/dwg.rs) and
[typed adapter](../crates/io/src/dwg/direct.rs) share `Drawing` with DXF but not its parser,
tags or writer. On native targets the worker's OPEN operation tries the bounded AC1024/AC1027/AC1032
[model](../vendor/craft-dwg/src/direct.rs) before any viewing conversions. The current
profile handles standard imperial and metric drawings, model-space lines, circles, arcs,
unrotated points and lightweight polylines, layer names/colours/plot, on/off, freeze, lock,
new-viewport freeze, descriptions, current layer, LTSCALE, TEXTSIZE, CELTSCALE, PDMODE, PDSIZE,
entity colours, handles and draw order. Standalone files must match the template. Limits:
64 layers, 128 UTF-8 bytes per layer name, 50,000 entities plus vertices combined,
16 MiB per typed frame or direct DWG. Editable handles fit in 32 bits and normally start at 0x100.

[Local text styles](../vendor/craft-dwg/src/direct/styles.rs) carry the current TEXTSTYLE,
primary and big-font identifiers (255 UTF-8 bytes each), fixed height, width, obliquing,
mirroring and vertical flags. Up to 32 styles including Standard are admitted. The native
`txt` font on Standard maps to the editor's built-in stroke font. The worker does not open
font files. Paths, shape styles, annotative styles and external styles opt out. Separate
TrueType metadata is only retained with its source database. The model requires exact references and rejects case-folded duplicate names.

[Simple linetypes](../vendor/craft-dwg/src/direct/lines.rs) include up to 32 additional
patterns of at most 64 dash, gap or dot lengths each. CELTYPE, layer and entity references,
entity scale and visibility, standard lineweights and exactly representable transparency
percentages are checked. Embedded text requires a retained database and a resolved local style.
Shape patterns and non-representable alpha bytes use the compatibility route. Local table names are limited to 128 UTF-8 bytes.

[Plain lettering](../vendor/craft-dwg/src/direct/text.rs) includes left-baseline
TEXT (width factor, oblique angle and mirror flags) and plain MTEXT (paragraph breaks,
width, all nine attachment points and line spacing). Both carry Unicode, XYZ, height and
rotation. MTEXT stores a direction vector; the adapter selects a stable equivalent principal
angle before encoding or declines the projection. On import it prefers the positive angle
only when it regenerates the exact same axis and stable principal angle. Limits are 255 and 8,192 UTF-16 units
respectively, with a combined 2 MiB UTF-8 budget. Justified TEXT needs a font-dependent
baseline, so it stays on the compatibility route, as do formatted MTEXT,
columns and masks. These additions do not expand the edit set for opaque-source merges.

[Named block definitions and INSERTs](../vendor/craft-dwg/src/direct/blocks.rs) use a flat
list of definitions sorted by exact name. For CREATE the worker reserves record, BLOCK and ENDBLK
handles below 0x100 before adding any entities. These structural handles are generated, not
persistent editor IDs. Entity handles are unique across all owners. Strict readback checks
membership, order and reverse INSERT lists. Base points, descriptions, units, explodability,
uniform-scale flags, XYZ placement, signed XYZ scales and rotation are mapped directly.
Up to 16 definitions (128 UTF-8 bytes per name, 1,024 per description), 4,096 stored INSERTs
and eight nesting levels are admitted. A bottom-up pass rejects cycles and dangling names,
and applies the item and text limits to expanded content without exploding references.
Attribute-free rectangular MINSERT arrays are bounded to 4,096 instances each and
charged multiplicatively against expansion limits. Nested arrays and static `*U` plus
numeric suffix require a retained database. INSERT clipping, dynamic evaluation graphs,
xrefs and annotative blocks are not supported by this projection.

[Single-line block attributes](../vendor/craft-dwg/src/direct/attributes.rs) use local styles and
left-baseline text. Each block may define up to 64 unique tags (ASCII case-insensitive).
A constant ATTDEF carries its own value; each INSERT must carry the other tags exactly
in definition order for CREATE, including empty values. ATTRIB text is already placed in the owner's
coordinates. It inherits the definition graphics properties (layer zero follows the INSERT).
Tag, prompt and value each allow up to 255 UTF-16 units and share the text budget; child
attributes count towards the item and expansion limits. The worker allocates ATTRIB and
SEQEND handles above all editable entities and checks the sequence and parent links on
readback. These child handles are not persistent editor IDs. Multiline or justified text,
individual property overrides, duplicate tags and out-of-sync instances opt out.

[HATCH](../vendor/craft-dwg/src/direct/hatch.rs) carries closed polyline loops with
bulges, outer/hole roles and island style. Besides SOLID, the editor accepts predefined
families, single/double `_USER` and custom PAT rows at zero origin when placement and
inverse projection agree exactly. Names cannot override a different line definition.
Two-colour gradients require endpoint stops, a supported shape, explicit colours and
shift 0 or 1. Each associative loop must match one circle or closed lightweight polyline
in its own space. The reader checks the boundary reactors as well as the forward links.
Derived boundaries, colour books and background fills are excluded.

[Dimensions](../vendor/craft-dwg/src/direct/dimension.rs) cover measured planar linear,
aligned, radius, diameter, two-line and three-point angular, ordinate and whole arc length
entities. [Links](../vendor/craft-dwg/src/direct/links.rs) validate up to 256 linear or
aligned associations (both ends of a single line, in order), including the owned extension
dictionary, DIMASSOC slots and reactors. A numeric `*D` display block belongs to exactly
one dimension and contains only simple geometry or lettering. DWG stores a bare `*D`
header, so the transport copy numbers these definitions in block-control order and updates
their dimension references together before strict comparison. The live drawing is not
renamed. Other associations, overrides,
special marks and pending measurements opt out. Up to 16 extra styles inherit the template
current style, varying scale, arrow size, text height, gap, decimals and extension distances.

[Curves and faces](../vendor/craft-dwg/src/direct/curves.rs) carry horizontal ellipses
and arcs, planar nonperiodic control splines of degrees 1–10 including knots and positive
weights, and open cubic fit splines (3–1,024 points, chord, square-root chord or uniform,
no end constraints or tolerance). Rebuilding the fit must reproduce the control model
exactly. XYZ polylines, triangular and quadrilateral 3DFACEs and unsmoothed polyface
meshes preserve hidden edges and signed one-based face indices. VERTEX and SEQEND are
structural records, not editor handles. The item and expanded-block budgets include
variable geometry, fit reconstruction, pattern lines and dashes.

[Paper space](../vendor/craft-dwg/src/direct/sheets.rs) supports two to eight sequential
named tabs. Each has a separate owner block; only the first uses implicit paper ownership.
New sheets get an overall viewport only alongside authored windows. Earlier files with
extra overall viewports require the source. Up to 64 authored viewports per sheet retain
their rectangle, view center, height, twist, on/off and lock state, frozen layer names
and a same-sheet circle, full ellipse or closed polyline clip. DWG numbers per sheet,
while editor IDs follow global tab and entity order starting at 2. Paper setup includes
media dimensions, margins, orientation, differing paper units, plot area/window, centering,
lineweights, style sheet name and fit or custom scale. Device-specific records, per-window
colour overrides, custom UCSs and unsupported plot options do not project.

[Settings](../vendor/craft-dwg/src/direct/settings.rs) separate MEASUREMENT from INSUNITS
and map insertion base, drawing limits, linear and angular formats and precision, angle
base and direction, fill mode, fillet radius and mirror-text mode. Drawing overrides
for DIMSCALE, DIMDEC, DIMTAD and DIMTIH are applied after the current style is restored.
An explicit profile distinguishes
standard templates from two source-only templates without the DIMASSOC/HIDETEXT
variables. Both use Standard dimension style even for metric pattern units. Defpoints
is optional; low entity handles must clear all table and structural handles. They may
have 1–8 consecutive paper layouts, including supported user viewports, either all
unset or all carrying supported page settings without a printer. Model-space plot setup
must remain unset. Unset pages display the editor defaults; changing those defaults,
switching source profiles or changing the number of source-only sheets blocks REVISE.
The host retains the profile alongside the original; the worker independently derives
and checks it again. It cannot grant CREATE by adding a second layout.

[Retained native databases](../vendor/craft-dwg/src/direct/database.rs) are a third
source profile family, not a CREATE template. OPEN tries them after the narrower
reconstruction fails. The worker checks a bounded, single-owner named dictionary tree,
including fully parsed XRecords, and a shared set of nonzero 32-bit handles across
symbol tables, objects, BLOCK/ENDBLK, entities, ATTRIBs and SEQENDs. It checks space
membership, layout and viewport links, static block backlinks and unique tag matches
without requiring monotonically increasing IDs or matching ATTDEF/ATTRIB order.
CADCraft-specific table XData, explicit vertex identifiers, custom coordinate systems,
unknown classes with opaque objects, dynamic blocks, field objects, ambiguous ownership,
external device settings and unmodelled child identities are excluded. It serializes the
**decoded source**, not a fresh drawing, and compares the entire strictly reopened database.
An exact byte match allows edits. An exact image with trailing bytes is view-only;
other container mismatches stay on compatibility (`container-mismatch`), so ordinary
legacy exports are not turned into read-only native documents. Unknown header values, the model page setup,
extra dictionaries and unprojected table fields remain source data, not editor defaults.

REVISE repeats the same admission decision from the immutable source. For the retained
database family it patches existing records only: supported header and table fields,
graphics properties, primitive geometry, same-size lightweight polylines without vertex IDs, simple text,
INSERT placement, array spacing and existing attribute values. It cannot change owners,
order, table keys or membership. References from XRecords, reactors and XData block
unsafe updates. A full projection comparison rejects unimplemented edits before writing.
The worker then serializes a complete new candidate file (not an in-place binary patch),
strictly reopens it, compares the full edited database and projection, and requires the
reopened candidate to reproduce its bytes. Only the decoder's informational page-map
address may move in the transport log; the section ID, other notifications and all
strict diagnostic checks remain enforced. This route never authorizes opaque MERGE.

The [corpus report](../crates/io/src/roundtrip/corpus.rs) distinguishes `dwgReader`,
`dwgAdmission` and the input-only `dwgAdmissions` histogram from `dwgReopenReader`,
`dwgReopenAdmission` and `dwgReopenVersion` on each saved DWG. OPEN reports the first
[failed gate](../vendor/craft-dwg/src/fallback.rs) separately from notes and records;
`host-projection` means the editor rejected the worker's typed result. A failed file
open remains an error, not a successful compatibility read. `standalone-exact` and
`source-exact` describe reconstruction, not an edit; `source-view-only` cannot be
written after editing. `roundtrip --require-native-dwg` also tests an isolated LTSCALE
change in memory via CREATE or REVISE, checks different bytes and unchanged version,
then reopens natively and compares the edited drawing including the updated source
snapshot. Only `dwgEditProbe: ltscale-verified` passes. It requires at least one DWG
and a same-version native DWG round trip with no reported differences for every DWG
input. The CLI writes both reports before returning a gate failure. DXF inputs and
cross-format routes are not part of this test. `CADCRAFT_CORPUS_STRICT=1` remains a
separate, composable check. Neither test establishes independent CAD interoperability.

A clean decode alone is not sufficient. OPEN has two native outcomes:

- A byte-identical standalone 2018 projection needs no source snapshot. A full template
  comparison gates CREATE; edits outside that template use the compatibility writer.
- [Source-backed reads](../vendor/craft-dwg/src/direct/source.rs) accept 2010, 2013 and 2018
  projections when strict decoding of a reconstruction (including bounded SummaryInfo and
  FileDepList) equals the **entire decoded source document**, not just the supported objects.
  This includes the retained database subset, not all drawings of these versions.
  The host retains the immutable original. If the bytes differ, OPEN warns that edited DWG
  output is blocked. REVISE strictly reads the source again. An unchanged projection returns
  the exact source bytes. Edits require byte-identical reconstruction of the original first,
  then same-version output with strict model, properties and dependency checks. Version
  changes and unsupported edits fail without invoking a DXF writer, including for recovery.

Neither native outcome generates DXF or populates the bridge cache. Other inputs continue
through the compatibility reader, including the separate opaque-source MERGE path. The
optional corpus census requests a separate DXF rendition for comparison; its report labels
actual imports `native`, `native-source`, `compatibility` or `compatibility-merge` in
`dwgReader`. DXF inputs omit that field. CREATE strictly rereads the candidate and compares
its typed model before delivery. Standard template checks include DIMASSOC/HIDETEXT,
layout identities, owner blocks, paper units, model extents-to-fit and the supported
paper plot settings. A failed native write is not retried as DXF.
The extra encode on open trades speed for a conservative admission check. These checks do
not prove the fidelity of default styles or rendering in another application.

### DWG compatibility route

The worker converts DWG to DXF in memory and the host reads that
view. The compatibility writer converts internal R2000 DXF to the chosen DWG version, not
necessarily R2000. Conversions default to at least 2004; an explicit version
can request 2000. In-place QSAVE of AC1015 instead retains 2000. Before encoding,
`cmd/file/dwg2000.rs` refuses known incompatible content (including true colours,
transparency, custom table styles, tables and gradients) rather than silently upgrading
or replacing the original. This is a targeted guard, not a full fidelity check. CADCraft-only data
(constraints, associativity details, table flags) travels in xdata under our own application
name. Detail and gaps: [file-format-parity.md](file-format-parity.md).

For 2000–2010 DWG output matching `Foreign::version`, the saved view admits proxies
with a complete, unambiguous class table and matching object/entity kind. The same
view supplies the engine's legacy omission count. Fixed-layout 2007 visual styles
are eligible only for same-version 2007 output. A [local craft-dwg patch](../vendor/craft-dwg/CADCRAFT.md)
restores the source class table and reopens affected output in the encoder worker
before returning bytes. Verification compares to the bridge document, not to the
original drawing. Cross-version legacy output still uses the conservative rules.

Native `SummaryInfo`, `FileDepList` and application class metadata take a separate route.
Once the ASCII or binary bridge is ready, [the decoder](../vendor/craft-dwg/src/records.rs)
reads the source version, eight text fields, ordered property pairs and typed dependencies
from the native document. Worker protocol v19 sends these bytes separately from DXF and
diagnostics. The host keeps an immutable `Foreign::dwg_records` per drawing, including
on a desktop conversion cache hit. Neither path resolves stored paths.

Desktop OPEN can [send simple geometry directly](../vendor/craft-dwg/src/direct/desktop/linear.rs).
LINE, POINT, LWPOLYLINE, CIRCLE, ARC and plain INSERT can share a binary run
at the start of model space or a block definition, or after a retained entity.
Each item carries its own handle, layer, colour, linetype, scale and lineweight.
The host reserves handles and checks owner and space before restoring the
original sequence and applying draw order. Complex records (including attributed
inserts and hatch boundaries) stay in DXF. Invalid frames retry ordinary OPEN.

Desktop OPEN can also [transfer proxy data directly](../vendor/craft-dwg/src/direct/desktop.rs)
for modern DWGs with many plain string-only XDATA records. Their strings and
eligible binary bodies bypass DXF (the host restores both bit counts and 127-byte chunks):
the ordinary bridge still decides which proxies to keep, resolves their pointers and
checks application records. The host checks the total group budget and matches the
payload by handle before publishing the drawing. A mismatch retries ordinary OPEN
in the worker. Windows desktop and CLI binaries use mimalloc for the many
short-lived tag and decoder allocations. The audit route always receives the full DXF. Desktop caches at most one
conversion for a source up to 48 MiB, comparing the original bytes on reuse. The
128 MiB cache budget includes source, native records and the plain or compressed
rendition (including both optional frames); it never includes a live editable drawing.

DWG output restores those records after bridge fixups and checks the resulting
fields on the same strict readback as any legacy checks. A downgrade below 2004,
invalid snapshot, or mismatch aborts before backup and replacement. Incomplete
dependency decoding, snapshots over 8 MiB or 4096 dependencies, and reaching the
reader's ambiguous 256-property ceiling permit viewing but block DWG output.
[Class metadata](../vendor/craft-dwg/src/records/classes.rs) covers the four DWG-only
version and reserved fields when nonzero on classes used by proxies or native unknown
entities (2004+). Capture follows application-object conversion and proxy renumbering.
Matching requires a unique name and the same C++ class, application, kind and proxy
flags, never a copied class number. The encoder checks these fields again after writing.
This metadata path applies when no native merge is required.
This preserves decoded values, not raw sections, dates or the full native object graph.
It does not update dependencies after edits, or persist this snapshot in DXF.

When the decoder converts native unknown application entities to proxies, the
[import check](../vendor/craft-dwg/src/records/opaque.rs) scans the actual bridge
once. It matches each source handle exactly once and compares class, source version,
private data and text bits, and explicit references against the native record.
A preview can survive failed conversion; an empty body alone is not evidence of loss.
An unverifiable conversion or limit breach (one million entities, 32 MiB per raw
record) sends a blocking marker instead of a snapshot. Viewing remains possible,
but the encoder rejects DWG output. This check does not cover pre-existing proxies
or interpret plug-in data. Drawings without matching native entities skip the scan.

**Native same-version merge.** Before creating the viewing proxies the decoder detects
unknown native entities with class codes ≥ 500 and unknown non-graphical objects without
DXF groups. A successful import returns a merge marker instead of D2. The host shares
`Foreign::dwg_source` (original bytes, not a path) across undo snapshots and the desktop
cache. The [I/O diff](../crates/io/src/dwg_delta.rs) reconstructs the opening view in the
reader worker and compares the entire drawing, excluding session state and handle
allocation bookkeeping. For native hosts with external references, OPEN captures the
resolved xref blocks and appended symbols in `Foreign::dwg_xrefs`. The diff replays that
opening snapshot, never reloading external files or treating their contents as host edits.
Changes to xref definitions or dependent symbols still fail the comparison.
A no-op save returns the original bytes. Only additions, geometry updates
and removal of independent lines, circles, arcs and unrotated points in model space,
existing ordinary blocks and paper layouts are accepted. Additions use default properties
on existing layers. Any unsupported edit fails the entire save, even alongside supported edits.

Worker v15 sends the [typed edits](../vendor/craft-dwg/src/delta.rs) in a separate bounded
frame (100,000 edits, 16 MiB) followed by the original DWG. The [merge](../vendor/craft-dwg/src/merge.rs)
strictly reads the original, rejects collisions and [linked edits](../vendor/craft-dwg/src/merge/links.rs),
applies the changes and rewrites the complete file in memory. Both DWGs are bounded at
512 MiB. Strict readback checks unknown records including their raw data, handle-stream
lengths, classes, handles, table identities, membership/order, dictionaries, XData, proxies,
document metadata and supported geometry before delivery. Unedited same-version XRecords
use raw passthrough. Only the DICTIONARYVAR class count can be corrected to the number of
actual dictionary variables; their handles and values must match. The engine rechecks the disk
stamp after encoding. Recovery files with native records use DWG content under the usual
`.sv$` name; failure never falls back to a DXF snapshot. After SAVEAS to a different
DXF version, only the recovery snapshot uses the native merge base's version. Explicit
DXF output does not carry the base or native records. The desktop asks before this
conversion; `notSaved.DWG_NATIVE_RECORDS = 1` reports one affected drawing, not a
count of lost entities. Unknown sections and opaque semantics remain outside the proof: reopening and
editing in the originating application is an independent acceptance step.

The [open notice](../crates/ui-egui/src/opening/proxies.rs) counts unsupported plug-in
entities with no decoded preview in model space, layouts and referenced block definitions
(once per definition). It does not infer loss from class declarations, proxy byte length or
non-graphical objects, and has no effect on save eligibility.

For a legacy DWG whose predicted omissions are limited to proxies and visual styles,
the desktop save warning can offer a new DWG 2018 file if preflight predicts no known
omissions or truncation. This opts into SAVEAS `checkedDwgCopy: true` (explicit 2013
or 2018, new `.dwg` path only). `cmd/file/checked_copy.rs` reopens the encoded bytes
before delivery and compares proxy kinds, class names, bit counts, payloads, entity placement,
object ownership and ordered explicit references, plus visual style names and types, with
the drawing being saved. Rewritten targets are compared by their file roles; targets
without a known remapping must resolve by handle. A read warning, mismatch
or limit violation aborts delivery. A hard link from a flushed sibling temporary file
creates the new name without replacing a racing writer; unsupported filesystems fail
closed. Only success switches the tab and subsequent QSAVE to the copy. This compares
against the in-memory drawing, not the original file: it cannot detect prior import
losses or guarantee identical references, appearance, plotting or third-party editing.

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
| 2026-12-19 | minor | Distinguish in-place DWG version selection from conversion defaults; document legacy checks, native record snapshots, same-version native merges and recovery, and optional verified copies |
| 2026-12-19 | minor | Refresh crate boundaries, entity and UCS references, shared host adapters, source state and cache invalidation |
| 2026-10-18 | minor | Clarify 2018 defaults, opened-drawing version selection, the DWG 2004 minimum unless explicitly overridden, and R2000 DXF structure versus output version |
| 2026-10-10 | major | First committed architecture doc, measured from the code (crate sizes, entity kinds, command counts) |
