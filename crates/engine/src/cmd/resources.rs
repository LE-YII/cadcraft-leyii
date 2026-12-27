//! Named resource references shared by USAGE, PURGE, deletion and rename.
//! Read names without detaching shared blocks. Only matching owners are edited.
use super::blocks::{object_attribs, object_attribs_mut};
use crate::Result;
use cadcraft_doc::{DimStyle, Drawing, Entity, EntityKind, EntityStore, Handle};
use serde_json::Value;
use std::{borrow::Cow, collections::HashSet, sync::Arc};

pub(super) const MAX_SCAN: usize = 5_000_000;

/// Objects in model space and the layouts (`false`), and in block definitions (`true`), up to
/// `limit` — the USAGE scan limit, past which later objects are not read.
pub(super) fn each_entity(d: &Drawing, limit: usize) -> impl Iterator<Item = (&Entity, bool)> {
    let top = d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).map(|e| (&**e, false));
    let blocks = d.blocks.values().flat_map(|b| b.entities.iter()).map(|e| (&**e, true));
    top.chain(blocks).take(limit)
}

/// Objects in model space, the layouts and the block definitions — everything one scan reads.
pub(super) fn entity_total(d: &Drawing) -> usize {
    d.blocks.values().fold(d.entity_count(), |n, b| n.saturating_add(b.entities.len()))
}

pub(super) fn all_entities(d: &Drawing) -> impl Iterator<Item = &Entity> {
    each_entity(d, usize::MAX).map(|(e, _)| e)
}

/// Handles in `store` whose entity `uses` the old name.
fn users(store: &EntityStore, uses: &dyn Fn(&Entity) -> bool) -> Vec<Handle> {
    store.iter().filter(|e| uses(e)).map(|e| e.handle).collect()
}

/// Apply `fix` to every entity that `uses` the old name: model space, layouts and block definitions.
pub(super) fn repoint(d: &mut Drawing, uses: &dyn Fn(&Entity) -> bool, fix: &dyn Fn(&mut Entity)) -> Result<()> {
    let mut hs = users(&d.model, uses);
    hs.extend(d.layouts.iter().flat_map(|l| users(&l.entities, uses)));
    for h in hs {
        d.modify_entity(h, fix)?;
    }
    for block in d.blocks.values_mut() {
        let hs = users(&block.entities, uses);
        if !hs.is_empty() {
            let b = Arc::make_mut(block);
            for h in hs {
                b.entities.modify(h, fix);
            }
        }
    }
    Ok(())
}

/// The name a dimension override gives a style, linetype or arrowhead block. A number names one
/// too: DIMOVERRIDE keeps it as given, and the dimension is drawn with it as text.
pub(super) fn override_name(v: &Value) -> Option<String> {
    match v {
        Value::String(n) => Some(n.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// USAGE counts owners, not repeated fields. Avoid allocating a set for single-name owners.
pub(super) fn distinct<T: AsRef<str>>(names: impl Iterator<Item = T>) -> impl Iterator<Item = T> {
    let mut names = names.peekable();
    let first = names.next();
    let single = names.peek().is_none();
    let mut seen = HashSet::new();
    first.into_iter().chain(names).filter(move |n| single || seen.insert(n.as_ref().to_ascii_lowercase()))
}

fn graphics(e: &Entity) -> &[Entity] {
    match &e.kind {
        EntityKind::Unknown(u) => &u.graphics,
        _ => &[],
    }
}

/// Decoded graphics are counted too, but Drawing::rename_proxy_* edits them alongside
/// the DXF index maps. They are not independently editable objects.
pub(super) fn editable_layers(e: &Entity) -> impl Iterator<Item = &str> {
    std::iter::once(e.common.layer.as_str()).chain(object_attribs(e).iter().filter_map(|a| a.props.layer.as_deref()))
}

pub(super) fn layers(e: &Entity) -> impl Iterator<Item = &str> {
    editable_layers(e).chain(graphics(e).iter().map(|g| g.common.layer.as_str()))
}

pub(super) fn remap_attrib_layers(kind: &mut EntityKind, matches: impl Fn(&str) -> bool, target: Option<&str>) {
    for a in object_attribs_mut(kind) {
        if a.props.layer.as_deref().is_some_and(&matches) {
            a.props.layer = target.map(str::to_owned);
        }
    }
}

pub(super) fn rename_layer(d: &mut Drawing, old: &str, new: &str) -> Result<()> {
    let matches = |n: &str| n.eq_ignore_ascii_case(old);
    repoint(d, &|e| editable_layers(e).any(matches), &|e| {
        if matches(&e.common.layer) {
            e.common.layer = new.into();
        }
        remap_attrib_layers(&mut e.kind, matches, Some(new));
    })?;
    d.rename_proxy_layer(old, new);
    Ok(())
}

pub(super) fn dim_style(kind: &EntityKind) -> Option<&str> {
    match kind {
        EntityKind::Dimension(dm) => Some(&dm.style),
        EntityKind::Leader(l) => Some(&l.style),
        EntityKind::Tolerance(t) => Some(&t.style),
        _ => None,
    }
}

pub(super) fn rename_dim_style(d: &mut Drawing, old: &str, new: &str) -> Result<()> {
    repoint(d, &|e| dim_style(&e.kind).is_some_and(|n| n.eq_ignore_ascii_case(old)), &|e| match &mut e.kind {
        EntityKind::Dimension(dm) => dm.style = new.into(),
        EntityKind::Leader(l) => l.style = new.into(),
        EntityKind::Tolerance(t) => t.style = new.into(),
        _ => {}
    })
}

fn linetype_override(key: &str, value: &Value) -> Option<String> {
    match DimStyle::field_name(key) {
        Some("dimLinetype" | "extLinetype1" | "extLinetype2") => override_name(value),
        _ => None,
    }
}

fn editable_linetypes(e: &Entity) -> impl Iterator<Item = Cow<'_, str>> {
    let attrs = object_attribs(e).iter().filter_map(|a| a.props.linetype.as_deref());
    let overrides = match &e.kind {
        EntityKind::Dimension(dm) => Some(&dm.overrides),
        EntityKind::Leader(l) => Some(&l.overrides),
        _ => None,
    };
    let elements = match &e.kind {
        EntityKind::MLine(m) => m.def.elements.as_slice(),
        _ => &[],
    };
    std::iter::once(e.common.linetype.as_str())
        .chain(attrs)
        .chain(elements.iter().map(|el| el.linetype.as_str()))
        .map(Cow::Borrowed)
        .chain(overrides.into_iter().flatten().filter_map(|(k, v)| linetype_override(k, v)).map(Cow::Owned))
}

pub(super) fn linetypes(e: &Entity) -> impl Iterator<Item = Cow<'_, str>> {
    editable_linetypes(e).chain(graphics(e).iter().map(|g| Cow::Borrowed(g.common.linetype.as_str())))
}

const DIM_LINETYPES: [&str; 3] = ["DIMLTYPE", "DIMLTEX1", "DIMLTEX2"];

fn dim_linetypes(t: &DimStyle) -> [&str; 3] {
    [&t.dim_linetype, &t.ext_linetype1, &t.ext_linetype2]
}

/// One reference per layer, style or set of active dimension overrides.
pub(super) fn table_linetypes(d: &Drawing) -> impl Iterator<Item = &str> {
    let layers = d.layers.iter().map(|l| l.linetype.as_str());
    let dims = d.dim_styles.iter().flat_map(|t| distinct(dim_linetypes(t).into_iter()));
    let mlines = d.mline_styles.iter().flat_map(|t| distinct(t.elements.iter().map(|el| el.linetype.as_str())));
    // Header variables mirroring the current style aren't additional owners.
    let base = d.dim_style(&d.header.str("DIMSTYLE", "Standard")).map(dim_linetypes).unwrap_or([""; 3]);
    let overrides = distinct(DIM_LINETYPES.into_iter().zip(base).filter_map(|(var, default)| {
        let name = d.header.get(var)?.as_str()?.trim();
        (!name.eq_ignore_ascii_case(default)).then_some(name)
    }));
    layers.chain(dims).chain(mlines).chain(overrides).filter(|n| !n.is_empty())
}

pub(super) fn rename_linetype(d: &mut Drawing, old: &str, new: &str) -> Result<()> {
    let fix = |name: &mut String| {
        if name.eq_ignore_ascii_case(old) {
            new.clone_into(name);
        }
    };
    for layer in &mut d.layers {
        fix(&mut layer.linetype);
    }
    for t in &mut d.dim_styles {
        fix(&mut t.dim_linetype);
        fix(&mut t.ext_linetype1);
        fix(&mut t.ext_linetype2);
    }
    for t in &mut d.mline_styles {
        for el in &mut t.elements {
            fix(&mut el.linetype);
        }
    }
    for var in DIM_LINETYPES.into_iter().chain(["CELTYPE"]) {
        if d.header.str(var, "").trim().eq_ignore_ascii_case(old) {
            d.header.set_str(var, new);
        }
    }
    for layer in d.layer_states.iter_mut().flat_map(|state| state.layers.iter_mut()) {
        fix(&mut layer.linetype);
    }
    crate::cmd::layer::rename_linetype_in_copies(d, old, new);
    let uses = |e: &Entity| editable_linetypes(e).any(|n| n.eq_ignore_ascii_case(old));
    repoint(d, &uses, &|e| {
        fix(&mut e.common.linetype);
        for name in object_attribs_mut(&mut e.kind).iter_mut().filter_map(|a| a.props.linetype.as_mut()) {
            fix(name);
        }
        let overrides = match &mut e.kind {
            EntityKind::Dimension(dm) => &mut dm.overrides,
            EntityKind::Leader(l) => &mut l.overrides,
            EntityKind::MLine(m) => {
                for el in &mut m.def.elements {
                    fix(&mut el.linetype);
                }
                return;
            }
            _ => return,
        };
        for (key, value) in overrides {
            if linetype_override(key, value).is_some_and(|n| n != new && n.eq_ignore_ascii_case(old)) {
                *value = Value::String(new.into());
            }
        }
    })?;
    d.rename_proxy_linetype(old, new);
    Ok(())
}
