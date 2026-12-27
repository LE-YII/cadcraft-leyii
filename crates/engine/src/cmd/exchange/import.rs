//! IMPORT and PDFIMPORT share placement, drawing adoption and selection updates.
use std::collections::BTreeMap;
use std::sync::Arc;

use cadcraft_doc::{Drawing, Entity, EntityKind};
use cadcraft_geom::{Bounds2, Mat3, Vec2};
use serde_json::{Value, json};

use crate::cmd::file::{base64_decode, io, pdf};
use crate::cmd::{bad, point_value, str_param, view};
use crate::{Result, Session};

/// Read an import source from a path or base64 data.
fn source_file(cmd: &str, p: &Value, default_name: &str) -> Result<(Vec<u8>, String)> {
    if let Some(path) = str_param(p, "path") {
        return Ok((read_file(path)?, path.to_string()));
    }
    let data = str_param(p, "data").ok_or_else(|| bad(cmd, "`path` or `data` (base64) is required"))?;
    Ok((base64_decode(data).ok_or_else(|| bad(cmd, "invalid base64"))?, str_param(p, "name").unwrap_or(default_name).to_string()))
}

/// The bytes of the file to import, held to the automation roots.
fn read_file(_path: &str) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_read(_path).map_err(|e| bad("import", e))?;
        crate::capped_read::read_capped(std::path::Path::new(_path), crate::cmd::file::MAX_DRAWING_BYTES)
            .map_err(|e| bad("import", format!("{_path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    Err(bad("import", "paths are not available on the web; pass `data`"))
}

/// Parse the optional insertion point and scale shared by import commands.
fn placement(cmd: &str, p: &Value) -> Result<(Vec2, f64)> {
    let at = match p.get("at") {
        Some(v) => point_value(v).ok_or_else(|| bad(cmd, "`at` must be a point [x, y]"))?,
        None => Vec2::ZERO,
    };
    let scale = match p.get("scale") {
        Some(v) => {
            v.as_f64().filter(|k| k.is_finite() && (1e-9..=1e9).contains(&k.abs())).ok_or_else(|| bad(cmd, "`scale` must be a non-zero number"))?
        }
        None => 1.0,
    };
    Ok((at, scale))
}

fn source_name(name: &str) -> String {
    std::path::Path::new(name).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

pub(super) fn run_import(s: &mut Session, p: &Value) -> Result<Value> {
    let (at, scale) = placement("import", p)?;
    let (bytes, name) = source_file("import", p, "import.dxf")?;
    if pdf::is_pdf(&bytes) {
        return import_pdf(s, "import", p, &bytes, &name, at, scale);
    }
    let hooks = io().ok_or_else(|| bad("import", "file formats are not available in this build"))?;
    let mut src = (hooks.read)(&bytes, &name).map_err(|e| bad("import", e))?;
    let notes = crate::cmd::blocks::roomtag::receive(&mut src).notes();
    let imported = import_drawing(s, &src, at, scale, &source_name(&name))?;
    notes.into_iter().for_each(|n| s.echo(n));
    Ok(imported)
}

pub(super) fn run_pdfimport(s: &mut Session, p: &Value) -> Result<Value> {
    let (at, scale) = placement("pdfimport", p)?;
    let (bytes, name) = source_file("pdfimport", p, "import.pdf")?;
    if !pdf::is_pdf(&bytes) {
        return Err(bad("pdfimport", format!("{} is not a PDF file", source_name(&name))));
    }
    import_pdf(s, "pdfimport", p, &bytes, &name, at, scale)
}

fn import_pdf(s: &mut Session, cmd: &str, p: &Value, bytes: &[u8], name: &str, at: Vec2, scale: f64) -> Result<Value> {
    let (source, pages) = pdf::read_for_import(s, cmd, p, bytes)?;
    let page = p.get("page").and_then(Value::as_u64).unwrap_or(1);
    let name = source_name(name);
    let mut result = import_drawing(s, &source, at, scale, &name)?;
    if let Some(object) = result.as_object_mut() {
        object.insert("pages".into(), json!(pages));
        object.insert("page".into(), json!(page));
        object.insert("warnings".into(), json!(source.read_notes));
        let imported = source.model.len();
        let mut message = format!("{imported} objects imported from page {page} of {pages} of {name}");
        if !source.read_notes.is_empty() {
            message.push_str(". Some PDF content was omitted or approximated. See the command history for details.");
            for note in &source.read_notes {
                s.echo(note.clone());
            }
        }
        object.insert("message".into(), json!(message));
    }
    Ok(result)
}

/// Copy `src`'s model space into the current space (scaled about the origin, then moved to
/// `at`), with the layers, linetypes, styles and blocks it needs.
pub(super) fn import_drawing(s: &mut Session, src: &Drawing, at: Vec2, scale: f64, file: &str) -> Result<Value> {
    use crate::cmd::blocks::roomtag;
    // The copied dynamic blocks no longer know the blocks they came from.
    roomtag::check_copy(src, "import", src.model.iter().map(AsRef::as_ref))?;
    let m = Mat3::scale(scale, scale).then(Mat3::translate(at));
    let moved = at != Vec2::ZERO || scale != 1.0;
    let space = s.space();
    let mut copied = Vec::new();
    let mut d = s.doc()?.clone();
    let own_dim_styles: BTreeSet<String> = d.dim_styles.iter().map(|t| t.name.to_ascii_lowercase()).collect();
    let (layers, styles) = merge_tables(&mut d, src);
    let renames = Renames::new(crate::cmd::merge::block_renames(&d, src, None));
    crate::cmd::merge::rename_style_arrows(&mut d, &own_dim_styles, &renames);
    for (from, to) in &renames.exact {
        let Some(b) = src.blocks.get(from) else { continue };
        let mut nb = (**b).clone();
        nb.name = to.clone();
        crate::cmd::merge::remap_array_refs(&mut nb, &renames);
        nb.entities = Default::default();
        let mut objects = BTreeMap::new();
        for e in b.entities.iter() {
            let c = adopt(&mut d, e, &renames);
            objects.insert(e.handle, c.handle);
            nb.entities.push(c);
        }
        d.blocks.insert(to.clone(), Arc::new(nb));
        copied.push(crate::cmd::merge::CopiedBlock { from: from.clone(), to: to.clone(), objects });
    }
    roomtag::check_reused_definitions(&d, src, "import", src.model.iter().map(AsRef::as_ref), &renames)?;
    roomtag::check_transferred_blocks(&d, "import", renames.exact.values())?;
    let mut handles = Vec::new();
    let mut placed = BTreeMap::new();
    for e in src.model.iter() {
        let old = e.handle;
        let mut e = adopt(&mut d, e, &renames);
        roomtag::check_transfer(&d, "import", [&e])?;
        placed.insert(old, e.handle);
        if moved {
            e.kind.transform(&m);
        }
        d.ensure_layer(&e.common.layer);
        handles.push(e.handle);
        if let Some(st) = d.space_mut(&space) {
            st.push(e);
        }
    }
    // After the model space's objects: a dictionary's link to one of them follows it to its copy.
    let cleared = crate::cmd::merge::adopt_record_xdicts(&mut d, src, &copied, &placed);
    roomtag::relink(&mut d, &placed.into_iter().collect::<Vec<_>>());
    let notes = renames.case_notes(&d);
    *s.doc_mut()? = d;
    notes.into_iter().for_each(|n| s.echo(n));
    s.set_selection(handles.clone());
    // The objects as ZOOM Extents counts them: none on a frozen layer.
    let d = s.doc()?;
    let mut cache = cadcraft_doc::BlockBoundsCache::default();
    let boxes: Vec<Bounds2> = handles
        .iter()
        .filter_map(|h| d.entity(*h))
        .filter(|e| d.in_extents(e))
        .map(|e| cadcraft_doc::extent_bounds_cached(d, e, &mut cache))
        .collect();
    let zoomed = view::bring_into_view(s, &boxes)?;
    Ok(json!({
        "imported": handles.len(),
        "zoomed": zoomed,
        "handles": handles.iter().map(|h| h.hex()).collect::<Vec<_>>(),
        "layers": layers,
        "styles": styles,
        "blocks": renames.exact.len(),
        "clearedReferences": cleared,
        "message": format!("{} objects imported from {file}{}", handles.len(), cleared_note(cleared)),
    }))
}

/// Add the source's layers, linetypes and styles that this drawing doesn't have (a name that
/// exists keeps this drawing's definition). Returns how many layers and how many other records were added.
fn merge_tables(d: &mut Drawing, src: &Drawing) -> (usize, usize) {
    use crate::cmd::merge::merge_named as merge;
    let layers = merge(&mut d.layers, &src.layers, |l| &l.name);
    let others = merge(&mut d.linetypes, &src.linetypes, |l| &l.name)
        + merge(&mut d.text_styles, &src.text_styles, |t| &t.name)
        + merge(&mut d.dim_styles, &src.dim_styles, |t| &t.name)
        + merge(&mut d.mleader_styles, &src.mleader_styles, |t| &t.name)
        + merge(&mut d.table_styles, &src.table_styles, |t| &t.name);
    (layers, others)
}

/// A copy of a source entity for this drawing: a fresh handle, block references renamed, and
/// links to other source objects (associative dimension points) dropped.
fn adopt(d: &mut Drawing, e: &Entity, renames: &Renames) -> Entity {
    let mut e = e.clone();
    e.handle = d.new_handle();
    crate::cmd::blocks::roomtag::cut(&mut e);
    match &mut e.kind {
        EntityKind::Insert(i) => {
            if let Some(n) = renames.get(&i.block) {
                i.block = n.clone();
            }
        }
        EntityKind::Dimension(dm) => {
            dm.assoc.clear();
            if let Some(n) = dm.block.as_ref().and_then(|b| renames.get(b)) {
                dm.block = Some(n.clone());
            }
            crate::cmd::merge::rename_override_arrows(&mut dm.overrides, renames);
        }
        EntityKind::Leader(l) => crate::cmd::merge::rename_override_arrows(&mut l.overrides, renames),
        EntityKind::MLeader(m) => {
            if let Some(b) = &mut m.block
                && let Some(n) = renames.get(&b.block)
            {
                b.block = n.clone();
            }
        }
        _ => {}
    }
    e
}

pub(in crate::cmd) fn cleared_note(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "; 1 link in the blocks' extension dictionaries pointed at an object that was not copied and was removed".to_string(),
        n => format!("; {n} links in the blocks' extension dictionaries pointed at objects that were not copied and were removed"),
    }
}

use crate::cmd::merge::Renames;
use std::collections::BTreeSet;
