# CADCraft DWG save patch

Source: [craft-libs `85856141f16244b6487273426b6b72973bc1225c`, crates/dwg](https://github.com/storytold/craft-libs/tree/85856141f16244b6487273426b6b72973bc1225c/crates/dwg),
Copyright (c) 2026 ArtCraft Team and the craft-libs contributors, MIT OR Apache-2.0.
The two licence files come from the same revision. The root Cargo patch only replaces
`craft-dwg`; its manifest spells out the original workspace dependencies and lint settings.
The upstream `build.rs` and `src/proxy_transport.rs` are unchanged.
`acadrust` is still the unmodified `468b9d8` dependency; see the root NOTICE.

Changes by CADCraft LE-YII: `src/lib.rs::convert` uses the existing source class
restoration for same-version 2000–2010 proxies and allows same-version fixed-layout
2007 styles. `src/legacy_check.rs` checks the result in the encoder process, before
any bytes reach file delivery. The local DXF writer rejects ambiguous legacy proxy
classes before assigning handles and reports omissions. Mismatched candidate data,
skipped records, or verification size limits (512 MiB DWG, 32 MiB per proxy stream)
fail the save. These legacy checks cannot verify losses before the intermediate DXF is read.

Protocol v15 extends the bounded OPEN/CREATE model in `src/direct.rs`
with single-line ATTDEF and ATTRIB records. `src/direct/attributes.rs` checks
unique tags and (for templates) exact nonconstant definition order, writes child ATTRIBs and
SEQEND under their INSERT and verifies the sequence on readback. For named
blocks and ordinary INSERTs, `src/direct/blocks.rs` checks bounded
expansion, nesting and reverse references in addition to the shared entity
and ownership checks. For left-baseline TEXT and plain MTEXT, `src/direct/text.rs`
checks the text budget, geometry and representable MTEXT directions. This is
independent of the more restrictive edit set for merging opaque objects.
OPEN projects the unmodified decoded document before bridge processing. The model
also maps LTSCALE, TEXTSIZE and layer visibility, locking and viewport freeze.
`src/direct/styles.rs` maps bounded local STYLE records and validates all
text and attribute references. Font identifiers are data, not paths to read.
`src/direct/lines.rs` checks simple LTYPE tables, references, lineweight indices
and exactly representable percentages. Attributes inherit the definition's
line properties. Shape linetypes and annotative styles stay outside the model.
The v15 frame carries closed HATCH paths, user/custom families and two-colour
stops, planar dimensions and derived dimension styles, ellipses, control and fit
splines, 3D polylines, 3DFACEs, polyface meshes, page settings and clipped viewports.
`src/direct/links.rs` checks owning spaces, display definitions, boundary geometry,
reactors and the supported DIMASSOC dictionary. See `src/direct/{hatch,dimension,
curves,sheets,settings}.rs` and the editor checks in `crates/io/src/dwg/direct/`.
Shared budgets include variable-length geometry and implicit child handles.
The frame carries a profile independent of layout count. A source without the
DIMASSOC/HIDETEXT variables or mandatory Defpoints can have 1–8 consecutive
sheets, all unconfigured (`source-plain-v1` in the host) or all configured without
a device (`source-paper-v1`), with the model layout unset. REVISE checks the
original profile and, for those two profiles, the sheet count. Neither grants CREATE.
The first compatibility gate in OPEN travels as a bounded byte (`src/fallback.rs`),
not text, DXF, a source marker or a persisted record. DECODE never probes admission.
Only a byte-identical standard AC1032 reconstruction without extra document records may
use the standalone `model-v10` route. `src/direct/source.rs` compares the entire
strictly decoded reconstruction to the source for AC1024/AC1027/AC1032. An equal
document permits native reading with the original retained (`source-model-v1`,
or `source-view-v1` with an open warning if the bytes differ). REVISE uses the
immutable original and a bounded model frame, never a path. Unchanged projections
return the source. Edits require exact original reconstruction and same-version
strict readback of edits, SummaryInfo and FileDepList. No bridge retry is allowed.
CREATE is still AC1032 only. DECODE remains a DXF-only request. No new dependency
or change to the codec is required.

`src/direct/database.rs` is a source-only alternative for non-template databases.
The host retains `database-plain-v1`, `database-paper-v1` or `database-standard-v1`;
OPEN and REVISE independently derive the route from the unmodified source. The v15
frame adds point settings, current entity scale, dimension overrides, layout flags, layer descriptions, embedded text
segments with resolved STYLEs, and rectangular INSERT grids. Database validation
checks dictionary ownership, structural/table/child handles, static anonymous
references, reversed attribute order and bounded expansion. Changes are applied by
handle to a fresh decode, never by rebuilding from the model. The output must match
the edited projection and full database, apart from the decoder's physical page-map
address log, then re-encode identically. No membership changes, unknown object graphs,
new dependency or DXF retry. See `docs/architecture.md#direct-dwg-documents`.

Once the worker has generated the actual ASCII or binary DXF, `src/records.rs`
snapshots SummaryInfo fields and FileDepList from the native document, including
repeated property names and dependencies in input order. The host
retains the opaque bytes per drawing, never as DXF fields or filesystem instructions.
`src/records/classes.rs` also transports DWG-only version and reserved fields for
proxy classes and opaque entities. It checks the identity before restoring them and
compares them again on strict readback, without assuming stable class numbers.
`src/worker.rs` protocol v15 carries the D2 snapshot in decode replies and encode
requests. Older workers reject the new protocol rather than losing records. At save,
the encoder restores and verifies these values in a single readback shared with
legacy checks. The snapshot limit is 8 MiB and 4096 dependencies; the decoder's
256-pair cap makes a full list ambiguous. These limits and a reported dependency
decode error block DWG output, not viewing. This is not a raw section copy.

`src/records/opaque.rs` checks native unknown application entities against the
proxies generated by the DXF writer. The writer can silently retain only graphics
when a private reference cannot be resolved. The check compares the class, source
version, private bit streams and explicit references by handle, not just the preview
or a nonzero body length. Missing, duplicate or unverifiable matches, more than
one million such entities or raw records over 32 MiB produce a blocking marker in
the existing records field. The drawing can still be viewed. This is an import
check, not native object preservation or validation by the originating plug-in.

For native unknown entities and non-graphical records, `src/merge.rs` detects the
need for a native merge before application-object conversion. After import checks,
a marker tells the host to retain its own original DWG instead of a D2 snapshot.
The MERGE request carries bounded typed edits (`src/delta.rs`, serde/serde_json
with round-trip floats) and the original bytes. A strict decode, reference guard,
same-version write and strict candidate comparison run inside the worker. The
encoder never replaces an unverified native merge with bridge output. For same-version
XRecords the pinned writer selects raw passthrough via `entries_complete = false`;
`write_native` restores this flag before comparing the full decoded and raw records.
Only a DICTIONARYVAR count corrected to the actual unchanged objects is permitted to
differ from the source class table. See
`src/merge/links.rs` for the raw record, identity and relationship checks and the
[branch plan](../../docs/leyii-backlog.md#dwg-p2) for supported edits and limits.

This patch is necessary because the pinned public encoder unconditionally omits these
records even if the caller retains them. Directly calling the raw codec from the host
would bypass worker isolation, input limits and unrelated compatibility repairs.
When updating the shared library, compare `convert` and the class remapping path,
then run `dxf_write::dwg_stages::`, `visualstyle_dwg::`, `proxy_loss_real_writer`
as well as `dwg_records`, `legacy_dwg_save`, `dwg_worker` and UI `save_loss` tests. Remove this patch when the upstream path provides the same
safeguards. See [the branch plan](../../docs/leyii-backlog.md#dwg-p1) for remaining checks.
