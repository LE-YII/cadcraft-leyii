//! PREVIEW renders the active plot setup to a bounded PNG.
use crate::cmd::file::base64_encode;
use crate::cmd::{bad, plotters, str_param};
use crate::{Result, Session};
use cadcraft_color::Rgb;
use cadcraft_doc::Space;
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::paper::{self, Sheet};
use cadcraft_render::raster::{RasterOptions, View};
use serde_json::{Value, json};

/// Default and largest plot preview width, in pixels.
const PREVIEW_PX: u64 = 1200;
const MAX_PREVIEW_PX: u64 = 4096;

/// The space a plot command works on: `layout` ("Model" or a layout name) or the current one.
fn plot_space(cmd: &str, s: &Session, p: &Value) -> Result<Space> {
    Ok(match str_param(p, "layout") {
        Some(n) if n.eq_ignore_ascii_case("model") => Space::Model,
        Some(n) => Space::Paper(s.doc()?.layout(n).map(|l| l.name.clone()).ok_or_else(|| bad(cmd, format!("no layout `{n}`")))?),
        None => s.space(),
    })
}

/// Paper units per drawing unit, as the PDF plotter computes it.
fn plot_scale(b: &Bounds2, sheet: &Sheet, fit: bool, scale: Option<f64>) -> f64 {
    if let Some(s) = scale
        && !fit
    {
        return s;
    }
    if !fit || b.is_empty() {
        return 1.0;
    }
    let s = (sheet.printable.width() / b.width().max(1e-12)).min(sheet.printable.height() / b.height().max(1e-12));
    if s.is_finite() && s > 0.0 { s } else { 1.0 }
}

pub(super) fn run_preview(s: &mut Session, p: &Value) -> Result<Value> {
    let space = plot_space("preview", s, p)?;
    let d = s.doc()?;
    let mut page = match space.layout() {
        Some(n) => d.layout(n).map(|l| l.page.clone()).unwrap_or_default(),
        // Model space plots on ISO A4 (metric) or ANSI A, like the PDF plotter.
        None => paper::model_page(d),
    };
    if let Some(name) = str_param(p, "paper") {
        let ps = paper::paper_size(name).ok_or_else(|| bad("preview", format!("unknown paper size `{name}`")))?;
        page.paper = ps.name.into();
        page.width_mm = ps.width_mm;
        page.height_mm = ps.height_mm;
    }
    // A model-space plot takes its units from the paper it was given (a layout keeps its page setup's).
    if matches!(space, Space::Model) {
        paper::apply_model_paper_units(&mut page);
    }
    if let Some(l) = p.get("landscape").and_then(Value::as_bool) {
        page.landscape = l;
    }
    // A layout's saved page setup (plot window, scale to fit, scale, centring) applies unless the call says otherwise (#2493).
    // An explicit `fit: false` without a `scale` asks for the plain 1:1 plot.
    let plain = p.get("fit").and_then(Value::as_bool) == Some(false) && p.get("scale").is_none();
    let saved = if space.is_paper() && !plain { paper::saved_plot(&page) } else { Default::default() };
    let sheet = Sheet::from_page(&page, paper::page_unit_mm(d, &page));
    let lineweights = p.get("lineweights").and_then(Value::as_bool).unwrap_or(if space.is_paper() { page.lineweights } else { true });
    let transparency = plotters::plot_transparency(s, p).unwrap_or(page.plot_transparency);
    let given_scale = p.get("scale").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0);
    // A saved scale to fit applies only when the call gives neither `fit` nor `scale`, as in the PDF.
    let fit = p.get("fit").and_then(Value::as_bool).unwrap_or(matches!(space, Space::Model) || (saved.fit && given_scale.is_none()));
    let scale = given_scale.or(saved.scale);
    let width = p.get("width").and_then(Value::as_u64).unwrap_or(PREVIEW_PX).clamp(16, MAX_PREVIEW_PX);
    let height = ((width as f64) * sheet.size.y / sheet.size.x).round();
    let height = if height.is_finite() { (height as u64).clamp(16, MAX_PREVIEW_PX) } else { width };
    let px_per_paper_unit = width as f64 / sheet.size.x;
    // Curves are flattened to about half a pixel.
    let est = plot_scale(&saved.window.unwrap_or_else(|| d.extents(&space)), &sheet, fit, scale);
    let tol = 0.5 / (px_per_paper_unit * est);
    let ropts = cadcraft_render::Options {
        tolerance: if tol.is_finite() && tol > 0.0 { tol } else { 0.01 },
        min_dash: 0.0,
        text: true,
        fill: true,
        lineweights,
        transparency,
        ..Default::default()
    };
    let list = cadcraft_render::build_plot(d, &space, &ropts);
    let b = saved.window.unwrap_or(list.bounds);
    // Paper point q shows drawing point (q - to) / k + from.
    let (from, k, to) = if saved.window.is_some() {
        // A saved window, fitted or at a saved scale: its centre (or corner) on the printable area's.
        let c = saved.center;
        (if c { b.center() } else { b.min }, plot_scale(&b, &sheet, fit, scale), if c { sheet.printable.center() } else { sheet.printable.min })
    } else if fit || space == Space::Model {
        (if b.is_empty() { Vec2::ZERO } else { b.center() }, plot_scale(&b, &sheet, fit, scale), sheet.printable.center())
    } else {
        (Vec2::ZERO, plot_scale(&b, &sheet, fit, scale), Vec2::ZERO)
    };
    let world = Bounds2::new((Vec2::ZERO - to) / k + from, (sheet.size - to) / k + from);
    if ![world.min.x, world.min.y, world.max.x, world.max.y].iter().all(|v| v.is_finite()) {
        return Err(bad("preview", "the drawing is too large to preview at this scale"));
    }
    let (w, h) = (u32::try_from(width).unwrap_or(1), u32::try_from(height).unwrap_or(1));
    let view = View::fit(&world, w, h, 0.0);
    let px_per_mm = (px_per_paper_unit / sheet.unit_mm) as f32;
    let ro = RasterOptions {
        background: Rgb(255, 255, 255),
        hairline: 1.0,
        px_per_mm: if lineweights && px_per_mm.is_finite() { px_per_mm } else { 0.0 },
        antialias: true,
    };
    let mut pm = cadcraft_render::raster::render(&list, &view, &ro).ok_or_else(|| bad("preview", "rendering the preview failed"))?;
    // A placed plot (fitted, or a saved window) shows only inside the printable area, as the PDF and PNG plots clip it.
    if fit || saved.window.is_some() || space == Space::Model {
        // The view may scale and centre the sheet (the height cap), so map the printable corners
        // (paper point q shows drawing point (q - to) / k + from) through it.
        let screen = |q: Vec2| {
            let (x, y) = view.to_screen((q - to) / k + from);
            (f64::from(x), f64::from(y))
        };
        // A saved window shows only what lies inside it (#3087): the printable area cut to the
        // window on paper, the same area the PDF and PNG plots clip to.
        let Bounds2 { min, max } = paper::plot_area(&sheet.printable, saved.window.as_ref().map(|w| (w, from, k, to)));
        let (a, b) = (screen(Vec2::new(min.x, max.y)), screen(Vec2::new(max.x, min.y)));
        cadcraft_render::raster::blank_outside_pixels(&mut pm, a, b);
    }
    let png = cadcraft_render::raster::encode_png(&pm).ok_or_else(|| bad("preview", "rendering the preview failed"))?;
    let layout = space.tab_name();
    Ok(json!({ "data": base64_encode(&png), "width": w, "height": h, "layout": layout, "paper": page.paper, "landscape": page.landscape }))
}
