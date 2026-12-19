//! Block dependencies shared by reachability, cycle checks, USAGE, INSERT and RENAME.
use crate::cmd::resources::override_name;
use cadcraft_doc::{DimStyle, Drawing, Entity, EntityKind};
use serde_json::Value;
use std::collections::HashSet;

fn is_arrow(key: &str) -> bool {
    DimStyle::field_name(key).is_some_and(|f| f.starts_with("arrowBlock") || f == "leaderArrowBlock")
}

/// Direct references, including those kept as raw dimension records and numeric overrides.
/// Deliberately exhaustive: a new entity needs an explicit block dependency decision.
pub(in crate::cmd) fn names(kind: &EntityKind) -> impl Iterator<Item = String> + '_ {
    use EntityKind::*;
    let (primary, overrides) = match kind {
        Insert(i) => (Some(i.block.as_str()), None),
        MLeader(m) => (m.block.as_ref().map(|b| b.block.as_str()), None),
        Dimension(dm) => (dm.block.as_deref(), Some(&dm.overrides)),
        Leader(l) => (None, Some(&l.overrides)),
        Unknown(u) => (u.dimension_block(), None),
        Line(_) | Point(_) | Circle(_) | Arc(_) | Ellipse(_) | LwPolyline(_) | Polyline3d(_) | Spline(_) | Helix(_) | Ray(_) | XLine(_) | Text(_)
        | MText(_) | AttDef(_) | MLine(_) | Hatch(_) | Solid(_) | Trace(_) | Face3d(_) | PolyfaceMesh(_) | Region(_) | Viewport(_) | Image(_)
        | Wipeout(_) | Table(_) | Tolerance(_) => (None, None),
    };
    let arrows = overrides.into_iter().flatten().filter(|(k, _)| is_arrow(k)).filter_map(|(_, v)| override_name(v)).filter(|n| !n.is_empty());
    primary.into_iter().map(str::to_owned).chain(arrows)
}

pub(in crate::cmd) fn style_arrows(st: &DimStyle) -> impl Iterator<Item = &str> {
    [&st.arrow_block, &st.arrow_block1, &st.arrow_block2, &st.leader_arrow_block].into_iter().map(|n| n.trim()).filter(|n| !n.is_empty())
}

/// Whether any of `ents` refers to block `name`, directly or through nested block references,
/// dimension blocks and multileader block content.
pub(crate) fn references_block<'a>(d: &Drawing, ents: impl IntoIterator<Item = &'a Entity>, name: &str) -> bool {
    let roots = ents.into_iter().flat_map(|e| names(&e.kind)).collect();
    walk(d, roots, &mut HashSet::new(), Some(name))
}

pub(super) fn reachable(d: &Drawing, roots: Vec<String>) -> HashSet<String> {
    let mut seen = HashSet::new();
    walk(d, roots, &mut seen, None);
    seen
}

/// Expand each block at most once. Cycle checks may stop at the requested name,
/// even when the new definition isn't yet in the drawing's block table.
fn walk(d: &Drawing, mut todo: Vec<String>, seen: &mut HashSet<String>, target: Option<&str>) -> bool {
    while let Some(n) = todo.pop() {
        if target.is_some_and(|name| n.eq_ignore_ascii_case(name)) {
            return true;
        }
        if seen.insert(n.to_ascii_uppercase())
            && let Some(b) = d.block(&n)
        {
            todo.extend(b.entities.iter().flat_map(|e| names(&e.kind)));
        }
    }
    false
}

pub(in crate::cmd) fn remap_style<'a>(st: &mut DimStyle, lookup: impl Fn(&str) -> Option<&'a str>) {
    for arrow in [&mut st.arrow_block, &mut st.arrow_block1, &mut st.arrow_block2, &mut st.leader_arrow_block] {
        if let Some(name) = lookup(arrow.trim()) {
            name.clone_into(arrow);
        }
    }
}

/// Only change an override if its target changed: numeric names must otherwise stay numbers.
pub(in crate::cmd) fn remap<'a>(kind: &mut EntityKind, lookup: impl Fn(&str) -> Option<&'a str>) {
    let fix = |name: &mut String| {
        if let Some(new) = lookup(name) {
            new.clone_into(name);
        }
    };
    let overrides = match kind {
        EntityKind::Insert(i) => return fix(&mut i.block),
        EntityKind::MLeader(m) => return m.block.iter_mut().for_each(|b| fix(&mut b.block)),
        EntityKind::Unknown(u) => {
            if let Some(new) = u.dimension_block().and_then(lookup).filter(|n| Some(*n) != u.dimension_block()) {
                u.set_dimension_block(new);
            }
            return;
        }
        EntityKind::Dimension(dm) => {
            dm.block.iter_mut().for_each(fix);
            &mut dm.overrides
        }
        EntityKind::Leader(l) => &mut l.overrides,
        _ => return,
    };
    for (key, value) in overrides {
        if is_arrow(key)
            && let Some(old) = override_name(value)
            && let Some(new) = lookup(&old).filter(|n| *n != old)
        {
            *value = Value::String(new.to_owned());
        }
    }
}
