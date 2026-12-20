//! Same-version native merge. Operate on a fresh, strict decode, never the
//! proxy-adapted viewing document. Nothing leaves the worker before readback.
use crate::delta::{Edit, LIMIT, LINKED, MISMATCH, Owner, Shape, UNSUPPORTED, VERSION};
use acadrust::entities::{Arc, Circle, EntityType, Line, Point};
use acadrust::objects::ObjectType;
use acadrust::types::Vector3;
use acadrust::{CadDocument, DwgReader, DwgWriter, DxfVersion, Handle};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;

mod links;

pub(super) fn guard_references(doc: &CadDocument, touched: &HashSet<Handle>) -> Result<(), String> {
    links::guard(doc, touched)
}

pub(super) fn required(doc: &CadDocument) -> bool {
    doc.entities().any(|e| matches!(e, EntityType::Unknown(u) if u.dwg_type_code >= 500))
        || doc.objects.values().any(|o| matches!(o, ObjectType::Unknown { raw_dxf_codes: None, .. }))
}

fn read(bytes: &[u8], version: &str) -> Result<CadDocument, String> {
    if bytes.len() > crate::Limits::DEFAULT.max_dwg_bytes {
        return Err(LIMIT.into());
    }
    if version.len() != 6 || !bytes.starts_with(version.as_bytes()) {
        return Err(VERSION.into());
    }
    let result = DwgReader::from_stream(Cursor::new(bytes)).read_with_stats().map_err(|_| MISMATCH)?;
    if !result.stats.record_stream_read
        || result.stats.skipped_source_records != 0
        || result.stats.diagnostics.iter().any(|d| d.code == "file-dependencies-decode-failed")
        || result.document.version != DxfVersion::from_version_string(version)
        || !required(&result.document)
    {
        return Err(MISMATCH.into());
    }
    Ok(result.document)
}

pub(super) fn entity(shape: Shape) -> Result<EntityType, String> {
    let point = |[x, y, z]: [f64; 3]| {
        if x.is_finite() && y.is_finite() && z.is_finite() { Ok(Vector3::new(x, y, z)) } else { Err(UNSUPPORTED) }
    };
    Ok(match shape {
        Shape::Line(a, b) if a != b => EntityType::Line(Line::from_points(point(a)?, point(b)?)),
        Shape::Circle(c, r) if r.is_finite() && r > 0.0 => EntityType::Circle(Circle::from_center_radius(point(c)?, r)),
        Shape::Arc(c, r, a, b) if r.is_finite() && r > 0.0 && a.is_finite() && b.is_finite() => {
            EntityType::Arc(Arc::from_center_radius_angles(point(c)?, r, a, b))
        }
        Shape::Point(p) => {
            let v = point(p)?;
            EntityType::Point(Point::from_coords(v.x, v.y, v.z))
        }
        _ => return Err(UNSUPPORTED.into()),
    })
}

pub(super) fn geometry(e: &EntityType) -> Option<Shape> {
    let p = |v: Vector3| [v.x, v.y, v.z];
    match e {
        EntityType::Line(l) => Some(Shape::Line(p(l.start), p(l.end))),
        EntityType::Circle(c) => Some(Shape::Circle(p(c.center), c.radius)),
        EntityType::Arc(a) => Some(Shape::Arc(p(a.center), a.radius, a.start_angle, a.end_angle)),
        EntityType::Point(t) if t.x_axis_angle == 0.0 => Some(Shape::Point(p(t.location))),
        _ => None,
    }
}

pub(super) fn update(e: &mut EntityType, shape: Shape) -> Result<(), String> {
    // Preserve all native properties not represented by the editor.
    match (e, entity(shape)?) {
        (EntityType::Line(l), EntityType::Line(n)) => {
            l.start = n.start;
            l.end = n.end;
        }
        (EntityType::Circle(c), EntityType::Circle(n)) => {
            c.center = n.center;
            c.radius = n.radius;
        }
        (EntityType::Arc(a), EntityType::Arc(n)) => {
            a.center = n.center;
            a.radius = n.radius;
            a.start_angle = n.start_angle;
            a.end_angle = n.end_angle;
        }
        (EntityType::Point(p), EntityType::Point(n)) => p.location = n.location,
        _ => return Err(UNSUPPORTED.into()),
    }
    Ok(())
}

struct Spaces {
    layouts: HashMap<String, Handle>,
    members: HashMap<Handle, Handle>,
}
impl Spaces {
    fn index(doc: &CadDocument) -> Result<Self, String> {
        let mut layouts = HashMap::new();
        let mut members = HashMap::new();
        for o in doc.objects.values() {
            if let ObjectType::Layout(l) = o
                && layouts.insert(l.name.clone(), l.block_record).is_some()
            {
                return Err(UNSUPPORTED.into());
            }
        }
        for b in doc.block_records.iter() {
            for &h in &b.entity_handles {
                if members.insert(h, b.handle).is_some() {
                    return Err(UNSUPPORTED.into());
                }
            }
        }
        Ok(Self { layouts, members })
    }
    fn owner(&self, doc: &CadDocument, owner: &Owner) -> Result<Handle, String> {
        let h = match owner {
            Owner::Model => Some(doc.header.model_space_block_handle),
            Owner::Layout(name) => self.layouts.get(name).copied(),
            Owner::Block(name) => doc.block_records.get(name).filter(|b| b.xref_path.is_empty() && b.layout.is_null()).map(|b| b.handle),
        };
        h.filter(|h| !h.is_null()).ok_or_else(|| UNSUPPORTED.into())
    }
}

fn apply(doc: &mut CadDocument, edits: &[Edit]) -> Result<(), String> {
    let index = Spaces::index(doc)?;
    // add_entity locates the owner by scanning block records. Bound the
    // product as well as the number of edits on drawings with many blocks.
    let adds = edits.iter().filter(|e| e.before.is_none()).count();
    if adds.saturating_mul(doc.block_records.iter().count()) > 50_000_000 {
        return Err(LIMIT.into());
    }
    let mut seen = HashSet::new();
    let mut removed = HashSet::new();
    let floor = doc.next_handle().max(doc.header.handle_seed);
    for edit in edits {
        let h = Handle::new(edit.handle);
        if h.is_null()
            || edit.handle >= i64::MAX as u64
            || !seen.insert(h)
            || edit.layer.len() > crate::delta::MAX_NAME
            || !doc.layers.contains(&edit.layer)
        {
            return Err(UNSUPPORTED.into());
        }
        let owner = index.owner(doc, &edit.owner)?;
        if let Some(old) = edit.before {
            let e = doc.get_entity(h).ok_or(UNSUPPORTED)?;
            let c = e.common();
            if geometry(e) != Some(old) || index.members.get(&h) != Some(&owner) || c.layer != edit.layer {
                return Err(UNSUPPORTED.into());
            }
            if c.xdictionary_handle.is_some() || !c.reactors.is_empty() || !c.extended_data.is_empty() || c.graphic_data.is_some() {
                return Err(LINKED.into());
            }
            if edit.after.is_none() {
                removed.insert(h);
            }
        } else if edit.handle < floor || doc.get_entity(h).is_some() || doc.objects.contains_key(&h) || edit.after.is_none() {
            return Err(UNSUPPORTED.into());
        }
    }
    links::guard(doc, &seen)?;
    for edit in edits {
        let h = Handle::new(edit.handle);
        match (edit.before, edit.after) {
            (Some(_), Some(shape)) => update(doc.get_entity_mut(h).ok_or(UNSUPPORTED)?, shape)?,
            (None, Some(shape)) => {
                let mut new = entity(shape)?;
                let c = new.common_mut();
                c.handle = h;
                c.owner_handle = index.owner(doc, &edit.owner)?;
                c.layer.clone_from(&edit.layer);
                doc.add_entity(new).map_err(|_| UNSUPPORTED)?;
            }
            (Some(_), None) => {
                doc.remove_entity_arc(h).ok_or(UNSUPPORTED)?;
            }
            _ => return Err(UNSUPPORTED.into()),
        }
    }
    if !removed.is_empty() {
        for block in doc.block_records.iter_mut() {
            block.entity_handles.retain(|h| !removed.contains(h));
        }
    }
    Ok(())
}

fn verify(doc: &CadDocument, saved: &CadDocument, edits: &[Edit]) -> Result<(), String> {
    if doc.summary_info != saved.summary_info
        || doc.file_dependencies != saved.file_dependencies
        || doc.entities().count() != saved.entities().count()
    {
        return Err(MISMATCH.into());
    }
    let index = Spaces::index(saved)?;
    for edit in edits {
        let h = Handle::new(edit.handle);
        let owner = index.owner(saved, &edit.owner)?;
        let matches = match (saved.get_entity(h), edit.after) {
            (Some(e), Some(s)) => geometry(e) == Some(s) && index.members.get(&h) == Some(&owner) && e.common().layer == edit.layer,
            (None, None) => !index.members.contains_key(&h) && !saved.objects.contains_key(&h),
            _ => false,
        };
        if !matches {
            return Err(MISMATCH.into());
        }
    }
    links::verify(doc, saved, &index)?;
    crate::legacy_check::verify(doc, saved, &HashSet::new()).map_err(|_| MISMATCH.into())
}

/// Same-version geometry edits never change XRecords. The pinned codec otherwise
/// rebuilds fully decoded records, which can drop persistent reactors. Ask for
/// raw passthrough only while writing; verify against the original decoded state.
pub(super) fn write_native(doc: &mut CadDocument) -> Result<Vec<u8>, String> {
    let mut restore = Vec::new();
    for (&h, obj) in &mut doc.objects {
        if let ObjectType::XRecord(x) = obj
            && x.entries_complete
            && x.raw_dwg_version == Some(doc.version)
            && x.raw_dwg_data.is_some()
        {
            restore.push(h);
            x.entries_complete = false;
        }
    }
    let result = DwgWriter::write_to_vec(doc);
    for h in restore {
        let Some(ObjectType::XRecord(x)) = doc.objects.get_mut(&h) else { return Err(MISMATCH.into()) };
        x.entries_complete = true;
    }
    result.map_err(|_| MISMATCH.into())
}

pub(super) fn run(source: &[u8], version: &str, frame: &[u8]) -> Result<Vec<u8>, String> {
    if frame.len() > crate::delta::MAX_DELTA {
        return Err(LIMIT.into());
    }
    std::panic::catch_unwind(|| {
        let edits: Vec<Edit> = serde_json::from_slice(frame).map_err(|_| UNSUPPORTED)?;
        if edits.len() > crate::delta::MAX_EDITS || edits.is_empty() {
            return Err(LIMIT.into());
        }
        let mut doc = read(source, version)?;
        apply(&mut doc, &edits)?;
        let bytes = write_native(&mut doc)?;
        let saved = read(&bytes, version)?;
        verify(&doc, &saved, &edits)?;
        Ok(bytes)
    })
    .map_err(|_| MISMATCH)?
}
