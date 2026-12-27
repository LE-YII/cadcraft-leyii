use super::{Drawing, EntityKind, EntityStore, MAX_NAME, TextBudget, Vec2, Vec3, project_space};
use cadcraft_doc::{Layout, Viewport};
use craft_dwg::direct::{MAX_SHEETS, Plot, Profile, Sheet, Window};
const AREAS: [&str; 6] = ["display", "extents", "limits", "view", "window", "layout"];
pub(super) fn layout(name: &str, index: usize, flags: Option<i16>, plot: Option<&Plot>, entities: EntityStore) -> Option<Layout> {
    let mut l = Layout::new(name, u32::try_from(index).ok()?.checked_add(1)?);
    l.flags = flags.map(i64::from);
    if let Some(p) = plot {
        let page = &mut l.page;
        page.paper.clone_from(&p.paper);
        [page.width_mm, page.height_mm] = p.size;
        page.landscape = p.landscape;
        page.margins_mm = p.margins;
        page.paper_mm = p.mm;
        page.lineweights = p.weights;
        page.center = p.center;
        page.show_plot_styles = p.show_styles;
        page.plot_style_table.clone_from(&p.style);
        page.plot_area = AREAS.get(usize::try_from(p.area).ok()?)?.to_string();
        page.plot_window = p.window;
        page.scale_to_fit = p.fit;
        page.scale = p.scale;
    }
    l.entities = entities;
    Some(l)
}
pub(super) fn project(d: &Drawing, profile: Profile, base: &mut Drawing, left: &mut usize, text: &mut TextBudget) -> Option<Vec<Sheet>> {
    if !(1..=MAX_SHEETS).contains(&d.layouts.len()) {
        return None;
    }
    let mut sheets = Vec::new();
    base.layouts.clear();
    let mut id = 1u32;
    for (i, l) in d.layouts.iter().enumerate() {
        if l.name.len() > MAX_NAME || l.entities.len() > *left {
            return None;
        }
        for e in l.entities.iter() {
            if let EntityKind::Viewport(v) = &e.kind {
                id = id.checked_add(1)?;
                if v.id != id {
                    return None;
                }
            }
        }
        let page = &l.page;
        let plot = if profile.unset() {
            None
        } else {
            if page.paper.len() > MAX_NAME || page.plot_style_table.len() > MAX_NAME || page.paper_mm == Some(d.header.i64("MEASUREMENT", 0) == 1) {
                return None;
            }
            Some(Plot {
                paper: page.paper.clone(),
                size: [page.width_mm, page.height_mm],
                margins: page.margins_mm,
                landscape: page.landscape,
                mm: page.paper_mm,
                weights: page.lineweights,
                center: page.center,
                show_styles: page.show_plot_styles,
                style: page.plot_style_table.clone(),
                area: AREAS.iter().position(|a| *a == page.plot_area)?.try_into().ok()?,
                window: page.plot_window,
                fit: page.scale_to_fit,
                scale: page.scale,
            })
        };
        let objects = project_space(d, &l.entities, left, text)?;
        let flags = if profile.database() { Some(l.flags?.try_into().ok()?) } else { None };
        base.layouts.push(layout(&l.name, i, flags, plot.as_ref(), l.entities.clone())?);
        sheets.push(Sheet { flags, name: l.name.clone(), plot, objects });
    }
    Some(sheets)
}
pub(super) fn window(v: &Viewport, left: &mut usize) -> Option<Window> {
    if v.from_below
        || v.center.z != 0.
        || v.frozen_layers.len() > super::MAX_LAYERS
        || v.frozen_layers.iter().any(|s| s.len() > MAX_NAME)
        || !v.layer_colors.is_empty()
        || v.ucs.is_some()
        || v.ucs_per_viewport
        || !v.extra.is_empty()
    {
        return None;
    }
    *left = left.checked_sub(v.frozen_layers.len())?;
    Some(Window {
        clip: v.clip.map(|h| h.0),
        frozen: v.frozen_layers.clone(),
        center: [v.center.x, v.center.y],
        width: v.width,
        height: v.height,
        target: [v.view_center.x, v.view_center.y],
        view_height: v.view_height,
        twist: v.twist,
        locked: v.locked,
        on: v.on,
    })
}
pub(super) fn editor(w: Window, id: &mut u32) -> Option<Viewport> {
    // The binary format uses per-sheet order, while editor IDs are global.
    *id = id.checked_add(1)?;
    Some(Viewport {
        clip: w.clip.map(super::Handle),
        frozen_layers: w.frozen,
        center: Vec3::new(w.center[0], w.center[1], 0.),
        width: w.width,
        height: w.height,
        view_center: Vec2::new(w.target[0], w.target[1]),
        view_height: w.view_height,
        twist: w.twist,
        locked: w.locked,
        on: w.on,
        id: *id,
        ..Default::default()
    })
}
