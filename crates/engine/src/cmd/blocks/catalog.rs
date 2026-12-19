//! Block listings, palette counts and dynamic block properties.
use super::{library, references};
use crate::cmd::{bad, bool_or, curves, str_param};
use crate::{Result, Session};
use cadcraft_doc::{Block, EntityKind};
use serde_json::{Value, json};

/// BLOCKSPALETTE as a JSON call: the drawing's own blocks (no anonymous, layout or xref blocks)
/// with their descriptions and how many objects draw each (block references, dimensions and
/// multileader block content). The app opens the palette instead.
pub(super) fn run_blockspalette(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let counting = bool_or(p, "references", true);
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    if counting {
        let mut count = |store: &cadcraft_doc::EntityStore| {
            for e in store.iter() {
                for block in references::names(&e.kind) {
                    let n = counts.entry(block.to_ascii_lowercase()).or_insert(0);
                    *n = n.saturating_add(1);
                }
            }
        };
        count(&d.model);
        d.layouts.iter().for_each(|l| count(&l.entities));
        d.blocks.values().for_each(|b| count(&b.entities));
    }
    let (blocks, truncated) = library::library_blocks(d);
    let list: Vec<Value> = blocks
        .iter()
        .map(|b| {
            let mut block = json!({ "name": b.name, "description": b.description });
            if counting {
                block["references"] = json!(counts.get(&b.name.to_ascii_lowercase()).copied().unwrap_or(0));
            }
            block
        })
        .collect();
    Ok(json!({ "blocks": list, "truncated": truncated }))
}

pub(super) fn run_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    // One object index for the whole listing: rebuilding it per block multiplies the block count
    // by the drawing's kept object count (CWE-407).
    let objects = cadcraft_doc::dynblock::ObjectIndex::new(d);
    let block = |b: &Block| {
        let dynamic = cadcraft_doc::dynblock::is_dynamic_block_in(d, &objects, &b.name);
        json!({"name": b.name, "entities": b.entities.len(), "base": [b.base.x, b.base.y], "description": b.description, "dynamic": dynamic})
    };
    Ok(json!({ "blocks": d.blocks.values().filter(|b| !b.anonymous).map(|b| block(b)).collect::<Vec<_>>() }))
}

/// A dynamic block's parameters and actions as read from the file (null for a block that has
/// none).
pub(super) fn run_dynamic(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("blocks.dynamic", "`name` is required"))?;
    let d = s.doc()?;
    if d.block(name).is_none() && !name.trim().eq_ignore_ascii_case("*Model_Space") {
        return Err(bad("blocks.dynamic", format!("no block `{name}`")));
    }
    serde_json::to_value(cadcraft_doc::dynblock::dynamic_block(d, name)).map_err(|e| bad("blocks.dynamic", e.to_string()))
}

/// The dynamic block a block reference shows, the values it was given and its custom properties
/// (null for any other reference).
pub(super) fn run_reference(s: &mut Session, p: &Value) -> Result<Value> {
    let h = curves::handle_param(p, "handle").ok_or_else(|| bad("blocks.reference", "`handle` is required"))?;
    let d = s.doc()?;
    match d.entity(h).map(|e| &e.kind) {
        Some(EntityKind::Insert(_)) => {}
        Some(_) => return Err(bad("blocks.reference", "`handle` is not a block reference")),
        None => return Err(bad("blocks.reference", format!("no object {}", h.hex()))),
    }
    let (Some(r), Some((_, properties))) = (cadcraft_doc::dynblock::reference(d, h), cadcraft_doc::dynblock::custom_properties(d, h)) else {
        return Ok(Value::Null);
    };
    Ok(json!({ "definition": r.definition, "values": r.values, "properties": properties }))
}

/// Change a custom property of a dynamic block reference (one undo step).
pub(super) fn run_reference_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "blocks.reference.set";
    let h = curves::handle_param(p, "handle").ok_or_else(|| bad(cmd, "`handle` is required"))?;
    let name = str_param(p, "name").ok_or_else(|| bad(cmd, "`name` is required"))?;
    let value = match p.get("value") {
        Some(Value::String(v)) => v.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err(bad(cmd, "`value` is required")),
    };
    if !matches!(s.doc()?.entity(h).map(|e| &e.kind), Some(EntityKind::Insert(_))) {
        return Err(bad(cmd, "`handle` is not a block reference"));
    }
    if curves::is_locked(s, h) {
        return Err(bad(cmd, "the reference is on a locked layer"));
    }
    let mut d = s.doc()?.clone();
    cadcraft_doc::dynblock::set_property(&mut d, h, name, &value).map_err(|e| bad(cmd, e))?;
    let properties = cadcraft_doc::dynblock::custom_properties(&d, h).map(|(_, p)| p).unwrap_or_default();
    *s.doc_mut()? = d;
    Ok(json!({ "properties": properties }))
}
