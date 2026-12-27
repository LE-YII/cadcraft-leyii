//! Rectangular viewports, MSPACE/PSPACE and viewport property edits.

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, Space, Viewport};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};
use std::sync::Arc;

use super::params::{layout_name, model_limits, parse_scale};
use crate::cmd::{bad, point_param, point_value, str_param, targets, view};
use crate::{Result, Session};

/// The sheet's own view, disabled viewports and degenerate views cannot be entered.
fn active_viewport(e: &Entity) -> Option<(Handle, &Viewport)> {
    match &e.kind {
        EntityKind::Viewport(v) if v.id != 1 && v.on && v.height > 1e-12 && v.view_height > 1e-12 => Some((e.handle, v)),
        _ => None,
    }
}

pub(super) fn layout_viewports(s: &Session) -> Result<impl Iterator<Item = (Handle, &Viewport)>> {
    let sp = s.layout_space();
    if sp == Space::Model {
        return Err(bad("mspace", "** Command not allowed in Model Tab **"));
    }
    Ok(s.doc()?.space(&sp).into_iter().flat_map(|st| st.iter()).filter_map(|e| active_viewport(e)))
}

/// The viewport (turned on) under a paper-space point, topmost first, honouring clip boundaries.
pub(super) fn viewport_at(s: &Session, at: Vec2) -> Option<Handle> {
    let d = s.try_doc()?;
    let space = s.layout_space();
    if space == Space::Model {
        return None;
    }
    d.space(&space)?.iter_rev().filter_map(|e| active_viewport(e)).find(|(h, v)| contains(d, *h, v, at)).map(|(h, _)| h)
}

/// Like [`viewport_at`], also finding viewports that are turned off (MVIEW ON picks them).
pub(super) fn any_viewport_at(s: &Session, at: Vec2) -> Option<Handle> {
    let d = s.try_doc()?;
    let st = d.space(&s.layout_space())?;
    st.iter_rev().find(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1 && contains(d, e.handle, v, at))).map(|e| e.handle)
}

/// Is the paper point `at` inside the viewport (its clip outline when clipped)?
fn contains(d: &Drawing, h: Handle, v: &Viewport, at: Vec2) -> bool {
    match cadcraft_render::viewport_clip(d, h, v) {
        Some(c) => c.contains(at),
        None => (at.x - v.center.x).abs() <= v.width / 2.0 && (at.y - v.center.y).abs() <= v.height / 2.0,
    }
}

pub(super) fn run_mspace(s: &mut Session, p: &Value) -> Result<Value> {
    let pick = pick_viewport(s, p)?;
    if layout_viewports(s)?.any(|(h, v)| h == pick && v.from_below) {
        return Err(crate::EngineError::Other("This viewport shows the model from below. Edit the model on the Model tab.".into()));
    }
    let st = s.state_mut()?;
    st.mspace = Some(pick);
    st.selection.clear();
    s.pending_window = None;
    s.space_switches = s.space_switches.wrapping_add(1);
    s.echo("MSPACE");
    Ok(json!({ "viewport": pick.hex() }))
}

fn pick_viewport(s: &Session, p: &Value) -> Result<Handle> {
    let mut handles = layout_viewports(s)?.map(|(h, _)| h);
    let at = p.get("at").and_then(|v| Some(Vec2::new(v.get(0)?.as_f64()?, v.get(1)?.as_f64()?)));
    let want = p.get("handle").and_then(|v| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle)));
    if let Some(h) = want {
        return handles.find(|x| *x == h).ok_or_else(|| bad("mspace", "`handle` is not a viewport in this layout"));
    }
    if let Some(a) = at {
        return viewport_at(s, a).ok_or_else(|| bad("mspace", "no viewport at that point"));
    }
    let fallback = layout_viewports(s)?.next().map(|(h, _)| h);
    let mut handles = layout_viewports(s)?.filter_map(|(h, v)| (!v.from_below).then_some(h));
    let last = s.state()?.mspace;
    let first = handles.next().or(fallback).ok_or_else(|| bad("mspace", "There are no active model space viewports."))?;
    Ok(last.filter(|h| *h == first || handles.any(|x| x == *h)).unwrap_or(first))
}

pub(super) fn run_pspace(s: &mut Session, _p: &Value) -> Result<Value> {
    if s.layout_space() == Space::Model {
        return Err(bad("pspace", "** Command not allowed in Model Tab **"));
    }
    let st = s.state_mut()?;
    st.mspace = None;
    st.selection.clear();
    s.pending_window = None;
    s.space_switches = s.space_switches.wrapping_add(1);
    Ok(json!({ "space": "paper" }))
}

/// The printable area of a layout, in paper units.
pub(super) fn printable(s: &Session, layout: &str) -> Result<Bounds2> {
    cadcraft_render::sheet(s.doc()?, layout).map(|sh| sh.printable).ok_or_else(|| bad("mview", format!("no layout `{layout}`")))
}

/// The layout a viewport command acts on: `layout` param or the current layout.
pub(super) fn target_layout(s: &Session, cmd: &str, p: &Value) -> Result<Space> {
    if let Some(why) = crate::cmd::blocks::bedit::refused_layout_edit_in_editor(s) {
        return Err(crate::EngineError::Disabled(cmd.into(), why));
    }
    if let Some(n) = str_param(p, "layout") {
        return Ok(Space::Paper(layout_name(cmd, s.doc()?, n)?));
    }
    match s.layout_space() {
        Space::Model => Err(bad(cmd, "** Command not allowed in Model Tab ** (switch to a layout or pass `layout`)")),
        sp => Ok(sp),
    }
}

/// Split a rectangle into `count` viewport rectangles (AutoCAD's VPORTS arrangements).
pub(super) fn split(r: Bounds2, count: usize, arrangement: &str) -> Vec<Bounds2> {
    let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
    let xm = (x0 + x1) / 2.0;
    let ym = (y0 + y1) / 2.0;
    let b = |a: f64, b: f64, c: f64, d: f64| Bounds2::new(Vec2::new(a, b), Vec2::new(c, d));
    let a = arrangement.to_ascii_lowercase();
    match count {
        2 if a.starts_with('h') => vec![b(x0, ym, x1, y1), b(x0, y0, x1, ym)],
        2 => vec![b(x0, y0, xm, y1), b(xm, y0, x1, y1)],
        3 => {
            let (t1, t2) = (x0 + (x1 - x0) / 3.0, x0 + 2.0 * (x1 - x0) / 3.0);
            let (u1, u2) = (y0 + (y1 - y0) / 3.0, y0 + 2.0 * (y1 - y0) / 3.0);
            match a.as_str() {
                "left" | "l" => vec![b(x0, y0, xm, y1), b(xm, ym, x1, y1), b(xm, y0, x1, ym)],
                "above" | "a" => vec![b(x0, ym, x1, y1), b(x0, y0, xm, ym), b(xm, y0, x1, ym)],
                "below" | "b" => vec![b(x0, y0, x1, ym), b(x0, ym, xm, y1), b(xm, ym, x1, y1)],
                "vertical" | "v" => vec![b(x0, y0, t1, y1), b(t1, y0, t2, y1), b(t2, y0, x1, y1)],
                "horizontal" | "h" => vec![b(x0, u2, x1, y1), b(x0, u1, x1, u2), b(x0, y0, x1, u1)],
                // Right (the default): two stacked on the left, the large one on the right.
                _ => vec![b(x0, ym, xm, y1), b(x0, y0, xm, ym), b(xm, y0, x1, y1)],
            }
        }
        4 => vec![b(x0, ym, xm, y1), b(xm, ym, x1, y1), b(x0, y0, xm, ym), b(xm, y0, x1, ym)],
        _ => vec![r],
    }
}

/// View height that shows `ext` in a viewport of the given size (zoom extents).
fn fit_view(d: &Drawing, w: f64, h: f64) -> (Vec2, f64) {
    let mut ext = d.extents(&Space::Model);
    if ext.is_empty() {
        ext = model_limits(d);
    }
    fit_bounds(ext, w, h)
}

/// The view centre and height that show the model area `ext` in a viewport of size `w` × `h`.
pub(super) fn fit_bounds(ext: Bounds2, w: f64, h: f64) -> (Vec2, f64) {
    let aspect = (w / h.max(1e-12)).max(1e-12);
    let vh = (ext.height().max(ext.width() / aspect) * 1.02).max(1e-9);
    let c = ext.center();
    if vh.is_finite() && c.is_finite() { (c, vh) } else { (Vec2::ZERO, 1.0) }
}

/// The next free viewport id (ids are unique across layouts; 1 is a sheet's own view).
pub(super) fn next_viewport_id(d: &Drawing) -> u32 {
    d.layouts
        .iter()
        .flat_map(|l| l.entities.iter())
        .filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some(v.id) } else { None })
        .max()
        .unwrap_or(1)
        .max(1)
        .saturating_add(1)
}

/// Layers marked "New VP Freeze": frozen in new viewports.
pub(super) fn new_vp_frozen(d: &Drawing) -> Vec<String> {
    d.layers.iter().filter(|l| l.vp_freeze_new).map(|l| l.name.clone()).collect()
}

/// A new viewport over `r`, zoomed to the model extents.
pub(super) fn new_viewport(d: &Drawing, r: Bounds2) -> Viewport {
    let (view_center, view_height) = fit_view(d, r.width(), r.height());
    Viewport {
        center: r.center().to3(0.0),
        width: r.width(),
        height: r.height(),
        view_center,
        view_height,
        id: next_viewport_id(d),
        frozen_layers: new_vp_frozen(d),
        ..Viewport::default()
    }
}

pub(super) fn viewport_rect(s: &Session, layout: &str, p: &Value) -> Result<Bounds2> {
    match (point_param(p, "p1"), point_param(p, "p2")) {
        (Some(a), Some(b)) => Ok(Bounds2::new(a, b)),
        _ => printable(s, layout),
    }
}

pub(super) fn validate_rect(rect: Bounds2) -> Result<()> {
    if rect.is_empty() || !rect.min.is_finite() || !rect.max.is_finite() || rect.width() < 1e-6 || rect.height() < 1e-6 {
        return Err(bad("mview", "the viewport has no area"));
    }
    if rect.width() > 1e7 || rect.height() > 1e7 {
        return Err(bad("mview", "the viewport is too large"));
    }
    Ok(())
}

/// Add `count` viewports tiling `rect` in a layout, each zoomed to the model extents.
pub(super) fn add_viewports(s: &mut Session, space: &Space, rect: Bounds2, count: usize, arrangement: &str) -> Result<Vec<Handle>> {
    if !(1..=4).contains(&count) {
        return Err(bad("mview", "count must be 1, 2, 3 or 4"));
    }
    validate_rect(rect)?;
    let common = s.current_common();
    let d = s.doc_mut()?;
    let mut out = Vec::new();
    for r in split(rect, count, arrangement) {
        let vp = new_viewport(d, r);
        out.push(d.add(space, common.clone(), EntityKind::Viewport(vp))?);
    }
    Ok(out)
}

pub(super) fn mview(s: &mut Session, p: &Value, count: usize, cmd: &str) -> Result<Value> {
    if cmd == "vports" && s.layout_space() == Space::Model && p.get("layout").is_none() {
        // View > Viewports > n in the Model tab: tiled viewports.
        return view::tile_model(s, p, count);
    }
    let space = target_layout(s, cmd, p)?;
    let Space::Paper(name) = &space else { return Err(bad(cmd, "not a layout")) };
    let rect = viewport_rect(s, name, p)?;
    let arrangement = str_param(p, "arrangement").unwrap_or("");
    let hs = add_viewports(s, &space, rect, count, arrangement)?;
    Ok(json!({ "viewports": hs.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
}

pub(super) fn run_mview_n(s: &mut Session, p: &Value, n: usize) -> Result<Value> {
    mview(s, p, n, "vports")
}

fn layer_list(p: &Value, key: &str) -> Vec<String> {
    match p.get(key) {
        Some(Value::String(s)) => s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).take(10_000).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).take(10_000).collect(),
        _ => Vec::new(),
    }
}

fn viewport_json(h: Handle, v: &Viewport) -> Value {
    json!({
        "handle": h.hex(),
        "id": v.id,
        "center": [v.center.x, v.center.y],
        "width": v.width,
        "height": v.height,
        "viewCenter": [v.view_center.x, v.view_center.y],
        "viewHeight": v.view_height,
        "twist": v.view_twist().to_degrees(),
        "fromBelow": v.from_below,
        "scale": if v.view_height > 0.0 { v.height / v.view_height } else { 0.0 },
        "locked": v.locked,
        "on": v.on,
        "clip": v.clip.map(|h| h.hex()),
        "frozenLayers": v.frozen_layers,
        "layerColors": v.layer_colors.iter().map(|(l, c)| json!({ "layer": l, "color": c.name() })).collect::<Vec<_>>(),
    })
}

pub(super) fn run_viewport_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "viewport.set";
    let d = s.doc()?;
    let mut hs: Vec<Handle> =
        targets(s, p)?.into_iter().filter(|h| d.entity(*h).is_some_and(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1))).collect();
    // Inside a viewport (MSPACE) the active viewport is the default.
    if hs.is_empty()
        && p.get("handle").is_none()
        && p.get("handles").is_none()
        && let Some((h, _)) = s.state()?.active_viewport()
    {
        hs.push(h);
    }
    if hs.is_empty() {
        return Err(bad(cmd, "no viewport given (pass `handle` or select a viewport)"));
    }
    let scale = match p.get("scale") {
        Some(v) => Some(parse_scale(v).ok_or_else(|| bad(cmd, "`scale` must be a positive number or \"a:b\""))?),
        None => None,
    };
    let view_height = match p.get("viewHeight") {
        Some(v) => Some(v.as_f64().filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| bad(cmd, "`viewHeight` must be positive"))?),
        None => None,
    };
    let center = match p.get("center") {
        Some(v) => Some(point_value(v).ok_or_else(|| bad(cmd, "`center` must be [x, y]"))?),
        None => None,
    };
    let locked = p.get("locked").and_then(Value::as_bool);
    let freeze = layer_list(p, "freeze");
    let thaw = layer_list(p, "thaw");
    // Per-viewport layer colours: {layer: colour} (null clears the override).
    let mut colors: Vec<(String, Option<cadcraft_color::Color>)> = Vec::new();
    if let Some(m) = p.get("colors").and_then(Value::as_object) {
        for (layer, c) in m.iter().take(10_000) {
            let col = match c {
                Value::Null => None,
                Value::String(t) => Some(cadcraft_color::Color::parse(t).ok_or_else(|| bad(cmd, format!("bad colour for `{layer}`")))?),
                Value::Number(n) => Some(
                    n.as_u64()
                        .and_then(|i| u8::try_from(i).ok())
                        .filter(|i| *i > 0)
                        .map(cadcraft_color::Color::Index)
                        .ok_or_else(|| bad(cmd, "colour index 1..255"))?,
                ),
                _ => return Err(bad(cmd, "`colors` values are colours or null")),
            };
            if matches!(col, Some(cadcraft_color::Color::ByLayer | cadcraft_color::Color::ByBlock)) {
                return Err(bad(cmd, "a viewport layer colour must be an index or true colour"));
            }
            colors.push((layer.clone(), col));
        }
    }
    let changes_view = scale.is_some() || view_height.is_some() || center.is_some();
    if changes_view
        && locked != Some(false)
        && let Some(h) = hs.iter().find(|h| d.entity(**h).is_some_and(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.locked)))
    {
        return Err(bad(cmd, format!("viewport {} is locked", h.hex())));
    }
    // Share the original for queries and unchanged properties. Publish the candidate
    // only once, after every requested edit has succeeded.
    let mut edited = s.state()?.doc.clone();
    let mut out = Vec::new();
    for h in hs {
        let Some(EntityKind::Viewport(current)) = edited.entity(h).map(|e| &e.kind) else {
            return Err(bad(cmd, format!("viewport {} no longer exists", h.hex())));
        };
        if changes_view && current.locked && locked != Some(false) {
            return Err(bad(cmd, format!("viewport {} is locked", h.hex())));
        }
        let mut v = current.clone();
        if let Some(vh) = scale.and_then(|sc| view_height_at(&v, sc)) {
            v.view_height = vh;
        }
        if let Some(vh) = view_height {
            v.view_height = vh;
        }
        if let Some(c) = center {
            v.view_center = c;
        }
        if let Some(l) = locked {
            v.locked = l;
        }
        for f in &freeze {
            if !v.frozen_layers.iter().any(|x| x.eq_ignore_ascii_case(f)) {
                v.frozen_layers.push(f.clone());
            }
        }
        v.frozen_layers.retain(|x| !thaw.iter().any(|t| t.eq_ignore_ascii_case(x)));
        for (layer, c) in &colors {
            v.layer_colors.retain(|(n, _)| !n.eq_ignore_ascii_case(layer));
            if let Some(c) = c {
                v.layer_colors.push((layer.clone(), *c));
            }
        }
        out.push(viewport_json(h, &v));
        if v != *current {
            Arc::make_mut(&mut edited).modify_entity(h, |e| e.kind = EntityKind::Viewport(v)).map_err(|e| bad(cmd, e.to_string()))?;
        }
    }
    if !Arc::ptr_eq(&edited, &s.state()?.doc) {
        s.state_mut()?.doc = edited;
        s.touch();
    }
    Ok(Value::Array(out))
}

pub(crate) fn view_height_at(v: &Viewport, scale: f64) -> Option<f64> {
    Some(v.height / scale).filter(|vh| vh.is_finite() && *vh > 0.0)
}
