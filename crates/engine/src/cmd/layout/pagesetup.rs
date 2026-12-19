//! PAGESETUP: query stored settings, or validate a complete candidate before saving it.

use cadcraft_doc::PageSetup;
use serde_json::{Value, json};

use super::params::{layout_name, millimetres, parse_scale};
use super::plotstyle;
use crate::cmd::{bad, plotters, str_param};
use crate::{Result, Session};

pub(super) fn run_pagesetup(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pagesetup";
    let keys = [
        "device",
        "paper",
        "width",
        "height",
        "landscape",
        "paperUnits",
        "margins",
        "lineweights",
        "plotArea",
        "scale",
        "scaleToFit",
        "center",
        "plotStyleTable",
        "displayPlotStyles",
        "plotTransparency",
    ];
    let changes = keys.iter().any(|k| p.get(k).is_some());
    // Model keeps only its plot style table (the rest of its plot settings are chosen per plot).
    if str_param(p, "layout").is_some_and(|n| n.eq_ignore_ascii_case("model")) {
        if let Some(k) = keys.iter().find(|k| **k != "plotStyleTable" && p.get(**k).is_some()) {
            return Err(bad(cmd, format!("Model keeps only `plotStyleTable`; `{k}` is chosen for each plot")));
        }
        if let Some(v) = str_param(p, "plotStyleTable")
            && plotstyle::table_choice_changes(s.doc()?, v, true)
            && plotstyle::set_model_table(s.doc_mut()?, v)
        {
            s.touch();
        }
        let table = s.doc()?.model_page.as_ref().map(|m| m.plot_style_table.clone()).unwrap_or_default();
        return Ok(json!({ "layout": "Model", "page": { "plotStyleTable": table } }));
    }
    let name = match str_param(p, "layout") {
        Some(n) => Some(layout_name(cmd, s.doc()?, n)?),
        None => s.space().layout().map(str::to_string),
    };
    let Some(name) = name else {
        if changes {
            return Err(bad(cmd, "pass `layout` (Model keeps only its `plotStyleTable`, with `layout: \"Model\"`)"));
        }
        // Report every layout's page setup.
        let d = s.doc()?;
        return Ok(json!({
            "layouts": d.layouts.iter().map(|l| json!({"name": l.name, "page": serde_json::to_value(&l.page).unwrap_or(Value::Null)})).collect::<Vec<_>>(),
            "papers": cadcraft_render::PAPER_SIZES.iter().map(|p| p.name).collect::<Vec<_>>(),
            "plotStyleTables": cadcraft_doc::BUILTIN_PLOT_STYLE_TABLES,
            "devices": plotters::device_names(),
        }));
    };
    let mut page = s.doc()?.layout(&name).map(|l| l.page.clone()).unwrap_or_default();
    if changes {
        apply_paper(cmd, p, &mut page)?;
        apply_plot_settings(cmd, p, &mut page)?;
        let d = s.doc_mut()?;
        if str_param(p, "plotStyleTable").is_some() {
            // A table from the user's plot style folder travels with the drawing.
            plotstyle::keep_folder_copy(d, &page.plot_style_table);
        }
        if let Some(l) = d.layouts.iter_mut().find(|l| l.name == name) {
            l.page = page.clone();
        }
        s.touch();
    }
    Ok(json!({ "layout": name, "page": serde_json::to_value(&page).unwrap_or(Value::Null) }))
}

fn apply_paper(cmd: &str, p: &Value, page: &mut PageSetup) -> Result<()> {
    // The standard size the layout had before this call, so that resubmitting it (the Plot
    // dialog's Apply to Layout always sends `paper`) keeps the layout's paper units.
    let old_paper = cadcraft_render::paper_size(&page.paper).map(|ps| ps.name);
    let turned = p.get("landscape").and_then(Value::as_bool).filter(|l| *l != page.landscape);
    // The orientation first: a paper taken from a device turns its margins to the sheet the page
    // names when `page_device` copies them.
    if let Some(l) = turned {
        page.landscape = l;
    }
    // A plotter's own papers (with their printable areas) come first.
    let device_paper = plotters::page_device(cmd, p, page)?;
    // A page that keeps its paper keeps its margins, and the margins are measured against the
    // sheet's axes: turning the orientation turns them too (#1266). Explicit margins are already
    // on the new sheet's axes.
    if turned.is_some() && !device_paper && p.get("margins").is_none() {
        page.margins_mm = if page.landscape { plotters::landscape_margins(page.margins_mm) } else { plotters::portrait_margins(page.margins_mm) };
    }
    if let Some(paper) = p.get("paper").filter(|_| !device_paper) {
        let n = paper.as_str().ok_or_else(|| bad(cmd, "`paper` must be a paper name"))?;
        let ps = cadcraft_render::paper_size(n).ok_or_else(|| {
            let known: Vec<&str> = cadcraft_render::PAPER_SIZES.iter().filter_map(|p| p.aliases.first().copied()).collect();
            bad(cmd, format!("unknown paper size `{n}` (known: {})", known.join(", ")))
        })?;
        page.paper = ps.name.into();
        page.width_mm = ps.width_mm;
        page.height_mm = ps.height_mm;
    }
    // The picked paper's own units become the layout's paper units: millimetres for a metric
    // paper, else the drawing's MEASUREMENT. Otherwise ISO A0 in a new (imperial) drawing's
    // layout is 33.11 x 46.81 units (#2836). This holds for a standard size from the page's
    // device's list too (the built-in devices list every standard size), and a device's own
    // paper that is not a standard size keeps the layout's units. Only a saved page setup changes
    // units; a one-off plot's `paper` keeps the layout's, so its objects stay the size they were
    // drawn. A custom `width` and `height` in the same call replace this paper below, and a
    // custom size keeps the layout's units, with `paper` or without it. The same paper the layout
    // already has keeps its units too, so an explicit choice survives it. An explicit
    // `paperUnits` in the same call wins (below).
    if p.get("paper").is_some()
        && p.get("width").is_none()
        && p.get("height").is_none()
        && let Some(ps) = cadcraft_render::paper_size(&page.paper)
        && old_paper != Some(ps.name)
    {
        page.paper_mm = (!ps.imperial).then_some(true);
    }
    let mm = |k: &str| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0 && *v <= 5080.0);
    match (mm("width"), mm("height")) {
        (Some(w), Some(h)) => {
            page.paper = format!("User ({w:.2} x {h:.2} MM)");
            page.width_mm = w.min(h);
            page.height_mm = w.max(h);
        }
        (None, None) if p.get("width").is_none() && p.get("height").is_none() => {}
        _ => return Err(bad(cmd, "`width` and `height` (mm, 0-5080) are both required for a custom size")),
    }
    // Paper units: what one paper-space unit is on this layout, whatever the paper's own family
    // (an ARCH D sheet can be drawn in millimetres, #3249).
    if let Some(v) = p.get("paperUnits") {
        page.paper_mm = Some(match v.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("mm" | "millimeters" | "millimetres") => true,
            Some("in" | "inch" | "inches") => false,
            _ => return Err(bad(cmd, "`paperUnits` must be \"mm\" or \"inches\"")),
        });
    }
    if let Some(m) = p.get("margins") {
        page.margins_mm = millimetres(m, 0.0..=1000.0).ok_or_else(|| bad(cmd, "`margins` must be [left, bottom, right, top] in mm"))?;
    }
    Ok(())
}

fn apply_plot_settings(cmd: &str, p: &Value, page: &mut PageSetup) -> Result<()> {
    if let Some(v) = p.get("lineweights").and_then(Value::as_bool) {
        page.lineweights = v;
    }
    if let Some(v) = p.get("scaleToFit").and_then(Value::as_bool) {
        page.scale_to_fit = v;
    }
    if let Some(v) = p.get("center").and_then(Value::as_bool) {
        page.center = v;
    }
    if let Some(v) = p.get("scale") {
        page.scale = parse_scale(v).ok_or_else(|| bad(cmd, "`scale` must be positive"))?;
    }
    if let Some(v) = str_param(p, "plotArea") {
        let v = v.to_ascii_lowercase();
        if !["layout", "extents", "display", "window", "limits"].contains(&v.as_str()) {
            return Err(bad(cmd, "`plotArea` must be layout, extents, display, window or limits"));
        }
        // Layout plotting always prints the whole sheet; the other areas are only stored for DXF round trips.
        if v != "layout" && v != page.plot_area {
            return Err(bad(cmd, format!("plot area `{v}` is not available yet; layouts plot the whole sheet (`layout`)")));
        }
        page.plot_area = v;
    }
    if let Some(v) = str_param(p, "plotStyleTable") {
        page.plot_style_table = v.chars().take(260).collect();
    }
    if let Some(v) = p.get("displayPlotStyles").and_then(Value::as_bool) {
        page.show_plot_styles = v;
    }
    if let Some(v) = p.get("plotTransparency").and_then(Value::as_bool) {
        page.plot_transparency = v;
    }
    Ok(())
}
