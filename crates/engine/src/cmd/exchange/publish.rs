//! PUBLISH plots layouts and PDFBOOK plots rows of frames. Both delegate each output to PLOT.
use crate::cmd::file::io;
use crate::cmd::{bad, str_param};
use crate::{Result, Session};
use cadcraft_doc::{Drawing, EntityKind};
use cadcraft_geom::Bounds2;
use serde_json::{Value, json};
use std::path::Path;

/// Most sheets one PUBLISH plots.
const MAX_SHEETS: usize = 256;

fn output_base(path: &str) -> (&Path, String) {
    let path = Path::new(path);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Drawing".into());
    (path.parent().unwrap_or_else(|| Path::new("")), stem)
}

/// A layout name made safe for a file name.
fn file_part(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') { c } else { '_' }).collect()
}

fn check_sheet_count(count: usize) -> Result<()> {
    match count {
        0 => Err(bad("publish", "there are no sheets to publish")),
        1..=MAX_SHEETS => Ok(()),
        _ => Err(bad("publish", format!("at most {MAX_SHEETS} sheets can be published at once"))),
    }
}

/// Resolve every destination before the first PLOT. Distinct tab names can have the same
/// sanitized file name. All sheets share a directory and stem, so compare just the suffixes.
fn check_destinations(sheets: &[String], dir: &Path, stem: &str) -> Result<()> {
    let mut seen = std::collections::BTreeMap::new();
    for name in sheets {
        let part = file_part(name);
        // Avoid collisions on case-insensitive hosts, including downloaded files.
        let key = if cfg!(any(windows, target_os = "macos", target_arch = "wasm32")) { part.to_uppercase() } else { part };
        if let Some(other) = seen.insert(key, name) {
            let filename = format!("{stem}-{}.pdf", file_part(name));
            if !dir.join(&filename).try_exists().map_err(|err| bad("publish", err.to_string()))? {
                continue;
            }
            return Err(bad("publish", format!("layouts `{other}` and `{name}` both write `{filename}`")));
        }
    }
    Ok(())
}

pub(super) fn run_publish(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let sheets: Vec<String> = match p.get("layouts") {
        Some(v) => {
            let a = v.as_array().ok_or_else(|| bad("publish", "`layouts` must be a list of layout names"))?;
            check_sheet_count(a.len())?;
            a.iter()
                .map(|n| {
                    let n = n.as_str().ok_or_else(|| bad("publish", "`layouts` must be a list of layout names"))?;
                    if n.eq_ignore_ascii_case("model") {
                        return Ok("Model".to_string());
                    }
                    d.layout(n).map(|l| l.name.clone()).ok_or_else(|| bad("publish", format!("no layout `{n}`")))
                })
                .collect::<Result<_>>()?
        }
        None => {
            check_sheet_count(d.layouts.len().saturating_add(usize::from(!d.model.is_empty())))?;
            let mut layouts: Vec<_> = d.layouts.iter().collect();
            layouts.sort_by_key(|l| l.tab_order);
            let model = (!d.model.is_empty()).then(|| "Model".to_string());
            model.into_iter().chain(layouts.iter().map(|l| l.name.clone())).collect()
        }
    };
    let path = str_param(p, "path");
    let base = path.map(output_base);
    if sheets.len() > MAX_SHEETS {
        return Err(bad("publish", format!("at most {MAX_SHEETS} sheets can be published at once")));
    }
    let single_pdf = match p.get("singlePdf") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad("publish", "`singlePdf` must be a boolean")),
    };
    if !single_pdf && let Some((dir, stem)) = &base {
        check_destinations(&sheets, dir, stem)?;
    }
    let strict = match p.get("strict") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad("publish", "`strict` must be a boolean")),
    };
    let missing = crate::cmd::blocks::xref::missing_on(d, &sheets);
    if strict && !missing.is_empty() {
        return Err(EngineError::Other(format!("nothing was published: external references are missing: {}", xref_list(&missing))));
    }
    if single_pdf {
        let mut q = json!({ "layouts": sheets });
        if let Some(path) = str_param(p, "path") {
            q["path"] = json!(path);
        }
        let mut r = s.execute("exportpdf", &q).map_err(|e| match e {
            crate::EngineError::BadParams { msg, .. } => bad("publish", msg),
            other => other,
        })?;
        report_missing_xrefs(s, &mut r, &missing);
        return Ok(r);
    }
    let file_parts = publish_file_parts(&sheets);
    let mut out = Vec::new();
    for (name, part) in sheets.iter().zip(file_parts) {
        let mut q = json!({ "layout": name });
        if let Some((dir, stem)) = &base {
            q["path"] = json!(dir.join(format!("{stem}-{part}.pdf")).to_string_lossy());
        }
        let mut r = s.execute("plot", &q).map_err(|e| bad("publish", format!("{name}: {e}")))?;
        if let Some(o) = r.as_object_mut() {
            o.insert("layout".into(), json!(name));
        }
        out.push(r);
    }
    let message = match path {
        Some(_) => format!("Published {} sheet(s): {}", out.len(), out.iter().filter_map(|r| r["path"].as_str()).collect::<Vec<_>>().join(", ")),
        None => format!("Published {} sheet(s)", out.len()),
    };
    let mut r = json!({ "sheets": out, "message": message });
    report_missing_xrefs(s, &mut r, &missing);
    Ok(r)
}

// ---------- PDFBOOK ----------

/// Frame sizes match a paper to this many millimetres.
const FRAME_TOL_MM: f64 = 0.5;
/// Most frames one PDFBOOK looks at.
const MAX_FRAMES: usize = 100_000;

/// A sheet frame found in model space.
struct Frame {
    window: Bounds2,
    paper: &'static str,
    landscape: bool,
}

/// The standard paper (ISO, JIS or ANSI) a frame of `w` x `h` mm fits (either orientation), and whether
/// it is landscape.
fn paper_for(w: f64, h: f64) -> Option<(&'static str, bool)> {
    cadcraft_render::PAPER_SIZES.iter().find_map(|p| {
        let (pw, ph) = (p.width_mm, p.height_mm);
        if (pw - w).abs() <= FRAME_TOL_MM && (ph - h).abs() <= FRAME_TOL_MM {
            Some((p.name, false))
        } else if (ph - w).abs() <= FRAME_TOL_MM && (pw - h).abs() <= FRAME_TOL_MM {
            Some((p.name, true))
        } else {
            None
        }
    })
}

/// Sheet frames grouped into books: rows of equal lower edge, bottom to top, each left to right.
fn frame_books(d: &Drawing, frame_height: f64, unit: f64) -> (Vec<Vec<Frame>>, usize) {
    let mut found: Vec<(i64, f64, Frame)> = Vec::new();
    let mut skipped = 0;
    for e in d.model.iter().take(MAX_FRAMES) {
        let EntityKind::LwPolyline(pl) = &e.kind else { continue };
        if !pl.closed {
            continue;
        }
        let b = cadcraft_doc::entity_bounds(d, e, 0);
        if b.is_empty() || !b.width().is_finite() || !b.height().is_finite() {
            continue;
        }
        let (w, h) = (b.width() * unit, b.height() * unit);
        if (h - frame_height).abs() > 0.0005 {
            continue;
        }
        match paper_for(w, h) {
            Some((paper, landscape)) => {
                let row = (b.min.y * 1000.0).round();
                if row.is_finite() && row.abs() < 9e15 {
                    found.push((row as i64, b.min.x, Frame { window: b, paper, landscape }));
                }
            }
            None => skipped += 1,
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut books: Vec<Vec<Frame>> = Vec::new();
    let mut last = None;
    for (row, _, f) in found {
        if last != Some(row) {
            books.push(Vec::new());
            last = Some(row);
        }
        if let Some(b) = books.last_mut() {
            b.push(f);
        }
    }
    (books, skipped)
}

pub(super) fn run_pdfbook(s: &mut Session, p: &Value) -> Result<Value> {
    if io().and_then(|h| h.plot).is_none() {
        return Err(bad("pdfbook", "plotting is not available in this build"));
    }
    let num = |k: &str, default: f64| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(default);
    let (frame_height, unit) = (num("frameHeight", 297.0), num("unit", 1.0));
    let (books, skipped) = frame_books(s.doc()?, frame_height, unit);
    if books.is_empty() {
        return Err(bad("pdfbook", format!("no closed polylines {frame_height} mm high (sheet frames) in model space")));
    }
    let sheets: usize = books.iter().map(Vec::len).sum();
    if !book_work_fits(sheets, model_visits(s.doc()?)) {
        return Err(bad(
            "pdfbook",
            format!("{sheets} sheets of a model this large are too much work for one command; plot part of the drawing at a time"),
        ));
    }
    let target = str_param(p, "path").map(str::to_string).or_else(|| s.try_state().and_then(|st| st.path.clone()));
    let (dir, stem) = output_base(target.as_deref().unwrap_or_default());
    let names: Vec<String> = match p.get("names").and_then(Value::as_array) {
        Some(a) => a.iter().filter_map(|n| n.as_str().map(str::to_string)).collect(),
        None => stem.split('^').map(str::to_string).collect(),
    };
    let mut out = Vec::new();
    for (i, frames) in books.iter().enumerate() {
        // A row without its own name is numbered after the drawing.
        let name = names.get(i).map(|n| file_part(n)).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("{}-{}", file_part(&stem), i + 1));
        let pages: Vec<Value> = frames
            .iter()
            .map(|f| json!({ "window": [[f.window.min.x, f.window.min.y], [f.window.max.x, f.window.max.y]], "paper": f.paper, "landscape": f.landscape }))
            .collect();
        let mut q = json!({ "layout": "Model", "pages": pages, "margins": [0, 0, 0, 0] });
        if target.is_some() {
            q["path"] = json!(dir.join(format!("{name}.pdf")).to_string_lossy());
        }
        let mut r = s.execute("plot", &q).map_err(|e| bad("pdfbook", format!("{name}: {e}")))?;
        if let Some(o) = r.as_object_mut() {
            o.insert("name".into(), json!(name));
            o.insert("pages".into(), json!(frames.len()));
        }
        out.push(r);
    }
    let message = format!("Plotted {} book(s), {} sheet(s)", out.len(), books.iter().map(Vec::len).sum::<usize>());
    Ok(json!({ "books": out, "skipped": skipped, "message": message }))
}

/// Give each sheet its own output name. Reserve the original names so a suffix cannot take
/// the name of a later sheet, and compare without case for case-insensitive filesystems.
fn publish_file_parts(sheets: &[String]) -> Vec<String> {
    let parts: Vec<_> = sheets.iter().map(|name| file_part(name)).collect();
    let reserved: BTreeSet<_> = parts.iter().map(|part| part.to_lowercase()).collect();
    let mut used = BTreeSet::new();
    parts
        .into_iter()
        .map(|part| {
            if used.insert(part.to_lowercase()) {
                return part;
            }
            let mut number = 2;
            loop {
                let candidate = format!("{part}-{number}");
                let key = candidate.to_lowercase();
                if !reserved.contains(&key) && used.insert(key) {
                    return candidate;
                }
                number += 1;
            }
        })
        .collect()
}

/// List the xrefs `missing` from the published sheets in the reply, and warn about them.
fn report_missing_xrefs(s: &mut Session, r: &mut Value, missing: &[Value]) {
    if let Some(o) = r.as_object_mut() {
        o.insert("missingXrefs".into(), json!(missing));
    }
    if !missing.is_empty() {
        crate::cmd::file::report_notes(s, r, vec![format!("External references missing from the published sheets: {}", xref_list(missing))]);
    }
}

/// Missing xrefs as text: `site (Not Found), plan|part (Unresolved)`.
fn xref_list(missing: &[Value]) -> String {
    let text = |x: &Value| format!("{} ({})", x["name"].as_str().unwrap_or_default(), x["status"].as_str().unwrap_or_default());
    missing.iter().map(text).collect::<Vec<_>>().join(", ")
}

/// nested reference is one object here, and what it expands to is bounded per page by the
/// renderer's own block-expansion limit, not by this one.
const MAX_BOOK_WORK: u64 = 500_000_000;

/// Copies per axis of a MINSERT array that the renderer draws at most (`crates/render/src/blocks.rs`
/// clamps rows and columns to `1..=10_000`).
const MAX_ARRAY_AXIS: u32 = 10_000;

/// Objects one page draws: the model's objects, and for each block reference its block's direct
/// contents once per array cell (as the renderer clamps the array) plus the reference's own
/// attributes, drawn once. A nested reference inside a block counts as one object.
pub(super) fn model_visits(d: &Drawing) -> usize {
    d.model
        .iter()
        .map(|e| match &e.kind {
            EntityKind::Insert(i) => d.block(&i.block).map_or(1, |b| {
                let cells = (i.rows.clamp(1, MAX_ARRAY_AXIS) as usize).saturating_mul(i.cols.clamp(1, MAX_ARRAY_AXIS) as usize);
                b.entities.len().saturating_mul(cells).saturating_add(i.attribs.len()).saturating_add(1)
            }),
            _ => 1,
        })
        .fold(0usize, usize::saturating_add)
}

/// Whether `frames` pages of a model with `entities` objects stay within [`MAX_BOOK_WORK`].
pub(super) fn book_work_fits(frames: usize, entities: usize) -> bool {
    (frames as u64).saturating_mul(entities as u64) <= MAX_BOOK_WORK
}

use crate::EngineError;
use std::collections::BTreeSet;
