//! Drawing version selection and compatibility reporting shared by save and export.
use super::{Version, dwg_notes, hooks, is_dxf_file};
use crate::Session;
use cadcraft_doc::{Drawing, Format};
use serde_json::{Value, json};

/// Say on the command line what the DWG just written keeps only in part (`notes`, from
/// [`dwg_notes`]), and list it in the result's `warnings`.
pub(crate) fn report_dwg_notes(s: &mut Session, r: &mut Value, notes: Vec<String>) {
    report_notes(s, r, notes);
}

/// Say each of `notes` on the command line and add them to the result's `warnings`.
pub(crate) fn report_notes(s: &mut Session, r: &mut Value, notes: Vec<String>) {
    if notes.is_empty() {
        return;
    }
    for note in &notes {
        s.echo(note.clone());
    }
    if let Some(o) = r.as_object_mut() {
        match o.get_mut("warnings").and_then(Value::as_array_mut) {
            Some(list) => list.extend(notes.into_iter().map(Value::String)),
            None => {
                o.insert("warnings".into(), json!(notes));
            }
        }
    }
}

/// What a DXF of `version` leaves out of `d` for its proxies' string streams (#3229): empty from
/// 2007 on. `d` is written as committed (a reference edit's working copies are not in the file).
fn proxies_lost(d: &Drawing, version: Version) -> std::collections::BTreeMap<String, usize> {
    if version >= Version::R2007 {
        return Default::default();
    }
    let d = d.committed();
    match hooks::proxies_lost() {
        Some(f) => f(&d, version),
        None => cadcraft_doc::foreign::proxies_dropped_before_2007(&d),
    }
}

/// Version for QSAVE and its interactive preflight. Only the drawing's own
/// DWG inherits its on-disk version. A DXF with the same header is not a DWG.
pub fn drawing_version(s: &Session, path: &str) -> Version {
    let Some(st) = s.try_state() else { return Version::default() };
    if let Some(version) = st.disk.and_then(|stamp| stamp.dwg_version)
        && Format::from_path(path) == Some(Format::Dwg)
        && let Some(own) = st.path.as_deref()
        && Format::from_path(own) == Some(Format::Dwg)
        && super::save::same_drawing_path(own, path)
    {
        return version;
    }
    own_version(st.drawing(), path)
}

/// Default for conversions and exports. R2000 DXF can carry true colours
/// that R2000 DWG cannot, so DWG conversion still defaults to at least 2004.
pub(crate) fn own_version(d: &Drawing, path: &str) -> Version {
    let v = acadver(d).unwrap_or_default();
    if is_dxf_file(path) || !d.foreign.dwg_source.is_empty() { v } else { v.max(Version::R2004) }
}

/// The version `d`'s `$ACADVER` names.
fn acadver(d: &Drawing) -> Option<Version> {
    d.header.get("ACADVER").and_then(cadcraft_doc::HVal::as_str).and_then(Version::for_acadver)
}

/// Entities a DXF or DWG file doesn't keep: those of object types CADCraft doesn't model
/// (3DSOLID, MULTILEADER… read from other programs' files and kept in the drawing, but
/// not written), counted by DXF type across model space, layouts and block definitions. Saved
/// at the drawing's own version; see [`not_saved_as`].
pub fn not_saved(d: &Drawing) -> std::collections::BTreeMap<String, usize> {
    not_saved_as(d, acadver(d).unwrap_or_default())
}

/// Solid modeler entities whose ACIS geometry a file of AutoCAD 2013 and later keeps in its data
/// store section, which is written back with the drawing (`Foreign::data_store`).
const MODELER_TYPES: [&str; 3] = ["3DSOLID", "REGION", "BODY"];

/// Entity types CADCraft doesn't model that the DWG bridge writes all the same: acadrust reads
/// them from our DXF into entities of its own and writes them to DWG of every version we save,
/// an OLE object with its frame and its embedded object's bytes unchanged. Matched exactly: the
/// bridge gets the type as stored, and acadrust knows only this spelling of it.
const DWG_WRITES: [&str; 2] = ["OLE2FRAME", "ARCALIGNEDTEXT"];

/// [`not_saved`] for a file saved as `version`. From 2013 on, a 3D solid, region or body the data
/// store has a record for keeps its geometry and is not counted; neither are [`DWG_WRITES`], nor
/// another program's proxy entity whose class the file names: the DWG writes it with that class.
/// For legacy proxies the I/O hook counts omissions from the actual saved view.
/// A host without it must not assume a legacy writer keeps any proxies.
pub fn not_saved_as(d: &Drawing, version: Version) -> std::collections::BTreeMap<String, usize> {
    dwg_losses(d, version, hooks::dwg_compat_lost())
}

fn dwg_losses(d: &Drawing, version: Version, compatibility: Option<super::DwgCompatLost>) -> std::collections::BTreeMap<String, usize> {
    let mut out: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    // The native encoder never emits the bridge's partial view. It returns
    // a verified candidate or an error, not a DWG with these omissions.
    if d.foreign.dwg_source.starts_with(version.code().as_bytes()) {
        return out;
    }
    let legacy_view = version < Version::R2013 && compatibility.is_some();
    let stored = if version >= Version::R2013 {
        d.foreign.data_store_entities()
    } else if version >= Version::R2007 {
        d.foreign.inline_sab_entities()
    } else {
        Default::default()
    };
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    for e in stores.flat_map(|s| s.iter()) {
        if let cadcraft_doc::EntityKind::Unknown(u) = &e.kind {
            // A DWG before 2013 keeps a solid's SAT text of ACIS 7.0 and later; from 2013 the geometry
            // has to be in the data store, and SAT text alone is lost. Older SAT (ACIS 4.0, as ZWCAD
            // writes to DXF 2000) reaches the DWG without usable geometry: ZWCAD 2025 opens such a
            // solid as a proxy or an empty body (#2334).
            if MODELER_TYPES.iter().any(|t| u.dxf_type.eq_ignore_ascii_case(t))
                && (stored.contains(&e.handle) || (version < Version::R2013 && cadcraft_doc::foreign::sat_version(&u.tags).is_some_and(|v| v >= 700)))
            {
                continue;
            }
            // The bridge restores the native jogged dimension and its preview.
            // A bare unknown record without the model subclass is not enough.
            if version >= Version::R2007
                && u.dxf_type == "LARGE_RADIAL_DIMENSION"
                && u.tags.iter().any(|t| t.code == 100 && t.value == "AcDbRadialDimensionLarge")
            {
                continue;
            }
            if DWG_WRITES.contains(&u.dxf_type.as_str()) {
                continue;
            }
            if u.dxf_type.trim().eq_ignore_ascii_case("ACAD_PROXY_ENTITY")
                && (legacy_view || (version >= Version::R2013 && d.foreign.proxy_class(&u.tags).is_some()))
            {
                continue;
            }
            let n = out.entry(u.dxf_type.clone()).or_insert(0);
            *n = n.saturating_add(1);
        }
    }
    // Older hosts still get a conservative warning, never a second count.
    for o in d.foreign.objects.iter().filter(|o| o.kind.trim().eq_ignore_ascii_case("ACAD_PROXY_OBJECT")) {
        if !legacy_view && (version < Version::R2013 || d.foreign.proxy_class(&o.tags).is_none()) {
            let n = out.entry("ACAD_PROXY_OBJECT".to_string()).or_insert(0);
            *n = n.saturating_add(1);
        }
    }
    if let Some(compatibility) = compatibility {
        for (kind, count) in compatibility(d, version) {
            let total = out.entry(kind).or_default();
            *total = total.saturating_add(count);
        }
    }
    out
}

/// The command-line warning for [`not_saved`] entities, or `None` when the file keeps everything.
pub fn not_saved_message(lost: &std::collections::BTreeMap<String, usize>) -> Option<String> {
    if lost.is_empty() {
        return None;
    }
    let list: Vec<String> = lost.iter().map(|(t, n)| format!("{n} {t}")).collect();
    Some(format!(
        "Not saved in the DWG file (its writer can't write these object types yet; DXF keeps them, solids only when saved as 2010 or earlier): {}",
        list.join(", ")
    ))
}

/// What saving the active drawing to `path` would leave out, before anything is written: empty
/// when the format keeps everything. The interactive save asks with this; `save_reporting`
/// reports the same list afterwards to callers that never get a dialog.
pub fn loss_on_save(s: &Session, path: &str) -> std::collections::BTreeMap<String, usize> {
    loss_on_save_as(s, path, drawing_version(s, path))
}

/// Interactive preflight with the user's target version, not necessarily the disk version.
pub fn loss_on_save_as(s: &Session, path: &str, version: Version) -> std::collections::BTreeMap<String, usize> {
    if is_dxf_file(path) {
        let mut lost = host_dxf_lost(s, version);
        // The lock-position flag is reported in notSaved and on the command line, but does not
        // ask the interactive "will remove content" question: -ATTDEF locks by default and
        // INSERT copies the lock, so the dialog would interrupt common QSAVEs (#4584 review).
        lost.remove("attribute lock position");
        return lost;
    }
    if !drops_unknown(path) {
        return Default::default();
    }
    s.try_state().map(|st| save_plan(st, path, version, true).0).unwrap_or_default()
}

/// A converted copy keeps its source snapshot across edits and undo. Use the
/// verified writer again only for a separate path or an already converted tab.
pub(super) fn save_plan(st: &crate::DocState, path: &str, version: Version, allow_copy: bool) -> (std::collections::BTreeMap<String, usize>, bool) {
    let d = st.drawing();
    if allow_copy
        && version == Version::R2007
        && Format::from_path(path) == Some(Format::Dwg)
        && d.foreign.version.as_deref().is_some_and(|v| v != version.code())
        && (st.disk.is_some_and(|stamp| stamp.dwg_version == Some(version))
            || !st.path.as_deref().is_some_and(|own| super::save::same_drawing_path(own, path)))
        && let Some(preflight) = super::services::dwg_copy_lost()
        && (!d.foreign.dwg_source.is_empty()
            || d.foreign.objects.iter().any(|o| o.kind.eq_ignore_ascii_case("ACAD_PROXY_OBJECT"))
            || crate::cmd::resources::all_entities(d)
                .any(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Unknown(u) if u.dxf_type.eq_ignore_ascii_case("ACAD_PROXY_ENTITY"))))
    {
        return (dwg_losses(&d.committed(), version, Some(preflight)), true);
    }
    (lost_writing(d, path, version), false)
}

/// What a DXF of `version` leaves out of the drawing a save writes: the host while the Block
/// Editor is open ([`dxf_lost`]).
fn host_dxf_lost(s: &Session, version: Version) -> std::collections::BTreeMap<String, usize> {
    s.try_state().map(|st| dxf_lost(st.drawing(), version)).unwrap_or_default()
}

/// One per drawing, not a count of the opaque records or entities in the snapshot.
pub const DWG_NATIVE_RECORDS: &str = "DWG_NATIVE_RECORDS";

/// What a DXF of `version` leaves out of `d`: native DWG records, solid modeler entities whose ACIS geometry that
/// version has no place for (#2334: SAT text alone from 2013, data store geometry alone before),
/// and before 2007 proxies whose strings it can't hold, with the objects that go with them
/// (#3229). The two never name the same record: a solid lost before 2013 is lost in 2007 too.
pub fn dxf_lost(d: &Drawing, version: Version) -> std::collections::BTreeMap<String, usize> {
    let mut lost = cadcraft_doc::foreign::acis_dropped(d, version >= Version::R2013);
    if !d.foreign.dwg_records.is_empty() || !d.foreign.dwg_source.is_empty() {
        lost.insert(DWG_NATIVE_RECORDS.into(), 1);
    }
    let styles = super::hooks::DXF_COMPAT_LOST.get().map(|f| f(d, version)).unwrap_or_default();
    for (kind, n) in proxies_lost(d, version).into_iter().chain(styles) {
        let m = lost.entry(kind).or_insert(0);
        *m = m.saturating_add(n);
    }
    // The lock-position flag of attributes (DXF group 280) exists only from 2007 (#4584).
    // Count the committed drawing: a REFEDIT's working copies are not what the save writes.
    if version < Version::R2007 {
        let n = lock_position_attribs(&d.committed());
        if n > 0 {
            lost.insert("attribute lock position".into(), n);
        }
    }
    lost
}

/// What a file at `path` leaves out of `d`, written at `version`: empty when it keeps everything.
pub(crate) fn lost_writing(d: &Drawing, path: &str, version: Version) -> std::collections::BTreeMap<String, usize> {
    let d = &*d.committed();
    if !is_dxf_file(path) {
        return if drops_unknown(path) { not_saved_as(d, version) } else { Default::default() };
    }
    dxf_lost(d, version)
}

/// Report what the file `path`, just written from the active document (what EXPORT writes: the
/// block while the Block Editor is open) at version `asked` (else its own), left out.
pub(in crate::cmd) fn report_loss(s: &mut Session, r: &mut Value, path: &str, asked: Option<Version>) {
    let Ok(d) = s.state().map(crate::DocState::shown_drawing) else { return };
    let d = &*d;
    let version = asked.unwrap_or_else(|| own_version(d, path));
    let lost = lost_writing(d, path, version);
    let notes = if drops_unknown(path) { dwg_notes(d) } else { Vec::new() };
    report_lost(s, r, path, version, &lost);
    report_dwg_notes(s, r, notes);
}

/// Say on the command line what the file `path`, written at `version`, couldn't keep (`lost`),
/// in the words for that kind of file, and list it in the result's `notSaved`.
pub(crate) fn report_lost(s: &mut Session, r: &mut Value, path: &str, version: Version, lost: &std::collections::BTreeMap<String, usize>) {
    match lost_message(path, version, lost) {
        Some(msg) => s.echo(msg),
        None => return,
    }
    if let Some(o) = r.as_object_mut() {
        o.insert("notSaved".into(), json!(lost));
    }
}

/// The command-line warning for what a file at `path` written at `version` left out, or `None`
/// when it kept everything.
pub(crate) fn lost_message(path: &str, version: Version, lost: &std::collections::BTreeMap<String, usize>) -> Option<String> {
    if !is_dxf_file(path) {
        return not_saved_message(lost);
    }
    if lost.is_empty() {
        return None;
    }
    // Solids (#2334) and, before 2007, proxies and what goes with them (#3229) or, from 2013, visual
    // styles (#4785), each with its reason.
    let list = |solids: bool| -> Vec<String> {
        lost.iter()
            .filter(|(t, _)| t.as_str() != "attribute lock position" && t.as_str() != DWG_NATIVE_RECORDS)
            .filter(|(t, _)| MODELER_TYPES.iter().any(|m| t.eq_ignore_ascii_case(m)) == solids)
            .map(|(t, n)| format!("{n} {t}"))
            .collect()
    };
    let mut parts = Vec::new();
    if lost.contains_key(DWG_NATIVE_RECORDS) {
        parts.push(
            "DXF does not preserve native DWG records (document properties, file dependencies or plug-in data). Keep the original DWG.".to_string(),
        );
    }
    let solids = list(true);
    if !solids.is_empty() {
        let why = if version >= Version::R2013 {
            "2013 and later keep ACIS geometry in a data store these entities have no record in; save as 2010 or earlier to keep them"
        } else {
            "2010 and earlier have no data store, where these entities keep their ACIS geometry; save as 2013 or later to keep them"
        };
        parts.push(format!("Not saved in the DXF file ({why}): {}", solids.join(", ")));
    }
    let others = list(false);
    if !others.is_empty() {
        let why = if version >= Version::R2013 {
            "visual styles in the layout of 2010 and earlier files, and the objects that go with them; views open in the default style; save as 2010 or earlier to keep them"
        } else {
            "proxies that keep their strings apart from their data, which DXF before 2007 can't hold, and the objects that go with them; save as 2007 or later to keep them"
        };
        parts.push(format!("Not saved in the DXF file ({why}): {}", others.join(", ")));
    }
    if let Some(n) = lost.get("attribute lock position") {
        parts.push(format!("Not saved in the DXF file (the lock-position flag of attributes exists only in 2007 and later; save as 2007 or later to keep it): {n} attribute lock position"));
    }
    Some(parts.join(" "))
}

/// Whether saving to `path` leaves out the entities [`not_saved`] counts: DWG does (the DWG
/// bridge drops types it doesn't know); DXF writes them back as read.
pub fn drops_unknown(path: impl AsRef<std::path::Path>) -> bool {
    Format::from_path(path).is_some_and(Format::drops_unknown)
}

/// Say on the command line what the file couldn't keep, and list it in the result's `notSaved`.
fn report_not_saved(s: &mut Session, r: &mut Value, lost: &std::collections::BTreeMap<String, usize>) {
    let Some(msg) = not_saved_message(lost) else { return };
    s.echo(msg);
    if let Some(o) = r.as_object_mut() {
        o.insert("notSaved".into(), json!(lost));
    }
}

/// A file save and `document.bytes` describe the same omissions, captured before
/// changing the host drawing's file identity or version.
pub(super) fn report_saved(s: &mut Session, r: &mut Value, path: &str, version: Version, lost: &std::collections::BTreeMap<String, usize>) {
    if drops_unknown(path) {
        report_not_saved(s, r, lost);
        let notes = s.try_state().map(|st| dwg_notes(st.drawing())).unwrap_or_default();
        report_dwg_notes(s, r, notes);
    } else if is_dxf_file(path) {
        report_lost(s, r, "drawing.dxf", version, lost);
    }
}

pub fn left_out_message(d: &Drawing, path: &str) -> Option<String> {
    let version = own_version(d, path);
    lost_message(path, version, &lost_writing(d, path, version))
}

fn lock_position_attribs(d: &Drawing) -> usize {
    let count = |e: &cadcraft_doc::Entity| match &e.kind {
        cadcraft_doc::EntityKind::Insert(i) => i.attribs.iter().filter(|a| a.modes.lock_position).count(),
        cadcraft_doc::EntityKind::AttDef(a) => usize::from(a.modes.lock_position),
        _ => 0,
    };
    d.model.iter().map(|e| count(e)).sum::<usize>()
        + d.layouts.iter().map(|l| l.entities.iter().map(|e| count(e)).sum::<usize>()).sum::<usize>()
        + d.blocks
            .values()
            .filter(|b| b.xref_path.is_none() && !b.name.contains('|'))
            .map(|b| b.entities.iter().map(|e| count(e)).sum::<usize>())
            .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    /// Notes join the warnings a result already has instead of replacing them, and are said on
    /// the command line.
    #[test]
    fn notes_are_added_to_the_warnings_a_result_has() {
        let mut s = Session::new();
        let mut r = json!({ "warnings": ["kept"] });
        super::report_notes(&mut s, &mut r, vec!["added".into()]);
        assert_eq!(r["warnings"], json!(["kept", "added"]));
        let mut r = json!({});
        super::report_notes(&mut s, &mut r, Vec::new());
        assert!(r.get("warnings").is_none());
        super::report_notes(&mut s, &mut r, vec!["first".into()]);
        assert_eq!(r["warnings"], json!(["first"]));
        assert!(s.log.ends_with(&["added".to_string(), "first".to_string()]), "{:?}", s.log);
    }
}
