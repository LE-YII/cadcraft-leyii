//! Layout tabs: naming, creation, copying, renaming, deletion and the LAYOUT dispatcher.

use cadcraft_doc::{Drawing, Entity, EntityKind, EntityStore, Handle, Layout, PageSetup, Space};
use cadcraft_geom::Bounds2;
use serde_json::{Value, json};

use super::params::{layout_name, window_bounds};
use super::saveas;
use super::viewport_ops::{add_viewports, fit_bounds, printable};
use crate::cmd::{bad, bool_or, find_command, str_param};
use crate::{Result, Session};

/// Characters AutoCAD does not allow in layout names.
const BAD_CHARS: &[char] = &['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`'];

pub(super) fn check_name(cmd: &str, d: &Drawing, name: &str, except: Option<&str>) -> Result<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(bad(cmd, "layout name is empty"));
    }
    if n.chars().count() > 255 {
        return Err(bad(cmd, "layout name is longer than 255 characters"));
    }
    if n.contains(BAD_CHARS) || n.chars().any(char::is_control) {
        return Err(bad(cmd, format!("invalid layout name `{n}`")));
    }
    if n.eq_ignore_ascii_case("model") {
        return Err(bad(cmd, "`Model` is reserved"));
    }
    if d.layouts.iter().any(|l| l.name.eq_ignore_ascii_case(n) && except.is_none_or(|e| !l.name.eq_ignore_ascii_case(e))) {
        return Err(bad(cmd, format!("layout `{n}` already exists")));
    }
    Ok(n.to_string())
}

pub(super) fn next_layout_name(d: &Drawing) -> String {
    (1..=10_000).map(|i| format!("Layout{i}")).find(|n| d.layout(n).is_none()).unwrap_or_else(|| "Layout".into())
}

pub(super) fn next_copy_name(d: &Drawing, from: &str) -> Option<String> {
    (2..=10_000).map(|i| format!("{from} ({i})")).find(|n| d.layout(n).is_none())
}

fn next_tab_order(d: &Drawing) -> u32 {
    d.layouts.iter().map(|l| l.tab_order).max().unwrap_or(0).saturating_add(1)
}

/// The page setup new layouts get: ANSI A landscape (imperial) or ISO A4 landscape (metric).
fn default_page(d: &Drawing) -> PageSetup {
    let mut p = PageSetup::default();
    if cadcraft_render::paper::paper_unit_mm(d) == 1.0
        && let Some(a4) = cadcraft_render::paper_size("A4")
    {
        p.paper = a4.name.into();
        p.width_mm = a4.width_mm;
        p.height_mm = a4.height_mm;
    }
    p
}

/// The model-space window of a `layout.new`, when it has one: `window: [[x1, y1], [x2, y2]]`.
fn window_param(p: &Value) -> Result<Option<Bounds2>> {
    let Some(raw) = p.get("window").filter(|w| !w.is_null()) else { return Ok(None) };
    let w = window_bounds(raw).ok_or_else(|| bad("layout.new", "`window` needs two corners: [[x1, y1], [x2, y2]]"))?;
    if w.min.is_finite() && w.max.is_finite() && w.width() > 1e-9 && w.height() > 1e-9 && w.width() < 1e12 && w.height() < 1e12 {
        Ok(Some(w))
    } else {
        Err(bad("layout.new", "the window needs a width and a height"))
    }
}

/// LAYOUT.NEW from JSON: add a layout (explicit `viewport` overrides the profile), zoomed to
/// `window` when it has one and to the model extents otherwise.
pub(super) fn run_new(s: &mut Session, p: &Value) -> Result<Value> {
    // Checked before anything is added, so a bad window leaves no layout behind.
    let window = window_param(p)?;
    // With `adapt` the viewport takes the window's proportion: refused before a layout is added if it can't.
    if bool_or(p, "adapt", false) && window.is_some_and(|w| !super::areas::proportion_ok(w)) {
        return Err(bad("layout.new", "the window is too long or too tall for a viewport to take its proportion"));
    }
    let d = s.doc()?;
    let name = match str_param(p, "name") {
        Some(n) => check_name("layout.new", d, n, None)?,
        None => next_layout_name(d),
    };
    let page = default_page(d);
    let order = next_tab_order(d);
    // A refusal after the layout was added puts the drawing back as it was, and leaves no undo step.
    let keep = s.state()?.doc.clone();
    let made = add_layout(s, p, &name, page, order, window);
    if made.is_err() {
        s.state_mut()?.restore_drawing(keep);
    }
    made
}

/// The layout `name` of `run_new`, with its viewport unless `viewport` is false.
fn add_layout(s: &mut Session, p: &Value, name: &str, page: PageSetup, order: u32, window: Option<Bounds2>) -> Result<Value> {
    s.doc_mut()?.layouts.push(Layout { page, ..Layout::new(name, order) });
    let name = name.to_string();
    let mut vp = Value::Null;
    if bool_or(p, "viewport", window.is_some() || s.settings.layout_create_viewport) {
        // AutoCAD behaviour: one viewport over the printable area, zoomed to the model extents,
        // or to the `window` when it has one.
        let space = Space::Paper(name.clone());
        let rect = printable(s, &name)?;
        if let Some(h) = add_viewports(s, &space, rect, 1, "")?.first() {
            if let Some(w) = window {
                if bool_or(p, "adapt", false) {
                    // The window can still be refused for the viewport's size: `run_new` then puts the drawing back.
                    super::areas::fit_viewport(s, *h, w)?;
                } else {
                    show_window(s, *h, w)?;
                }
            }
            vp = json!(h.hex());
        }
    }
    Ok(json!({ "name": name, "viewport": vp }))
}

/// Zoom viewport `h` to the model area `w`.
fn show_window(s: &mut Session, h: Handle, w: Bounds2) -> Result<()> {
    s.doc_mut()?.modify_entity(h, |e| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            (v.view_center, v.view_height) = fit_bounds(w, v.width, v.height);
        }
    })?;
    Ok(())
}

pub(super) fn run_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("layout.delete", "`name` is required"))?;
    let name = layout_name("layout.delete", s.doc()?, name)?;
    if s.doc()?.layouts.len() <= 1 {
        return Err(bad("layout.delete", "a drawing must keep at least one layout"));
    }
    s.doc_mut()?.layouts.retain(|l| l.name != name);
    let gone = Space::Paper(name.clone());
    let st = s.state_mut()?;
    st.views.retain(|(sp, _)| sp != &gone);
    if st.space == gone {
        st.space = Space::Model;
        st.mspace = None;
        st.selection.clear();
    }
    s.touch();
    Ok(json!({ "deleted": name }))
}

pub(super) fn run_rename(s: &mut Session, p: &Value) -> Result<Value> {
    let from = match (str_param(p, "from"), s.layout_space().layout()) {
        (Some(f), _) => f.to_string(),
        (None, Some(n)) => n.to_string(),
        (None, None) => return Err(bad("layout.rename", "`from` is required in the Model tab")),
    };
    let from = layout_name("layout.rename", s.doc()?, &from)?;
    let to = str_param(p, "to").ok_or_else(|| bad("layout.rename", "`to` is required"))?;
    let to = check_name("layout.rename", s.doc()?, to, Some(&from))?;
    let d = s.doc_mut()?;
    if let Some(l) = d.layouts.iter_mut().find(|l| l.name == from) {
        l.name = to.clone();
    }
    if d.active_layout.as_ref().is_some_and(|a| a.eq_ignore_ascii_case(&from)) {
        d.active_layout = Some(to.clone());
    }
    let (old, new) = (Space::Paper(from.clone()), Space::Paper(to.clone()));
    let st = s.state_mut()?;
    for (sp, _) in st.views.iter_mut() {
        if *sp == old {
            *sp = new.clone();
        }
    }
    if st.space == old {
        st.space = new;
    }
    s.touch();
    Ok(json!({ "from": from, "to": to }))
}

pub(super) fn run_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let from = str_param(p, "from").ok_or_else(|| bad("layout.copy", "`from` is required"))?;
    let from = layout_name("layout.copy", s.doc()?, from)?;
    let to = match str_param(p, "to") {
        Some(t) => check_name("layout.copy", s.doc()?, t, None)?,
        None => next_copy_name(s.doc()?, &from).ok_or_else(|| bad("layout.copy", "no free name"))?,
    };
    let d = s.doc_mut()?;
    let Some(src) = d.layouts.iter().find(|l| l.name == from).cloned() else { return Err(bad("layout.copy", "no such layout")) };
    let order = next_tab_order(d);
    let copies: std::collections::HashMap<Handle, Handle> = src.entities.iter().map(|e| (e.handle, d.new_handle())).collect();
    let mut store = EntityStore::new();
    for e in src.entities.iter() {
        let Some(&handle) = copies.get(&e.handle) else { continue };
        let mut copy = Entity { handle, ..Entity::clone(e) };
        crate::cmd::blocks::roomtag::cut(&mut copy);
        // A clipped viewport takes the copy of its boundary, not the one left on the source layout.
        if let EntityKind::Viewport(v) = &mut copy.kind {
            v.clip = v.clip.map(|c| copies.get(&c).copied().unwrap_or(c));
        }
        // An associative hatch follows the copy of its boundary.
        if let EntityKind::Hatch(h) = &mut copy.kind {
            for src in h.loops.iter_mut().flat_map(|l| &mut l.sources) {
                *src = copies.get(src).copied().unwrap_or(*src);
            }
        }
        store.push(copy);
    }
    d.layouts.push(Layout {
        name: to.clone(),
        tab_order: order,
        page: src.page,
        entities: store,
        view: src.view,
        ucs: src.ucs,
        ucs_previous: Vec::new(),
        limits: src.limits,
        flags: src.flags,
        block_name: None,
    });
    // The labels of the copy follow the copies of their outlines.
    crate::cmd::blocks::roomtag::relink(d, &copies.into_iter().collect::<Vec<_>>());
    Ok(json!({ "name": to }))
}

pub(super) fn run_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let mut ls: Vec<&Layout> = d.layouts.iter().collect();
    ls.sort_by_key(|l| l.tab_order);
    let current = s.layout_space();
    Ok(Value::Array(
        ls.iter()
            .map(|l| {
                json!({
                    "name": l.name,
                    "tabOrder": l.tab_order,
                    "current": current == Space::Paper(l.name.clone()),
                    "page": serde_json::to_value(&l.page).unwrap_or(Value::Null),
                    "viewports": l.entities.iter().filter(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1)).map(|e| e.handle.hex()).collect::<Vec<_>>(),
                })
            })
            .collect(),
    ))
}

/// `-LAYOUT`-style dispatcher.
pub(super) fn run_layout(s: &mut Session, p: &Value) -> Result<Value> {
    let opt = str_param(p, "option").unwrap_or("list").to_ascii_lowercase();
    match opt.as_str() {
        "new" | "n" => run_new(s, p),
        "copy" | "c" | "rename" | "r" => {
            let run = if matches!(opt.as_str(), "copy" | "c") { run_copy } else { run_rename };
            // The dispatcher accepts `name` in place of `from`; the explicit key wins.
            if p.get("from").is_none()
                && let Some(name) = p.get("name")
            {
                let mut q = p.clone();
                if let Some(o) = q.as_object_mut() {
                    o.insert("from".into(), name.clone());
                }
                return run(s, &q);
            }
            run(s, p)
        }
        "delete" | "d" => run_delete(s, p),
        "set" | "s" => {
            let set = find_command("layout.set").ok_or_else(|| bad("layout", "layout.set is missing"))?;
            (set.run)(s, p)
        }
        "saveas" | "sa" => saveas::run_saveas(s, p),
        "list" | "?" => run_list(s, p),
        _ => Err(bad("layout", "option must be new, copy, delete, rename, saveas, set or list")),
    }
}
