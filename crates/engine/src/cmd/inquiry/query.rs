//! Read-only drawing and space queries. Count all matches but build JSON only for the requested page.
use crate::cmd::{bad, bool_or, point_value, props};
use crate::{Result, Session};
use cadcraft_doc::{Entity, EntityKind, Handle};
use cadcraft_geom::{Bounds2, Vec3};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

fn entity_summary(e: &Entity) -> Value {
    json!({ "handle": e.handle.hex(), "type": e.kind.type_name(), "layer": e.common.layer, "color": e.common.color.name(), "transparency": props::transparency_value(e.common.transparency), "geometry": e.kind })
}

pub(super) fn run_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.state()?;
    let d = &st.doc;
    let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(200) as usize;
    let space = st.space.clone();
    let ext = d.extents(&space);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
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
        "layers": d.layers.iter().map(|l| json!({"name": l.name, "on": l.on, "frozen": l.frozen, "locked": l.locked, "color": l.color.name(), "linetype": l.linetype})).collect::<Vec<_>>(),
        "currentLayer": d.header.str("CLAYER", "0"),
        "linetypes": d.linetypes.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
        "textStyles": d.text_styles.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
        "dimStyles": d.dim_styles.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
        "blocks": d.blocks.keys().filter(|k| !k.starts_with('*')).cloned().collect::<Vec<_>>(),
        "layouts": d.layouts.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
        "selection": st.shown_selection().iter().map(|h| h.hex()).collect::<Vec<_>>(),
        "undo": st.undo.iter().rev().take(20).map(|u| u.label.clone()).collect::<Vec<_>>(),
        "view": { "center": [st.view().center.x, st.view().center.y], "height": st.view().height },
        // Records of the file the drawing came from that the reader could not place.
        "skipped": { "count": d.skipped_records.values().fold(0usize, |a, n| a.saturating_add(*n)), "sections": d.skipped_records },
        // What reading the file left out, in words (a damaged DWG's unreadable object records).
        "readNotes": d.read_notes,
    });
    if bool_or(p, "entities", true)
        && let (Some(o), Some(store)) = (out.as_object_mut(), d.space(&space))
    {
        o.insert("entities".into(), Value::Array(store.iter().take(limit).map(|e| entity_summary(e)).collect()));
    }
    Ok(out)
}

/// Optional query parameters treat null as absent, but reject malformed values.
struct Query<'a> {
    cmd: &'static str,
    params: &'a Value,
}

impl Query<'_> {
    fn given(&self, key: &str) -> Option<&Value> {
        self.params.get(key).filter(|v| !v.is_null())
    }

    fn text(&self, key: &str) -> Result<Option<&str>> {
        self.given(key).map(|v| v.as_str().ok_or_else(|| bad(self.cmd, format!("`{key}` must be a string")))).transpose()
    }

    fn window(&self) -> Result<Option<Bounds2>> {
        let Some(value) = self.given("window") else { return Ok(None) };
        let invalid = || bad(self.cmd, "`window` must be two corner points [[x0, y0], [x1, y1]]");
        let Some([a, b]) = value.as_array().map(Vec::as_slice) else { return Err(invalid()) };
        Ok(Some(Bounds2::new(point_value(a).ok_or_else(invalid)?, point_value(b).ok_or_else(invalid)?)))
    }

    fn count(&self, key: &str, default: usize) -> Result<usize> {
        let Some(value) = self.given(key) else { return Ok(default) };
        let n = value.as_u64().ok_or_else(|| bad(self.cmd, format!("`{key}` must be a whole number, 0 or more")))?;
        Ok(usize::try_from(n).unwrap_or(usize::MAX))
    }

    fn page(&self, default_limit: usize) -> Result<Page> {
        Ok(Page { limit: self.count("limit", default_limit)?, offset: self.count("offset", 0)?, count: 0, rows: Vec::new() })
    }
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
    let query = Query { cmd: CMD, params: p };
    let ty = query.text("type")?;
    let layer = query.text("layer")?;
    let window = query.window()?;
    let crossing = query.given("crossing").map_or(Ok(true), |v| v.as_bool().ok_or_else(|| bad(CMD, "`crossing` must be true or false")))?;
    let selected = query.given("selected").map_or(Ok(false), |v| v.as_bool().ok_or_else(|| bad(CMD, "`selected` must be true or false")))?;
    let xdata = props::xdata::XdataSelect::parse(query.given("xdata")).map_err(|m| bad(CMD, m))?;
    let mut page = query.page(500)?;
    let st = s.state()?;
    let d = &st.doc;
    let Some(store) = d.space(&st.space) else { return Ok(json!({ "count": 0, "returned": 0, "entities": [] })) };
    let tol = window.as_ref().map(crate::select::window_tol).unwrap_or(0.0);
    let selection: HashSet<Handle> = if selected { st.selection.iter().copied().collect() } else { Default::default() };
    let matches = store
        .iter()
        .filter(|e| !selected || selection.contains(&e.handle))
        .filter(|e| ty.is_none_or(|t| e.kind.type_name().eq_ignore_ascii_case(t) || e.kind.dxf_name().eq_ignore_ascii_case(t)))
        .filter(|e| layer.is_none_or(|l| e.common.layer.eq_ignore_ascii_case(l)))
        .filter(|e| window.as_ref().is_none_or(|w| crate::select::in_window(d, e, None, w, crossing, tol)))
        .filter(|e| !xdata.filters() || xdata.matches(&e.common.xdata));
    for e in matches {
        page.record(|| {
            let mut v = entity_summary(e);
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
    let query = Query { cmd: CMD, params: p };
    // `query` is what agents tend to call the filter; without this alias it was silently ignored
    // and every text came back (#3011).
    let contains = match query.text("contains")? {
        Some(c) => Some(c),
        None => query.text("query")?,
    }
    .map(str::to_lowercase);
    let layer = query.text("layer")?.map(str::to_lowercase);
    let window = query.window()?;
    let mut page = query.page(200)?;
    let st = s.state()?;
    let Some(store) = st.doc.space(&st.space) else { return Ok(page.finish("texts")) };
    for e in store.iter() {
        if layer.as_ref().is_some_and(|l| e.common.layer.to_lowercase() != *l) {
            continue;
        }
        let mut push = |ty: &str, value: &str, at: Vec3, height: f64, rotation: f64, style: &str, tag: Option<&str>| {
            let value = value.trim();
            if value.is_empty()
                || contains.as_ref().is_some_and(|c| !value.to_lowercase().contains(c.as_str()))
                || window.as_ref().is_some_and(|w| !w.contains(at.xy()))
            {
                return;
            }
            page.record(|| {
                let mut v = json!({
                    "handle": e.handle.hex(), "type": ty, "layer": e.common.layer, "text": value,
                    "at": [at.x, at.y], "height": height, "rotation": rotation.to_degrees(), "style": style,
                });
                if let (Some(t), Some(o)) = (tag, v.as_object_mut()) {
                    o.insert("tag".into(), json!(t));
                }
                v
            });
        };
        match &e.kind {
            EntityKind::Text(t) => push("Text", &t.value, t.insert, t.height, t.rotation, &t.style, None),
            EntityKind::MText(t) => push("MText", &cadcraft_fonts::plain_mtext(&t.contents), t.insert, t.height, t.rotation, &t.style, None),
            EntityKind::Insert(i) => {
                for a in i.attribs.iter().filter(|a| a.shown()) {
                    push("Attribute", &a.text.value, a.text.insert, a.text.height, a.text.rotation, &a.text.style, Some(&a.tag));
                }
            }
            EntityKind::MLeader(m) => {
                if let Some(t) = &m.text {
                    push("MLeader", &cadcraft_fonts::plain_mtext(&t.contents), t.insert, t.height, t.rotation, &t.style, None);
                }
            }
            _ => {}
        }
    }
    Ok(page.finish("texts"))
}
