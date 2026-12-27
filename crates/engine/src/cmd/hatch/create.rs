//! HATCH and GRADIENT: collect boundary groups, validate local overrides and
//! insert the resulting hatches. Interactive input uses the same grouping and commit.
use super::patfile;
use super::settings::HatchSettings;
use super::trace::{dedup_loops, loops_at, loops_from_handles};
use super::trace::{joined_vertices, same_joined};
use crate::cmd::{bad, points_param, props, str_param, targets};
use crate::{Result, Session};
use cadcraft_doc::library::files::UserPattern;
use cadcraft_doc::{Handle, HatchLoop};
use cadcraft_geom::PolyVertex;
use serde_json::{Value, json};

pub(super) fn run_hatch(s: &mut Session, p: &Value) -> Result<Value> {
    let loaded = patfile::prepare_param(p)?;
    // Like the prompt: a name without a definition would be drawn as ANSI31.
    if let Some(up) = str_param(p, "pattern").map(str::to_ascii_uppercase)
        && !cadcraft_doc::library::is_reserved_pattern_name(&up)
        && !loaded.iter().any(|p| p.name.eq_ignore_ascii_case(&up))
        && patfile::user_pattern(&up).is_none()
        && patfile::drawing_lines(s.doc()?, &up).is_none()
    {
        return Err(bad("hatch", format!("unknown pattern {up}: not built in; load it with patternFile or patternText (a .pat file)")));
    }
    let result = make(s, p, false, &loaded)?;
    let mut warnings = Vec::new();
    patfile::register(loaded, &mut warnings);
    for warning in warnings {
        s.echo(warning);
    }
    Ok(result)
}

pub(super) fn run_gradient(s: &mut Session, p: &Value) -> Result<Value> {
    make(s, p, true, &[])
}

fn make(s: &mut Session, p: &Value, gradient: bool, loaded: &[UserPattern]) -> Result<Value> {
    let cmd = if gradient { "gradient" } else { "hatch" };
    let st = HatchSettings::for_command(cmd, s, p, gradient, loaded)?;
    let groups = boundary_groups(s, p, st.separate)?;
    // Overrides belong to this command only. Validate them before adding the first
    // entity so separate hatches share one undo step and never change CLAYER/CECOLOR.
    let color = p.get("color").map(|v| props::parse_color(v).ok_or_else(|| bad(cmd, "invalid color"))).transpose()?;
    let transparency = p.get("transparency").map(|v| props::parse_transparency(v).ok_or_else(|| bad(cmd, "invalid transparency"))).transpose()?;
    let layer = if let Some(v) = p.get("layer") {
        let d = s.doc()?;
        let layer = v.as_str().and_then(|name| d.layer(name)).filter(|l| !l.locked).ok_or_else(|| bad(cmd, "layer is missing or locked"))?;
        Some(layer.name.clone())
    } else {
        None
    };
    let front = match p.get("drawOrder") {
        None => false,
        Some(v) if v == "front" => true,
        Some(v) if v == "back" => false,
        _ => return Err(bad(cmd, "drawOrder must be back or front")),
    };
    let hs = add_hatches(s, &st, groups, front)?;
    if layer.is_some() || color.is_some() || transparency.is_some() {
        for &handle in &hs {
            s.doc_mut()?.modify_entity(handle, |e| {
                if let Some(name) = &layer {
                    e.common.layer.clone_from(name);
                }
                if let Some(c) = color {
                    e.common.color = c;
                }
                if let Some(t) = transparency {
                    e.common.transparency = t;
                }
            })?;
        }
    }
    let hex: Vec<String> = hs.iter().map(|h| h.hex()).collect();
    Ok(json!({ "handle": hex.first(), "handles": hex }))
}

fn boundary_groups(s: &Session, p: &Value, separate: bool) -> Result<Vec<Vec<HatchLoop>>> {
    // Loops by picked point or selected object: one hatch each when separate.
    let mut groups: Vec<Vec<HatchLoop>> = Vec::new();
    // Internal points and boundary objects can come together (the dialog's Pick points and
    // Select objects); points alone don't fall back to the selection.
    let pts = points_param(p, "points");
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let objects = pts.is_none() || given("handles") || given("handle");
    for q in pts.into_iter().flatten() {
        groups.push(loops_at(s, q)?);
    }
    if objects {
        let hs = targets(s, p)?;
        push_objects(&mut groups, loops_from_handles(s, &hs)?, separate);
    }
    if groups.iter().all(Vec::is_empty) {
        return Err(bad("hatch", "give internal `points` or boundary `handles`"));
    }
    Ok(groups)
}

/// Each object is an outer boundary when separate; otherwise the entire selection
/// forms one group with the outer/island roles returned by `loops_from_handles`.
pub(super) fn push_objects(groups: &mut Vec<Vec<HatchLoop>>, loops: Vec<HatchLoop>, separate: bool) {
    if separate {
        groups.extend(loops.into_iter().map(|l| vec![HatchLoop { outer: true, ..l }]));
    } else {
        groups.push(loops);
    }
}

/// Add the hatches for groups of loops: one per group when separate, otherwise one for all.
pub(super) fn add_hatches(s: &mut Session, st: &HatchSettings, groups: Vec<Vec<HatchLoop>>, front: bool) -> Result<Vec<Handle>> {
    let groups: Vec<Vec<HatchLoop>> = if st.separate {
        let mut unique_groups: Vec<Vec<HatchLoop>> = Vec::new();
        let mut unique_joined: Vec<Vec<Vec<PolyVertex>>> = Vec::new();
        for mut g in groups {
            dedup_loops(&mut g);
            if g.is_empty() {
                continue;
            }
            let jg: Vec<Vec<PolyVertex>> = g.iter().map(joined_vertices).collect();
            if !unique_joined.iter().any(|u| u.len() == jg.len() && u.iter().zip(&jg).all(|(a, b)| same_joined(a, b))) {
                unique_groups.push(g);
                unique_joined.push(jg);
            }
        }
        unique_groups
    } else {
        let mut all: Vec<HatchLoop> = groups.into_iter().flatten().collect();
        dedup_loops(&mut all);
        vec![all]
    };
    let mut out = Vec::new();
    for loops in groups.into_iter().filter(|g| !g.is_empty()) {
        let hatch = st.hatch(s, loops);
        let h = s.add_entity(hatch)?;
        // Hatches go under other objects (HPDRAWORDER = behind boundary).
        let space = s.space();
        if !front && let Some(store) = s.doc_mut()?.space_mut(&space) {
            store.send_to_back(h);
        }
        out.push(h);
    }
    Ok(out)
}
