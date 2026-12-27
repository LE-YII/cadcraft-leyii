//! PLOT / EXPORTPDF: resolve sheets, render through the host and deliver the result.

use cadcraft_doc::{Drawing, Space};
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::paper::MAX_PLOT_OFFSET_MM;
use serde_json::{Value, json};

use super::params::{layout_name, millimetres, model_limits, parse_scale};
use super::plotstyle;
use crate::cmd::{bad, file, plotters, point_value, str_param};
use crate::{Result, Session};

/// Most sheets in one plot (the PDF writer's own limit, `cadcraft_io::pdf::MAX_PAGES`).
pub(super) const MAX_PLOT_SHEETS: usize = 256;

/// The sheets of a multi-sheet plot, as canonical names: the `layouts` list (`"Model"` or layout
/// names, any case) or `"all"` (Model if it has objects, then every layout in tab order).
fn plot_sheets(cmd: &str, d: &Drawing, v: &Value) -> Result<Vec<String>> {
    // Check the limit before sorting layouts or resolving and copying every supplied name.
    let check_count = |count: usize| match count {
        0 => Err(bad(cmd, "there are no sheets to plot")),
        1..=MAX_PLOT_SHEETS => Ok(()),
        _ => Err(bad(cmd, format!("at most {MAX_PLOT_SHEETS} sheets fit in one PDF"))),
    };
    let invalid = || bad(cmd, "`layouts` must be a list of layout names or \"all\"");
    match v {
        Value::String(a) if a.eq_ignore_ascii_case("all") => {
            let model = (!d.model.is_empty()).then(|| "Model".to_string());
            check_count(d.layouts.len().saturating_add(usize::from(model.is_some())))?;
            let mut layouts: Vec<_> = d.layouts.iter().collect();
            layouts.sort_by_key(|l| l.tab_order);
            Ok(model.into_iter().chain(layouts.iter().map(|l| l.name.clone())).collect())
        }
        Value::Array(a) => {
            check_count(a.len())?;
            a.iter()
                .map(|n| match n.as_str() {
                    Some(n) if n.eq_ignore_ascii_case("model") => Ok("Model".to_string()),
                    Some(n) => layout_name(cmd, d, n),
                    None => Err(invalid()),
                })
                .collect()
        }
        _ => Err(invalid()),
    }
}

/// PLOT / EXPORTPDF. Besides the page setup overrides, the plotter takes `layouts?: [name |
/// "Model"] | "all"` (several sheets in one PDF, one page each, labelled with the layout names),
/// `layers?: bool` (drawing layers as PDF layers, default on), `offLayers?: bool` (layers that
/// are off on hidden PDF layers), `links?: [{handle, url}]` (hyperlinks) and `title?`.
pub(super) fn run(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let opts = plotters::plot_options(s, p, cmd)?;
    run_prepared(s, opts, cmd)
}

/// The typed command has already resolved the device and converted the scale to sheet units.
pub(super) fn run_prepared(s: &mut Session, mut opts: Value, cmd: &str) -> Result<Value> {
    let hook = file::io().and_then(|h| h.plot).ok_or_else(|| bad(cmd, "plotting is not available in this build"))?;
    let target = PlotTarget::resolve(s, &opts, cmd)?;
    target.prepare_render(s, &mut opts, cmd)?;
    file::update_room_labels(s)?;
    // The Model tab plots in its live view: on a tiled Model tab the current tile's twist and
    // centre live in the session, while the drawing's saved `*Active` tiles stay at the first
    // tile's view (the untiled record alone follows view changes). Send the override when the
    // live view is turned or the saved tile is (an explicit zero suppresses a stale saved twist);
    // an unrotated plot with no saved twist adds nothing to the plot options.
    let live_model_view = s.state().ok().and_then(|st| st.live_model_view());
    let live_twist = live_model_view.and_then(|v| Drawing::model_plot_twist(v.twist, v.center));
    let saved_twist = s.doc().ok().and_then(Drawing::active_model_view_twist);
    if let Some(v) = live_model_view
        && let Some(o) = opts.as_object_mut()
        && (live_twist.is_some() || saved_twist.is_some())
    {
        o.insert("modelView".into(), json!({ "twist": v.twist, "center": [v.center.x, v.center.y] }));
    }
    let (bytes, notes) = file::plot_noted(hook, &s.state()?.shown_drawing(), &target.space, &opts).map_err(|e| bad(cmd, e))?;

    let mut result = target.deliver(s, &opts, cmd, &bytes)?;
    file::report_notes(s, &mut result, notes);
    target.remember_table(s, &opts)?;
    Ok(result)
}

/// The host needs a render space; a multi-sheet PDF reports its first sheet instead.
struct PlotTarget {
    space: Space,
    layout: String,
    pages: usize,
    printer: Option<String>,
    is_image: bool,
}

impl PlotTarget {
    fn resolve(s: &Session, p: &Value, cmd: &str) -> Result<Self> {
        // Checked here for a clear error; the plotter resolves the names the same way.
        let sheets = p.get("layouts").map(|v| plot_sheets(cmd, s.doc()?, v)).transpose()?;

        // `layout` and `layouts` must name the same sheet(s), or the reply would name one sheet and the render another.
        if let (Some(n), Some(names)) = (str_param(p, "layout"), sheets.as_deref())
            && !matches!(names, [only] if only.eq_ignore_ascii_case(n))
        {
            return Err(bad(cmd, "`layout` and `layouts` name different sheets; give only one of them"));
        }
        let printer = str_param(p, "printer").map(str::trim).filter(|n| !n.is_empty());
        // One job is printed on one paper: sheets of other sizes would come out clipped.
        if printer.is_some() && sheets.as_ref().is_some_and(|names| names.len() > 1) {
            return Err(bad(cmd, "a printer prints one sheet at a time: plot each layout separately"));
        }
        // A printer always takes the PDF, whatever `output` says.
        let is_image = printer.is_none()
            && p.get("output").and_then(Value::as_str).is_some_and(|o| o.eq_ignore_ascii_case("png") || o.eq_ignore_ascii_case("svg"));
        let space = match str_param(p, "layout") {
            Some(n) if n.eq_ignore_ascii_case("model") => Space::Model,
            Some(n) => Space::Paper(layout_name(cmd, s.doc()?, n)?),
            // A PNG or SVG holds one render: a single `layouts` entry names the sheet to draw (the PDF
            // path resolves `layouts` itself), not whatever space the session happens to show.
            None => match sheets.as_deref() {
                Some(names) if sent_twist(p).is_some() && names.iter().any(|n| n.eq_ignore_ascii_case("model")) => Space::Model,
                Some([only]) if is_image => {
                    if only.eq_ignore_ascii_case("model") {
                        Space::Model
                    } else {
                        Space::Paper(only.clone())
                    }
                }
                _ => s.space(),
            },
        };
        let layout = match &sheets {
            Some(names) => names.first().cloned().unwrap_or_default(),
            None => space.tab_name().to_string(),
        };
        let pages = sheets.as_ref().map_or(1, Vec::len);
        Ok(Self { space, layout, pages, printer: printer.map(str::to_owned), is_image })
    }

    fn prepare_render(&self, s: &Session, opts: &mut Value, cmd: &str) -> Result<()> {
        if let Some(raw) = opts.get("offset") {
            millimetres::<2>(raw, -MAX_PLOT_OFFSET_MM..=MAX_PLOT_OFFSET_MM)
                .ok_or_else(|| bad(cmd, "`offset` must contain exactly two finite millimetre values within ±100000"))?;
        }
        // A printer takes the PDF (before the output's own checks: an SVG asked for is not what prints).
        if self.printer.is_some()
            && let Some(o) = opts.as_object_mut()
        {
            o.insert("output".into(), json!("pdf"));
            // Printers feed portrait sheets: a landscape plot comes already turned.
            o.insert("portraitMedia".into(), json!(true));
        }
        if matches!(self.space, Space::Model)
            && opts.get("output").and_then(Value::as_str).is_some_and(|output| output.eq_ignore_ascii_case("svg"))
            && opts.get("center").and_then(Value::as_bool) == Some(false)
        {
            return Err(bad(cmd, "model-space plot offsets are not supported for SVG; choose PDF/PNG or center the plot"));
        }
        let scale = opts
            .get("scale")
            .map(|v| parse_scale(v).ok_or_else(|| bad(cmd, "`scale` must be positive: paper units per drawing unit, or a ratio such as \"1:50\"")))
            .transpose()?;
        let window = plot_window(s, opts, cmd, &self.space)?;
        let transparency = plotters::plot_transparency(s, opts);
        if let Some(o) = opts.as_object_mut() {
            if let Some(k) = scale {
                o.insert("scale".into(), json!(k));
            }
            o.remove("twist");
            if let Some((w, twist)) = window {
                if let Some(twist) = twist {
                    o.insert("twist".into(), json!(twist.to_degrees()));
                }
                o.insert("window".into(), json!([[w.min.x, w.min.y], [w.max.x, w.max.y]]));
            }
            // Without one, the plotter uses each sheet's page setup.
            match transparency {
                Some(t) => o.insert("plotTransparency".into(), json!(t)),
                None => o.remove("plotTransparency"),
            };
        }
        // A PNG or SVG holds one render: several sheets would report `pages: N` but write only one.
        if self.is_image && self.pages > 1 {
            return Err(bad(cmd, "`layouts` with several sheets needs PDF output; PNG and SVG hold one sheet, so plot each layout separately"));
        }
        Ok(())
    }

    fn deliver(&self, s: &mut Session, p: &Value, cmd: &str, bytes: &[u8]) -> Result<Value> {
        let Self { layout, pages, .. } = self;
        if let Some(printer) = self.printer.as_deref() {
            let copies = p.get("copies").and_then(Value::as_u64).unwrap_or(1);
            let title = format!("{} - {layout}", s.state()?.title);
            let paper = str_param(p, "printerPaper").or_else(|| str_param(p, "paper")).unwrap_or_default();
            let job = plotters::print_pdf(cmd, printer, paper, copies, &title, bytes)?;
            let copies = copies.clamp(1, plotters::MAX_COPIES);
            return Ok(json!({ "printer": printer, "job": job, "copies": copies, "bytes": bytes.len(), "layout": layout, "pages": pages }));
        }
        let format = str_param(p, "output").unwrap_or("pdf").to_ascii_lowercase();
        let mut result = json!({ "bytes": bytes.len(), "layout": layout, "pages": pages, "format": format });
        if let Some(path) = str_param(p, "path") {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let folder = file::new_folder(path);
                file::write_output(s, cmd, path, bytes)?;
                file::report_new_folder(s, &mut result, folder);
            }
            #[cfg(target_arch = "wasm32")]
            file::deliver_file(cmd, path, bytes, file::deliver())?;
            result["path"] = json!(path);
        } else {
            result["data"] = json!(file::base64_encode(bytes));
        }
        Ok(result)
    }

    // A table from the user's plot style folder that a plot used travels with the drawing, as
    // one chosen in a page setup does, and Model, which has no page setup dialog of its own,
    // remembers the table it last plotted with. A preview (an image with no file) changes nothing,
    // and so does a plot whose output was refused or failed: this runs only once it is written
    // or the printer has taken it.
    fn remember_table(&self, s: &mut Session, p: &Value) -> Result<()> {
        let Some(table) = str_param(p, "plotStyleTable") else { return Ok(()) };
        if self.is_image && str_param(p, "path").is_none() {
            return Ok(());
        }
        let model = self.pages == 1 && self.layout.eq_ignore_ascii_case("model");
        // Checked first: `doc_mut` copies the drawing, which records an undo step even for no change.
        if plotstyle::table_choice_changes(s.doc()?, table, model) {
            let d = s.doc_mut()?;
            let changed = if model { plotstyle::set_model_table(d, table) } else { plotstyle::keep_folder_copy(d, table) };
            if changed {
                s.touch();
            }
        }
        Ok(())
    }
}

/// The model-space rectangle a plot of `plotArea` covers: `extents` (default) plots everything,
/// `display` the current model view, `limits` the drawing limits, `window` the `window` corners.
/// Layouts plot their sheet (`layout`).
pub(super) fn plot_window(s: &Session, p: &Value, cmd: &str, space: &Space) -> Result<Option<(Bounds2, Option<f64>)>> {
    // A model window sent with its `twist` is a window plot, `plotArea` or not.
    let twisted = *space == Space::Model && p.get("window").is_some_and(Value::is_array) && sent_twist(p).is_some();
    let area = str_param(p, "plotArea").or(twisted.then_some("window")).map(str::to_ascii_lowercase);
    let mut twist = None;
    let w = match (space, area.as_deref()) {
        (_, None) | (Space::Model, Some("extents")) | (Space::Paper(_), Some("layout")) => return Ok(None),
        (Space::Paper(_), Some(_)) => return Err(bad(cmd, "a layout plots its whole sheet: `plotArea` must be layout")),
        (Space::Model, Some("display")) => {
            // Display is the rectangle in the live view's frame. Keep `plotArea` in
            // the plotter options so it does not rotate these bounds like a world window.
            let v = s.state()?.live_model_view().unwrap_or_default();
            let (px, py) = s.viewport_px;
            let aspect = if px.is_finite() && py.is_finite() && px > 0.0 && py > 0.0 { px / py } else { 1.0 };
            let half = Vec2::new(v.height * aspect / 2.0, v.height / 2.0);
            Bounds2::new(v.center - half, v.center + half)
        }
        (Space::Model, Some("limits")) => model_limits(s.doc()?),
        (Space::Model, Some("window")) => {
            let corners = p.get("window").and_then(Value::as_array);
            let a = corners.and_then(|c| c.first()).and_then(point_value);
            let b = corners.and_then(|c| c.get(1)).and_then(point_value);
            let (Some(a), Some(b)) = (a, b) else {
                return Err(bad(cmd, "`plotArea` window needs `window`: [[x1, y1], [x2, y2]]"));
            };
            // A window picked in a turned view comes with that view's `twist`: it is square to
            // that view, and the plot shows the drawing turned with it (#3401). Without one the
            // corners are taken as given, as for any script.
            if let Some(t) = p.get("twist") {
                let t = t.as_f64().filter(|t| t.is_finite()).ok_or_else(|| bad(cmd, "`twist` must be a number of degrees"))?;
                twist = Some(plotters::window_twist(t));
            }
            let t = twist.unwrap_or(0.0);
            Bounds2::new(a.rotate(t), b.rotate(t))
        }
        (Space::Model, Some(_)) => return Err(bad(cmd, "`plotArea` must be extents, display, limits or window (layouts: layout)")),
    };
    if plotters::has_area(&w, twist.unwrap_or(0.0)) { Ok(Some((w, twist))) } else { Err(bad(cmd, "the plot area is empty")) }
}

fn sent_twist(p: &Value) -> Option<&Value> {
    p.get("twist").filter(|t| !t.is_null())
}
