use crate::cmd::{bad, bool_or, point_value};
use crate::{Result, Session};
use cadcraft_doc::{Entity, EntityKind, Handle};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
type AttDefs<'d> = HashMap<&'d str, BTreeMap<cadcraft_doc::TagKey<'d>, &'d Entity>>;

/// The layer of each of an Insert's attributes (see `Attrib::effective_layer`), in order.
fn attrib_layers<'d>(d: &'d cadcraft_doc::Drawing, e: &Entity, i: &'d cadcraft_doc::Insert, cache: &mut AttDefs<'d>) -> Vec<String> {
    if i.attribs.is_empty() {
        return Vec::new();
    }
    let defs = cache.entry(i.block.as_str()).or_insert_with(|| d.block(&i.block).map(|b| b.attdefs_by_tag()).unwrap_or_default());
    i.attribs
        .iter()
        .map(|a| {
            let def = defs.get(&cadcraft_doc::TagKey(a.tag.as_str()));
            a.effective_layer(&e.common, def.map(|de| &de.common))
        })
        .collect()
}

fn entity_summary<'d>(d: &'d cadcraft_doc::Drawing, e: &'d Entity) -> Value {
    let mut v = json!({ "handle": e.handle.hex(), "type": e.kind.type_name(), "layer": e.common.layer, "color": e.common.color.name(), "transparency": crate::cmd::props::transparency_value(e.common.transparency), "geometry": e.kind });
    // Each attribute also reports the layer it is on: its `props` only hold what it sets itself.
    if let EntityKind::Insert(i) = &e.kind
        && let Some(list) = v.pointer_mut("/geometry/attribs").and_then(Value::as_array_mut)
    {
        for (a, layer) in list.iter_mut().zip(attrib_layers(d, e, i, &mut AttDefs::new())) {
            if let Some(o) = a.as_object_mut() {
                o.insert("effectiveLayer".into(), json!(layer));
            }
        }
    }
    v
}

/// The brief form of an entity (#4581): handle, type, layer and a minimal geometry — a block
/// reference as its block, placement and {TAG: value} attributes, not their full text objects;
/// a line as its endpoints; TEXT and MTEXT as the insertion point and the plain string. Kinds
/// without a compact form keep their full geometry — polylines among them, so a bulge, width or
/// elevation is never silently dropped. Attributes map by tag: repeated tags keep the last value.
fn entity_brief(e: &cadcraft_doc::Entity) -> Value {
    use cadcraft_doc::EntityKind as K;
    let geometry = match &e.kind {
        K::Line(l) => json!({ "a": l.a, "b": l.b }),
        K::Text(t) => json!({ "insert": t.insert, "text": t.value }),
        K::MText(t) => json!({ "insert": t.insert, "text": cadcraft_fonts::plain_mtext(&t.contents) }),
        K::Insert(i) => {
            let mut g = json!({
                "block": i.block, "insert": i.insert, "rotation": i.rotation, "scale": i.scale,
                "attribs": i.attribs.iter().map(|a| (a.tag.clone(), a.text.value.clone())).collect::<std::collections::BTreeMap<_, _>>(),
            });
            // A MINSERT reads as more than one reference.
            if i.cols > 1 || i.rows > 1 {
                g["cols"] = json!(i.cols);
                g["rows"] = json!(i.rows);
                g["colSpacing"] = json!(i.col_spacing);
                g["rowSpacing"] = json!(i.row_spacing);
            }
            g
        }
        _ => json!(e.kind),
    };
    json!({ "handle": e.handle.hex(), "type": e.kind.type_name(), "layer": e.common.layer, "geometry": geometry })
}

pub(super) fn run_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.state()?;
    let d = &st.doc;
    let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(200) as usize;
    let space = st.space.clone();
    let ext = d.extents(&space);
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    if let Some(store) = d.space(&space) {
        for e in store.iter() {
            *counts.entry(e.kind.type_name()).or_default() += 1;
        }
    }
    let mut out = json!({
        "title": st.title,
        "path": st.path,
        "dirty": st.is_dirty(),
        "blockEditor": st.block_editor(),
        "space": space.tab_name(),
        "entityCount": d.entity_count(),
        "counts": counts,
        "extents": if ext.is_empty() { Value::Null } else { json!([[ext.min.x, ext.min.y], [ext.max.x, ext.max.y]]) },
        "currentLayer": d.header.str("CLAYER", "0"),
        "layerCount": d.layers.len(),
        "linetypeCount": d.linetypes.len(),
        "textStyleCount": d.text_styles.len(),
        "dimStyleCount": d.dim_styles.len(),
        "blockCount": d.blocks.keys().filter(|k| !k.starts_with('*')).count(),
        "layoutCount": d.layouts.len(),
        "selection": st.shown_selection().iter().map(|h| h.hex()).collect::<Vec<_>>(),
        "undo": st.undo.iter().rev().take(20).map(|u| u.label.clone()).collect::<Vec<_>>(),
        "view": { "center": [st.view().center.x, st.view().center.y], "height": st.view().height },
        // Records of the file the drawing came from that the reader could not place.
        "skipped": { "count": d.skipped_records.values().fold(0usize, |a, n| a.saturating_add(*n)), "sections": d.skipped_records },
        // What reading the file left out, in words (a damaged DWG's unreadable object records).
        "readNotes": d.read_notes,
    });
    // The default stays a summary a large drawing's agent can read (#4585): each long list and
    // the entities themselves come only when asked.
    if bool_or(p, "layers", false)
        && let Some(o) = out.as_object_mut()
    {
        o.insert("layers".into(), json!(d.layers.iter().map(|l| json!({"name": l.name, "on": l.on, "frozen": l.frozen, "locked": l.locked, "color": l.color.name(), "linetype": l.linetype})).collect::<Vec<_>>()));
    }
    if bool_or(p, "linetypes", false)
        && let Some(o) = out.as_object_mut()
    {
        o.insert("linetypes".into(), json!(d.linetypes.iter().map(|l| l.name.clone()).collect::<Vec<_>>()));
    }
    if bool_or(p, "textStyles", false)
        && let Some(o) = out.as_object_mut()
    {
        o.insert("textStyles".into(), json!(d.text_styles.iter().map(|l| l.name.clone()).collect::<Vec<_>>()));
    }
    if bool_or(p, "dimStyles", false)
        && let Some(o) = out.as_object_mut()
    {
        o.insert("dimStyles".into(), json!(d.dim_styles.iter().map(|l| l.name.clone()).collect::<Vec<_>>()));
    }
    if bool_or(p, "blocks", false)
        && let Some(o) = out.as_object_mut()
    {
        o.insert("blocks".into(), json!(d.blocks.keys().filter(|k| !k.starts_with('*')).cloned().collect::<Vec<_>>()));
    }
    if bool_or(p, "layouts", false)
        && let Some(o) = out.as_object_mut()
    {
        o.insert("layouts".into(), json!(d.layouts.iter().map(|l| l.name.clone()).collect::<Vec<_>>()));
    }
    if bool_or(p, "entities", false)
        && let (Some(o), Some(store)) = (out.as_object_mut(), d.space(&space))
    {
        o.insert("entities".into(), Value::Array(store.iter().take(limit).map(|e| entity_summary(d, e)).collect()));
    }
    Ok(out)
}

struct Page {
    limit: usize,
    offset: usize,
    count: usize,
    rows: Vec<Value>,
}

impl Page {
    /// Apply the offset after filtering. Never reserve from a caller-provided limit
    /// or add offset and limit: both can be as large as usize::MAX.
    fn record(&mut self, row: impl FnOnce() -> Value) {
        if self.count >= self.offset && self.rows.len() < self.limit {
            self.rows.push(row());
        }
        self.count = self.count.saturating_add(1);
    }

    fn finish(self, key: &str) -> Value {
        let mut result = json!({ "count": self.count, "returned": self.rows.len(), "offset": self.offset });
        result[key] = Value::Array(self.rows);
        result
    }
}

pub(super) fn run_entities(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "entities";
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let text = |k: &str| -> Result<Option<String>> {
        given(k).map(|v| v.as_str().map(str::to_ascii_lowercase).ok_or_else(|| bad(CMD, format!("`{k}` must be a string")))).transpose()
    };
    let count = |k: &str, default: usize| -> Result<usize> {
        given(k).map_or(Ok(default), |v| {
            v.as_u64().map(|n| usize::try_from(n).unwrap_or(usize::MAX)).ok_or_else(|| bad(CMD, format!("`{k}` must be a whole number, 0 or more")))
        })
    };
    let ty = text("type")?;
    let layer = text("layer")?;
    let window = given("window")
        .map(|w| {
            let corners: Option<Vec<Vec2>> = w.as_array().filter(|a| a.len() == 2).and_then(|a| a.iter().map(point_value).collect());
            match corners.as_deref() {
                Some([a, b]) => Ok(cadcraft_geom::Bounds2::new(*a, *b)),
                _ => Err(bad(CMD, "`window` must be two corner points [[x0, y0], [x1, y1]]")),
            }
        })
        .transpose()?;
    let crossing = given("crossing").map_or(Ok(true), |v| v.as_bool().ok_or_else(|| bad(CMD, "`crossing` must be true or false")))?;
    let selected = given("selected").map_or(Ok(false), |v| v.as_bool().ok_or_else(|| bad(CMD, "`selected` must be true or false")))?;
    let brief = given("brief").map_or(Ok(false), |v| v.as_bool().ok_or_else(|| bad(CMD, "`brief` must be true or false")))?;
    let xdata = crate::cmd::props::xdata::XdataSelect::parse(given("xdata")).map_err(|m| bad(CMD, m))?;
    let limit = count("limit", 500)?;
    let offset = count("offset", 0)?;
    let st = s.state()?;
    let d = &st.doc;
    let Some(store) = d.space(&st.space) else { return Ok(json!({ "count": 0, "returned": 0, "entities": [] })) };
    let tol = window.as_ref().map(crate::select::window_tol).unwrap_or(0.0);
    let selection: std::collections::HashSet<Handle> = if selected { st.selection.iter().copied().collect() } else { Default::default() };
    let mut page = Page { limit, offset, count: 0, rows: Vec::new() };
    for e in store
        .iter()
        .filter(|e| !selected || selection.contains(&e.handle))
        .filter(|e| ty.as_ref().is_none_or(|t| e.kind.type_name().to_ascii_lowercase() == *t || e.kind.dxf_name().to_ascii_lowercase() == *t))
        .filter(|e| layer.as_ref().is_none_or(|l| e.common.layer.to_ascii_lowercase() == *l))
        .filter(|e| window.as_ref().is_none_or(|w| crate::select::in_window(d, e, None, w, crossing, tol)))
        .filter(|e| !xdata.filters() || xdata.matches(&e.common.xdata))
    {
        page.record(|| {
            let mut v = if brief { entity_brief(e) } else { entity_summary(d, e) };
            if let (Some(x), Some(o)) = (xdata.json(&e.common.xdata), v.as_object_mut()) {
                o.insert("xdata".into(), x);
            }
            v
        });
    }
    Ok(page.finish("entities"))
}

/// TEXTS: the readable text of the space's texts, multiline texts, block attributes and
/// multileaders, with where they are, filtered by content, layer and a window around their
/// insertion points. Read-only (FIND selects and can replace; this only reports).
pub(super) fn run_texts(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "texts";
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let text = |k: &str| -> Result<Option<String>> {
        given(k).map(|v| v.as_str().map(str::to_lowercase).ok_or_else(|| bad(CMD, format!("`{k}` must be a string")))).transpose()
    };
    let count = |k: &str, default: usize| -> Result<usize> {
        given(k).map_or(Ok(default), |v| {
            v.as_u64().map(|n| usize::try_from(n).unwrap_or(usize::MAX)).ok_or_else(|| bad(CMD, format!("`{k}` must be a whole number, 0 or more")))
        })
    };
    // `query` is what agents tend to call the filter; without this alias it was silently ignored
    // and every text came back (#3011).
    let contains = match (text("contains")?, text("query")?) {
        (Some(c), Some(q)) if c != q => return Err(bad(CMD, "give `contains` or `query`, not both")),
        (Some(c), _) => Some(c),
        (None, q) => q,
    };
    let layer = text("layer")?;
    // Tags, block names and the layout name are matched as given: lower-casing the whole string
    // would break names like `Étage 1`, or `ΟΣ` (whose final sigma differs from a lone one).
    let as_given = |k: &str| -> Result<Option<String>> {
        given(k).map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(CMD, format!("`{k}` must be a string")))).transpose()
    };
    let tag = as_given("tag")?;
    let block = as_given("block")?;
    let layout = as_given("layout")?;
    let window = given("window")
        .map(|w| {
            let corners: Option<Vec<Vec2>> = w.as_array().filter(|a| a.len() == 2).and_then(|a| a.iter().map(point_value).collect());
            match corners.as_deref() {
                Some([a, b]) => Ok(cadcraft_geom::Bounds2::new(*a, *b)),
                _ => Err(bad(CMD, "`window` must be two corner points [[x0, y0], [x1, y1]]")),
            }
        })
        .transpose()?;
    let limit = count("limit", 200)?;
    let offset = count("offset", 0)?;
    let st = s.state()?;
    let layout_viewports = match &layout {
        None => None,
        Some(_) if st.space.is_paper() => return Err(bad(CMD, "`layout` filters model space texts; switch to model space first")),
        Some(l) => Some(crate::cmd::layout::areas::layout_viewports(&st.doc, l).ok_or_else(|| bad(CMD, format!("no layout named `{l}`")))?),
    };
    let Some(store) = st.doc.space(&st.space) else { return Ok(json!({ "count": 0, "returned": 0, "offset": offset, "texts": [] })) };
    let mut page = Page { limit, offset, count: 0, rows: Vec::new() };
    let mut defs = AttDefs::new();
    for e in store.iter() {
        // Only an attribute row can be on another layer than its entity: skip the rest before decoding their text.
        if !matches!(e.kind, EntityKind::Insert(_)) && layer.as_ref().is_some_and(|l| e.common.layer.to_lowercase() != *l) {
            continue;
        }
        if (tag.is_some() || block.is_some()) && !matches!(e.kind, EntityKind::Insert(_)) {
            continue;
        }
        let mut push = |ty: &str, value: String, at: cadcraft_geom::Vec3, height: f64, rotation: f64, style: &str, tag: Option<(&str, &str)>| {
            let value = value.trim().to_string();
            let row_layer = tag.map_or(e.common.layer.as_str(), |(_, l)| l);
            if value.is_empty()
                || layer.as_ref().is_some_and(|l| row_layer.to_lowercase() != *l)
                || contains.as_ref().is_some_and(|c| !value.to_lowercase().contains(c.as_str()))
                || window.as_ref().is_some_and(|w| !w.contains(Vec2::new(at.x, at.y)))
                || layout_viewports.as_ref().is_some_and(|vs| !crate::cmd::layout::areas::shows(vs, Vec2::new(at.x, at.y)))
            {
                return;
            }
            page.record(|| {
                let mut v = json!({
                    "handle": e.handle.hex(), "type": ty, "layer": row_layer, "text": value,
                    "at": [at.x, at.y], "height": height, "rotation": rotation.to_degrees(), "style": style,
                });
                if let (Some((t, _)), Some(o)) = (tag, v.as_object_mut()) {
                    o.insert("tag".into(), json!(t));
                }
                v
            });
        };
        match &e.kind {
            EntityKind::Text(t) => {
                let rotation = if e.common.matches_layout_orientation() { 0.0 } else { t.rotation };
                push("Text", t.value.clone(), crate::cmd::ucs::text_origin(&st.doc, t, rotation), t.height, t.rotation, &t.style, None)
            }
            EntityKind::MText(t) => push("MText", cadcraft_fonts::plain_mtext(&t.contents), t.insert, t.height, t.rotation, &t.style, None),
            EntityKind::Insert(i) => {
                // A dynamic block reference with values of its own shows an anonymous copy (`*U12`):
                // it is still a reference to its dynamic block.
                let refers_to = |b: &str| {
                    let matches = |name: &str| crate::cmd::blocks::attedit::spec_matches(b, name);
                    matches(&i.block) || crate::cmd::blocks::bedit::dynamic_definition(&st.doc, &i.block).is_some_and(|n| matches(&n))
                };
                if block.as_ref().is_some_and(|b| !refers_to(b)) {
                    continue;
                }
                let layers = attrib_layers(&st.doc, e, i, &mut defs);
                for (a, layer) in i
                    .attribs
                    .iter()
                    .zip(&layers)
                    .filter(|(a, _)| a.shown() && tag.as_ref().is_none_or(|t| crate::cmd::blocks::attedit::spec_matches(t, &a.tag)))
                {
                    // A multiline attribute is placed by its embedded MTEXT; a
                    // single-line one by its baseline (recomputed when spent).
                    let at = match a.multiline_text() {
                        Some(m) => m.insert,
                        None => crate::cmd::ucs::text_origin(&st.doc, &a.text, a.text.rotation),
                    };
                    push("Attribute", a.text.value.clone(), at, a.text.height, a.text.rotation, &a.text.style, Some((&a.tag, layer)));
                }
            }
            EntityKind::MLeader(m) => {
                if let Some(t) = &m.text {
                    push("MLeader", cadcraft_fonts::plain_mtext(&t.contents), t.insert, t.height, t.rotation, &t.style, None);
                }
            }
            _ => {}
        }
    }
    Ok(page.finish("texts"))
}
