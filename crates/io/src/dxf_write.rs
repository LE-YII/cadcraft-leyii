//! Drawing → DXF (AC1015 / R2000 structure, readable by every DXF consumer since 2000). Later
//! versions keep that structure and differ in `$ACADVER`, from 2004 in CLASS instance counts and
//! the newer DIMSTYLE groups, and from 2007 in UTF-8 text (the caller picks the text encoding) and
//! MULTILEADER entities (older files get LEADER + MTEXT).

use std::collections::{HashMap, HashSet};

use cadcraft_color::Color;
use cadcraft_doc::{
    AssocSnap, Attrib, Block, Common, DimAssoc, DimKind, DimStyle, Dimension, Drawing, Entity, EntityKind, EntityStore, Gradient, Group, HAlign,
    HVal, Handle, Hatch, Layout, Leader, Line, Lineweight, LwPolyline, MLeader, MLeaderStyle, MText, PageSetup, Point, Solid, Space, Table,
    TableStyle, Text, Transparency, Ucs, VAlign, VportConfig, VportTile,
};
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use craft_dxf::{Tag, Version};

use crate::dxf_ext::{self, DimVal, K};

mod assoc;
mod blocks;
mod common;
#[cfg(test)]
pub(crate) use common::{attdef_definition_visits, reset_attdef_definition_visits};
mod ctx;
#[cfg(test)]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod dwg_stages;
mod entity;
mod header;
mod layout;
mod objects;
mod proxy;
pub use proxy::proxies_lost;
mod sections;

#[cfg(test)]
pub(crate) use assoc::polyline_vertex_ref;
pub(crate) use blocks::is_generated_arrow;
#[cfg(test)]
pub(crate) use blocks::table_block_entities;
use ctx::Ctx;
use entity::entity;
pub(crate) use header::code_page;
use sections::tags_for;

struct W {
    t: Vec<Tag>,
    next: u64,
    /// Handles the drawing's objects already hold: structural records skip them, so writing a
    /// file whose own handles sit near the top of the range never repeats a handle (#913).
    used: HashSet<u64>,
    /// Upper-case plot style name → its `ACDBPLACEHOLDER` handle (group 390 of layers and objects).
    pstyles: HashMap<String, String>,
    /// Upper-case layer name → its LAYER table record handle (group 331/341 of viewports).
    layers: HashMap<String, String>,
    /// Upper-case UCS name → its UCS table record handle (groups 345 and 346 of viewports).
    ucss: HashMap<String, String>,
    /// Active VPORT group-345 tags (their index in `t`) waiting for the handle of the named UCS
    /// (upper case) they refer to, filled in after the UCS table is written.
    vport_ucs: Vec<(usize, String)>,
    /// Persistent reactors of source geometry: the associative hatches and DIMASSOC objects
    /// that follow it (groups `{ACAD_REACTORS 330 …}`).
    reactors: HashMap<Handle, Vec<String>>,
    /// Extension dictionaries of annotative objects (their annotation scale contexts, see
    /// [`crate::dxf_anno`]), by object; a dimension's DIMASSOC dictionary is written by its own.
    xdicts: HashMap<Handle, String>,
}

/// Where the writer's own records (tables, objects, dictionaries) start numbering: above every
/// object handle and the drawing's seed, with headroom for handles the drawing allocates next.
fn structural_start(d: &Drawing) -> u64 {
    let highest = entity_handles(d).max().unwrap_or(0);
    d.handseed.max(0x100).max(highest.saturating_add(1)).saturating_add(0x1000)
}

/// Every handle an object holds, plus the drawing's next one.
fn entity_handles(d: &Drawing) -> impl Iterator<Item = u64> + '_ {
    let model = d.model.iter().map(|e| e.handle.0);
    let layouts = d.layouts.iter().flat_map(|l| l.entities.iter()).map(|e| e.handle.0);
    let blocks = d.blocks.values().flat_map(|b| b.entities.iter()).map(|e| e.handle.0);
    model.chain(layouts).chain(blocks).chain(std::iter::once(d.handseed))
}

impl W {
    fn s(&mut self, c: i32, v: impl Into<String>) {
        self.t.push(Tag::s(c, v));
    }
    fn f(&mut self, c: i32, v: f64) {
        self.t.push(Tag::f(c, v));
    }
    fn i(&mut self, c: i32, v: i64) {
        self.t.push(Tag::i(c, v));
    }
    fn p(&mut self, c: i32, p: Vec3) {
        self.f(c, p.x);
        self.f(c + 10, p.y);
        self.f(c + 20, p.z);
    }
    fn p2(&mut self, c: i32, p: Vec2) {
        self.f(c, p.x);
        self.f(c + 10, p.y);
    }
    fn h(&mut self) -> String {
        format!("{:X}", self.next_handle())
    }
    /// A new handle for a record the drawing doesn't hold (as [`W::h`]).
    ///
    /// Skips every handle in use, so a file object carrying a handle above the seed (the
    /// reserved band) is not handed out again, and wraps into that band if the writer runs off
    /// the top of the range. Each handle skipped is one in use, so the walk is bounded by their
    /// count.
    fn next_handle(&mut self) -> u64 {
        for _ in 0..self.used.len().saturating_add(1) {
            let h = self.next;
            self.next = h.checked_add(1).unwrap_or(cadcraft_doc::HANDLE_LIMIT);
            if self.used.insert(h) {
                return h;
            }
        }
        self.next
    }
    /// A `102 {NAME` … `102 }` group of handles.
    fn group(&mut self, name: &str, code: i32, handles: &[&str]) {
        self.s(102, format!("{{{name}"));
        for h in handles {
            self.s(code, *h);
        }
        self.s(102, "}");
    }
    /// A dimension variable as a group (DIMSTYLE records) or as an xdata value (DSTYLE).
    fn dimval(&mut self, code: i32, v: DimVal, xdata: bool) {
        match v {
            DimVal::Real(x) => self.f(if xdata { 1040 } else { code }, x),
            DimVal::Int(i) => self.i(if xdata { 1070 } else { code }, i),
            DimVal::Str(t) => {
                if xdata || !t.is_empty() {
                    self.s(if xdata { 1000 } else { code }, t);
                }
            }
            DimVal::Handle(h) => {
                if xdata {
                    self.s(1005, h);
                } else if h != "0" {
                    self.s(code, h);
                }
            }
        }
    }
    fn xdata(&mut self, tags: Vec<Tag>) {
        self.t.extend(tags);
    }
}

/// Write a drawing as ASCII DXF.
/// The drawing as R2000 ASCII DXF.
pub fn write(d: &Drawing) -> String {
    craft_dxf::write_ascii(&tags(d, Version::R2000))
}

/// The drawing's DXF tags, declaring `version` in `$ACADVER`.
pub fn tags(d: &Drawing, version: Version) -> Vec<Tag> {
    tags_kept(d, version).0
}

/// [`tags`], with the foreign objects the file keeps, by their handles in the drawing.
fn tags_kept(d: &Drawing, version: Version) -> (Vec<Tag>, std::collections::HashSet<cadcraft_doc::Handle>) {
    let (mut tags, kept, _) = sections::tags_kept_for(d, version, version, version < Version::R2004, false);
    // Kept proxies in this version's layout (#3229). Not for the DWG bridge, whose writer reads
    // them in the layout of the DWG they came from.
    proxy::proxy_layout(&mut tags, version);
    capitalize_lookup_marker(&mut tags);
    (tags, kept)
}

/// AutoCAD's object-record subclass marker for a lookup parameter is `AcDbBlockLookUpParameter`,
/// with a capital U, and it discards a DXF that writes any other spelling. The DWG bridge's reader
/// (acadrust) matches the marker exactly and knows only the lower-case form, so a drawing read from
/// a DWG carries that here; ordinary DXF output is where it must be spelled AutoCAD's way.
fn capitalize_lookup_marker(tags: &mut [Tag]) {
    for t in tags.iter_mut().filter(|t| t.code == 100) {
        if t.str().trim().eq_ignore_ascii_case("AcDbBlockLookupParameter") {
            *t = Tag::s(100, "AcDbBlockLookUpParameter");
        }
    }
}

/// One record written after an entity's own, at `index`: an INSERT's ATTRIB, then its SEQEND
/// (items of a POLYLINE's sequence are not records `entnext` reaches yet). The record's type name
/// and groups without its `0` group; its handle (5) and owner (330) are left out: it has no
/// handle of its own in the drawing (the writer makes one per file), and its owner is the entity.
/// `None` past the last record, and for an entity written as a single record. AutoLISP's
/// `entnext` and `entget` read one record at a time through it, never writing the entity's other
/// records.
pub fn entity_sub_record(d: &Drawing, e: &Entity, index: usize) -> Option<(String, Vec<Tag>)> {
    let cadcraft_doc::EntityKind::Insert(i) = &e.kind else { return None };
    if i.attribs.is_empty() {
        return None;
    }
    let mut w = W {
        t: Vec::new(),
        next: d.handseed.max(0x100).saturating_add(0x1000),
        used: HashSet::new(),
        pstyles: HashMap::new(),
        layers: HashMap::new(),
        ucss: HashMap::new(),
        vport_ucs: Vec::new(),
        reactors: HashMap::new(),
        xdicts: HashMap::new(),
    };
    let cx = Ctx { target: Version::R2018, legacy_columns: true, ..Ctx::default() };
    match i.attribs.get(index) {
        Some(a) => {
            let base = d.block(&i.block).and_then(|b| common::attdef_base(b, &a.tag));
            entity::attrib_record(&mut w, d, e, index, a, base, &cx);
        }
        None if index == i.attribs.len() => entity::seqend_record(&mut w, e),
        None => return None,
    }
    let mut tags = w.t.into_iter();
    let kind = tags.next().filter(|t| t.code == 0).map(|t| t.value.as_str())?;
    let mut tags: Vec<Tag> = tags.filter(|t| t.code != 5 && t.code != 330).collect();
    // Strings as AutoLISP sees them (`10^2`, not the file's `10^ 2`), as in `entity_groups`.
    crate::dxf_read::mtext_dxf::map_text_groups(&kind, &mut tags, crate::dxf_read::mtext_dxf::decode_line);
    Some((kind, tags))
}
/// The most dash elements a linetype keeps in a DWG. The DWG writer (acadrust) stores the count in
/// one byte, so a longer pattern would come back with its count modulo 256 (none at all for 256),
/// and a DWG save keeps the first 255 instead ([`dwg_notes`] says so).
pub const DWG_MAX_LINETYPE_ELEMENTS: usize = 255;

/// The R2000 DXF the DWG bridge converts to a `dwg` version DWG: its entity types are the DWG
/// version's (MULTILEADER from 2007), and its linetypes have at most
/// [`DWG_MAX_LINETYPE_ELEMENTS`] elements.
pub(crate) fn dwg_bridge(d: &Drawing, dwg: Version) -> (String, craft_dwg::Unwritten) {
    let (mut tags, unwritten) = dwg_view(d, dwg);
    bridge_markers(&mut tags);
    (craft_dxf::write_ascii(&tags), unwritten)
}

fn dwg_view(d: &Drawing, dwg: Version) -> (Vec<Tag>, craft_dwg::Unwritten) {
    let (mut tags, kept, _) = sections::tags_kept_for(d, Version::R2000, dwg, false, true);
    let mut unwritten = craft_dwg::Unwritten::new();
    if dwg == Version::R2007 && d.foreign.version.as_deref() != Some(dwg.code()) {
        let omitted = legacy_visualstyles_kept(d, &kept);
        if omitted != 0 {
            let mut source = d.clone();
            std::sync::Arc::make_mut(&mut source.foreign).objects.retain(|object| !legacy_visual_style(object));
            tags = tags_for(&source, Version::R2000, dwg, false);
            unwritten.insert("VISUALSTYLE".into(), omitted);
        }
    }
    if dwg < Version::R2013 {
        // Count exactly what made it through class selection, placement and owner pruning.
        let (mut objects, mut entities) = legacy_proxy_counts(&d.committed());
        if objects != 0 || entities != 0 {
            for t in tags.iter().filter(|t| t.code == 0) {
                let Some(kind) = t.str_ref() else { continue };
                if kind.trim().eq_ignore_ascii_case("ACAD_PROXY_OBJECT") {
                    objects = objects.saturating_sub(1);
                } else if kind.trim().eq_ignore_ascii_case("ACAD_PROXY_ENTITY") {
                    entities = entities.saturating_sub(1);
                }
            }
            for (kind, n) in [("ACAD_PROXY_OBJECT", objects), ("ACAD_PROXY_ENTITY", entities)] {
                if n != 0 {
                    unwritten.insert(kind.into(), n);
                }
            }
        }
    }
    (tags, unwritten)
}

fn legacy_proxy_counts(d: &Drawing) -> (usize, usize) {
    let objects = d.foreign.objects.iter().filter(|o| o.kind.trim().eq_ignore_ascii_case("ACAD_PROXY_OBJECT")).count();
    let entities = crate::dxf_raw::all_entities(d)
        .filter(|e| matches!(&e.kind, EntityKind::Unknown(u) if u.dxf_type.trim().eq_ignore_ascii_case("ACAD_PROXY_ENTITY")))
        .count();
    (objects, entities)
}

/// Version-specific DWG omissions. Includes all pre-2013 proxies; the engine falls back
/// to its conservative estimate only when the host has no compatibility hook.
pub fn dwg_compat_lost(d: &Drawing, version: Version) -> craft_dwg::Unwritten {
    if version >= Version::R2013 {
        return craft_dwg::Unwritten::new();
    }
    let downgrade = version == Version::R2007 && d.foreign.version.as_deref() != Some(version.code());
    if legacy_proxy_counts(d) == (0, 0) && !(downgrade && d.foreign.objects.iter().any(legacy_visual_style)) {
        return craft_dwg::Unwritten::new();
    }
    dwg_view(d, version).1
}

/// What a DWG keeps of `d` only in part, as notes for the user: one counting the linetypes with
/// more dash elements than a DWG counts, which it saves with their first
/// [`DWG_MAX_LINETYPE_ELEMENTS`]. Empty when the DWG keeps every linetype whole.
pub fn dwg_notes(d: &Drawing) -> Vec<String> {
    let max = DWG_MAX_LINETYPE_ELEMENTS;
    if d.linetypes.iter().all(|l| l.pattern.len() <= max) {
        return Vec::new();
    }
    // The writer decides which linetypes the file holds (an xref's own only when a layer uses
    // them), so it does the counting; the LTYPE table is the same in every DWG version.
    let (_, _, cut) = sections::tags_kept_for(d, Version::R2000, Version::R2004, false, true);
    match cut {
        0 => Vec::new(),
        1 => vec![format!("DWG: 1 linetype has more than {max} dash elements; only its first {max} were saved.")],
        n => vec![format!("DWG: {n} linetypes have more than {max} dash elements; only the first {max} of each were saved.")],
    }
}

fn legacy_visualstyles_kept(d: &Drawing, kept: &HashSet<cadcraft_doc::Handle>) -> usize {
    d.foreign.objects.iter().filter(|object| kept.contains(&object.handle) && legacy_visual_style(object)).count()
}

/// The fixed-property VISUALSTYLE layout in the 2007/2010 DXF Reference has no 176/177
/// property pairs. Only same-version 2007 saves get checked legacy output.
fn legacy_visual_style(object: &cadcraft_doc::foreign::ForeignObject) -> bool {
    if !object.kind.trim().eq_ignore_ascii_case("VISUALSTYLE") {
        return false;
    }
    let mut properties = object.tags.iter().skip_while(|tag| tag.code != 100 || tag.value.trim() != "AcDbVisualStyle");
    properties.next();
    let mut fixed = false;
    for tag in properties.take_while(|tag| tag.code != 100 && tag.code < 1000) {
        if matches!(tag.code, 176 | 177) {
            return false;
        }
        fixed |= matches!(tag.code, 40 | 71);
    }
    fixed
}

/// Proxy type names and lookup-parameter subclass names must match the bridge reader's spelling.
/// Ordinary DXF output retains source spellings.
fn bridge_markers(tags: &mut [Tag]) {
    for tag in tags.iter_mut().filter(|tag| tag.code == 0) {
        for name in ["ACAD_PROXY_ENTITY", "ACAD_PROXY_OBJECT"] {
            if tag.str().trim().eq_ignore_ascii_case(name) {
                *tag = Tag::s(0, name);
                break;
            }
        }
    }
    for t in tags.iter_mut().filter(|t| t.code == 100) {
        if t.str().trim().eq_ignore_ascii_case("AcDbBlockLookupParameter") {
            *t = Tag::s(100, "AcDbBlockLookupParameter");
        }
    }
}

/// One entity's DXF groups, as the writer stores them, without its `0` group: its type name
/// and the groups of its record (an entity written as several records, a POLYLINE and its
/// VERTEXes, gives its first). Handles of objects outside the entity (owner, styles) are left
/// out. AutoLISP's `entget` is built on it.
pub fn entity_groups(d: &Drawing, e: &Entity) -> (String, Vec<Tag>) {
    // A handle the writer makes here goes only on the entity's later records (VERTEX, ATTRIB,
    // SEQEND), which are dropped below, so no walk over the drawing's handles is needed: AutoLISP
    // calls this once per entity, and that walk would make a loop over a drawing quadratic.
    let mut w = W {
        t: Vec::new(),
        next: d.handseed.max(0x100).saturating_add(0x1000),
        used: HashSet::new(),
        pstyles: HashMap::new(),
        layers: HashMap::new(),
        ucss: HashMap::new(),
        vport_ucs: Vec::new(),
        reactors: HashMap::new(),
        xdicts: HashMap::new(),
    };
    let cx = Ctx { target: Version::R2018, legacy_columns: true, ..Ctx::default() };
    let paper = d.space_of(e.handle).is_some_and(|s| !matches!(s, cadcraft_doc::Space::Model));
    entity(&mut w, d, e, "0", paper, &cx);
    let mut tags = w.t.into_iter();
    let kind = tags.next().filter(|t| t.code == 0).map(|t| t.value.as_str()).unwrap_or_default();
    let mut tags: Vec<Tag> = tags.take_while(|t| t.code != 0).filter(|t| t.code != 330).collect();
    // Strings as AutoLISP sees them: `10^2`, not the file's `10^ 2`.
    crate::dxf_read::mtext_dxf::map_text_groups(&kind, &mut tags, crate::dxf_read::mtext_dxf::decode_line);
    (kind, tags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxf_object_records_spell_the_lookup_marker_autocads_way() {
        let mut tags = vec![Tag::s(0, "BLOCKLOOKUPPARAMETER"), Tag::s(100, "AcDbBlockLookupParameter"), Tag::s(94, "0")];
        capitalize_lookup_marker(&mut tags);
        assert_eq!(tags[1].str().trim(), "AcDbBlockLookUpParameter", "the object-record marker AutoCAD requires");
        // The action's marker is a different class and stays as it is, and a marker already
        // spelled AutoCAD's way is left alone.
        let mut action = vec![Tag::s(100, "AcDbBlockLookupAction")];
        capitalize_lookup_marker(&mut action);
        assert_eq!(action[0].str().trim(), "AcDbBlockLookupAction");
        capitalize_lookup_marker(&mut tags);
        assert_eq!(tags[1].str().trim(), "AcDbBlockLookUpParameter");
    }
}
