//! PLAN: the parametric architectural layer.
//!
//! These commands are how an agent (or a script) works on a building plan: import a raster
//! underlay into a first draft, look at an annotated picture of it, edit it by object id, detect
//! the rooms, and build the result into ordinary drawing entities.
//!
//! The plan lives beside the drawing, not inside it. [`plan.build`] writes the entities; the
//! parameters stay available, so the next [`plan.edit`] regenerates what it wrote and leaves the
//! rest of the drawing alone.
//!
//! Inserting a picture and tracing it are two steps, as a user expects them to be: `IMAGEATTACH`
//! only puts the picture in the drawing (an `IMAGE` entity, a reference to trace over), and
//! `PLANIMPORT` reads one — the one picked, or the picture already in the drawing — into wall
//! parameters. Neither does the other's job.

use std::collections::BTreeMap;

use cadcraft_doc::{Common, Drawing, Space};
use cadcraft_plan::build::LAYERS;
use cadcraft_plan::view::ViewOptions;
use cadcraft_plan::{BuildOptions, EditOutcome, ImportOptions, SCHEMA, SpaceOptions};
use serde_json::{Value, json};

use super::{CommandSpec, bad, bool_or, f64_or, str_param};
use crate::{Result, Session};

/// Separates an error's English sentence from a machine-readable reason a front end may state in
/// its own words (see `plan.import`). Defined with the other error shapes.
pub use crate::error::ERROR_DETAIL;

/// The largest underlay file read (64 MiB): a plan scan, not a photo library.
const MAX_UNDERLAY_BYTES: usize = 64 << 20;
/// The largest `.cfplan` read.
const MAX_PLAN_BYTES: usize = 8 << 20;

/// Where a drawing's plan and its last build are kept.
///
/// They are per open drawing, so switching documents switches plans with them. The build's
/// handles are what a rebuild replaces: everything else in the drawing — imported furniture,
/// notes, a border — is left alone.
#[derive(Clone, Debug, Default)]
pub struct PlanState {
    pub plan: Option<cadcraft_plan::Plan>,
    /// The entities the last build wrote.
    pub built: Vec<cadcraft_doc::Handle>,
    /// The file the plan was last saved to or opened from.
    pub path: Option<String>,
    /// The picture last inserted with IMAGEATTACH, so PLANIMPORT can trace it without a path.
    pub last_image: Option<String>,
}

impl PlanState {
    pub fn get(&self) -> std::result::Result<&cadcraft_plan::Plan, String> {
        self.plan.as_ref().ok_or_else(|| "no plan in this drawing: use plan.new or plan.import first".to_string())
    }
    pub fn get_mut(&mut self) -> std::result::Result<&mut cadcraft_plan::Plan, String> {
        self.plan.as_mut().ok_or_else(|| "no plan in this drawing: use plan.new or plan.import first".to_string())
    }
}

/// The plan commands: create, import, inspect, view, edit, detect rooms, build, save, open.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("plan.new", "New Plan", run_new)
            .menu(&["Draw", "Building Plan", "New Plan"])
            .params("{name?, mmPerPixel?, metric?: bool (default true)}")
            .noundo(),
        CommandSpec::new("imageattach", "Insert Image", run_image_attach)
            .menu(&["Insert", "Insert Image..."])
            .alias(&["iat", "image"])
            .params("{path?, data? (base64 PNG/JPEG), at?: [x, y] (default: view centre or 0,0), width? (drawing units; default: the view's width), height?, locked?: bool}")
            .noundo(),
        CommandSpec::new("plan.import", "Trace Image into Walls", run_import)
            .menu(&["Draw", "Building Plan", "Import Image..."])
            .alias(&["planimage"])
            .params("{path?, data? (base64 PNG/JPEG), mmPerPixel?, wallMin?, wallMax?, maxWallLen?, name?, foreground?: dark|light|auto (default auto), solidWalls?: bool (default true), minRunFraction? (default 0.03)} → {report, plan}")
            .noundo(),
        CommandSpec::new("plan.inspect", "Inspect Plan", run_inspect)
            .params("{detail?: bool (default true), objects?: walls|axes|openings|spaces|labels} → {revision, counts, axes, walls, spaces, labels}")
            .noundo(),
        CommandSpec::new("plan.view", "View Plan", run_view)
            .params("{width?, height?, grid?: bool (default true), labels?: bool (default true), axes?, spaces?, path?, image?: bool (default true)} → {pngBase64?, width, height, bounds, labelsWritten}")
            .noundo(),
        CommandSpec::new("plan.edit", "Edit Plan", run_edit)
            .params("{commands: text | commands?: [text], autoSpaces?: bool (default false)} → {applied, rejected, created, deleted, revision, spaces}")
            .noundo(),
        CommandSpec::new("plan.spaces", "Detect Rooms", run_spaces)
            .params("{resolution?, minArea?, closePixels?, seeds?: [[x,y]], auto?: bool (default true)} → {spaces}")
            .noundo(),
        CommandSpec::new("plan.build", "Build Plan", run_build)
            .menu(&["Draw", "Building Plan", "Build Walls and Openings"])
            .alias(&["planbuild"])
            .params("{layers?: [name], replace?: bool (default true)} → {handles, replaced, walls, openings, spaces}"),
        CommandSpec::new("plan.save", "Save Plan", run_save).params("{path}").noundo(),
        CommandSpec::new("plan.open", "Open Plan", run_open).params("{path}").noundo(),
        CommandSpec::new("plan.calibrate", "Calibrate Plan Scale", run_calibrate)
            .params("{p1, p2, distance (mm) | mmPerPixel} → {mmPerPixel, scaled}")
            .noundo(),
        CommandSpec::new("plan.help", "Plan Command Help", run_help).params("{} → {edit, import}").noundo(),
    ]
}

/// The active document's plan, or a message saying which command starts one.
fn state<'a>(s: &'a mut Session, cmd: &str) -> Result<&'a mut PlanState> {
    Ok(&mut s.state_mut().map_err(|e| bad(cmd, e.to_string()))?.plan)
}

// ---------------- commands ----------------

fn run_new(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.new";
    let name = str_param(p, "name").unwrap_or("Plan1").to_string();
    let mut plan = cadcraft_plan::Plan::new(name.clone());
    if let Some(m) = p.get("mmPerPixel").and_then(Value::as_f64).filter(|m| m.is_finite() && *m > 0.0) {
        plan.mm_per_pixel = m;
    }
    if bool_or(p, "metric", true) {
        // The drawing is in millimetres, so a metric drawing's units are the plan's.
        let d = s.doc_mut().map_err(|e| bad(CMD, e.to_string()))?;
        if d.header.str("INSUNITS", "").trim().is_empty() {
            d.header.set_i64("INSUNITS", 4);
        }
    }
    let st = state(s, CMD)?;
    st.plan = Some(plan.clone());
    st.built.clear();
    st.path = None;
    Ok(json!({ "plan": plan_summary(&plan), "command": CMD }))
}

/// IMAGEATTACH: put a raster picture in the drawing as an `IMAGE` entity, so it can be traced
/// over. It reads nothing and recognises nothing: the picture is a reference, exactly as a
/// scanned drawing in AutoCAD is.
fn run_image_attach(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "imageattach";
    let bytes = read_underlay(CMD, p)?;
    let (w, h) = cadcraft_plan::import::image_size(&bytes).map_err(|e| bad(CMD, e))?;
    let path = str_param(p, "path").map(str::to_string).unwrap_or_default();
    let at = super::point_param(p, "at").unwrap_or_else(|| {
        // Centre of the current view, so a picture lands where the user is looking.
        s.state().map(|st| st.view().center).unwrap_or_default()
    });
    let view_width = s.state().map(|st| st.view().height * 1.4).unwrap_or(1000.0);
    let width = p.get("width").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(view_width);
    let height =
        p.get("height").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(width * f64::from(h) / f64::from(w).max(1.0));
    let name = std::path::Path::new(&path).file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or("Image").to_string();
    let img = cadcraft_doc::Image {
        insert: at.to3(0.0),
        // One pixel's vectors, so the picture spans `width` × `height` in drawing units.
        u: cadcraft_geom::Vec3::new(width / f64::from(w), 0.0, 0.0),
        v: cadcraft_geom::Vec3::new(0.0, height / f64::from(h), 0.0),
        size: cadcraft_geom::Vec2::new(f64::from(w), f64::from(h)),
        path: path.clone(),
        name,
        ..cadcraft_doc::Image::default()
    };
    let common = Common { layer: str_param(p, "layer").unwrap_or("0").to_string(), ..s.current_common() };
    let space = s.space();
    let d = s.doc_mut().map_err(|e| bad(CMD, e.to_string()))?;
    let handle = d.add(&space, common, cadcraft_doc::EntityKind::Image(img)).map_err(|e| bad(CMD, e.to_string()))?;
    // The picture is something to trace, not part of the plan: remember it so PLANIMPORT can
    // trace the one that was just placed without the user naming the file again.
    let st = state(s, CMD)?;
    st.last_image = Some(path.clone());
    Ok(json!({
        "handle": handle.hex(),
        "path": path,
        "pixels": [w, h],
        "width": width,
        "height": height,
        "at": [at.x, at.y],
        "hint": "trace it with PLANIMPORT (no path needed: it uses the picture just inserted)",
    }))
}

fn run_import(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.import";
    // No path and no data: trace the picture IMAGEATTACH just put in the drawing. That is the
    // two-step flow the menu offers (Insert Image, then Trace Image).
    let mut borrowed = p.clone();
    if str_param(p, "path").is_none()
        && str_param(p, "data").is_none()
        && let Some(path) = state(s, CMD)?.last_image.clone().filter(|p| !p.is_empty())
        && let Some(o) = borrowed.as_object_mut()
    {
        o.insert("path".into(), json!(path));
    }
    let bytes = read_underlay(CMD, &borrowed)?;
    let foreground = match str_param(p, "foreground").map(str::to_ascii_lowercase).as_deref() {
        Some("dark") => Some(cadcraft_plan::import::Foreground::Dark),
        Some("light") => Some(cadcraft_plan::import::Foreground::Light),
        Some("auto") | None => None,
        Some(other) => return Err(bad(CMD, format!("`foreground` must be dark, light or auto, not `{other}`"))),
    };
    let opts = ImportOptions {
        mm_per_pixel: p.get("mmPerPixel").and_then(Value::as_f64).filter(|m| m.is_finite() && *m > 0.0),
        wall_min: f64_or(p, "wallMin", 80.0),
        wall_max: f64_or(p, "wallMax", 400.0),
        max_wall_len: f64_or(p, "maxWallLen", 0.0),
        foreground,
        solid_walls: bool_or(p, "solidWalls", true),
        min_run_fraction: f64_or(p, "minRunFraction", 0.03).clamp(0.0, 0.5),
    };
    let (mut plan, report) = match cadcraft_plan::import_detailed(&bytes, &opts) {
        Ok(v) => v,
        Err(failure) => {
            // The English sentence is what a script or an agent reads; a machine-readable reason
            // rides along after a marker so the desktop can say the same thing in its language.
            let mut e = bad(CMD, failure.to_string());
            if let crate::EngineError::BadParams { msg, .. } = &mut e {
                let detail = match &failure {
                    cadcraft_plan::import::ImportFailure::NoWalls(n) => json!({
                        "kind": "noWalls",
                        "foreground": match n.foreground {
                            cadcraft_plan::import::Foreground::Dark => "dark",
                            cadcraft_plan::import::Foreground::Light => "light",
                        },
                        "minRun": n.min_run,
                        "strokes": n.strokes,
                        "tooThick": n.too_thick,
                        "tooShort": n.too_short,
                        "unpaired": n.unpaired,
                    }),
                    cadcraft_plan::import::ImportFailure::BadSize { pixels: (w, h), too_big } => {
                        json!({
                            "kind": "badSize",
                            "width": w,
                            "height": h,
                            "tooBig": too_big,
                            "limit": cadcraft_plan::import::MAX_PIXELS,
                        })
                    }
                    cadcraft_plan::import::ImportFailure::Unreadable(_) => json!({ "kind": "unreadable" }),
                };
                msg.push_str(&format!("{}{}", ERROR_DETAIL, detail));
            }
            return Err(e);
        }
    };
    if let Some(n) = str_param(p, "name") {
        plan.name = n.to_string();
    }
    if let Some(path) = str_param(&borrowed, "path") {
        plan.underlay = path.to_string();
    }
    let auto = bool_or(p, "autoSpaces", true);
    let mut spaces = 0usize;
    if auto {
        spaces = cadcraft_plan::detect_spaces(&mut plan, &SpaceOptions::default()).len();
    }
    let st = state(s, CMD)?;
    st.plan = Some(plan.clone());
    st.built.clear();
    Ok(json!({
        "plan": plan_summary(&plan),
        "report": {
            "pixels": [report.pixels.0, report.pixels.1],
            "work": [report.work.0, report.work.1],
            "mmPerPixel": report.mm_per_pixel,
            "guessedScale": report.guessed_scale,
            "strokes": report.strokes,
            "paired": report.paired,
            "axes": report.axes,
            "walls": report.walls,
            "skipped": report.skipped,
            "foreground": match report.foreground {
                cadcraft_plan::import::Foreground::Dark => "dark",
                cadcraft_plan::import::Foreground::Light => "light",
            },
            "minRun": report.min_run,
        },
        "spaces": spaces,
        "hint": if report.guessed_scale {
            "the scale was guessed: call plan.calibrate with a known distance, then rebuild"
        } else {
            "check the draft with plan.view, correct it with plan.edit, then plan.build"
        },
    }))
}

fn run_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.inspect";
    let st = state(s, CMD)?;
    let plan = st.get().map_err(|e| bad(CMD, e))?.clone();
    let detail = bool_or(p, "detail", true);
    let only =
        |k: &str| p.get("objects").and_then(Value::as_array).is_some_and(|a| a.iter().filter_map(Value::as_str).any(|x| x.eq_ignore_ascii_case(k)));
    let want = |k: &str| p.get("objects").is_none() || only(k);
    let mut out = plan_summary(&plan);
    if detail {
        let o = out.as_object_mut().ok_or_else(|| bad(CMD, "internal"))?;
        if want("axes") {
            o.insert(
                "axes".into(),
                Value::Array(
                    plan.axes
                        .iter()
                        .map(|a| {
                            json!({
                                "id": a.id, "label": a.text(), "a": [a.a.x, a.a.y], "b": [a.b.x, a.b.y],
                                "length": round3(a.len()), "angle": round3(a.dir().angle().to_degrees()),
                            })
                        })
                        .collect(),
                ),
            );
        }
        if want("walls") {
            o.insert(
                "walls".into(),
                Value::Array(
                    plan.walls
                        .iter()
                        .map(|w| {
                            let mut v = json!({
                                "id": w.id, "axis": w.axis, "follow": w.follow, "thickness": round3(w.thickness),
                                "justify": format!("{:?}", w.justify).to_ascii_lowercase(), "height": round3(w.height),
                                "length": round3(w.length()),
                                "path": w.path.iter().map(|q| json!([round3(q.x), round3(q.y)])).collect::<Vec<_>>(),
                                "openings": w.openings.iter().map(|o| json!({
                                    "id": o.id, "kind": opening_name(o.kind), "at": round3(o.at), "width": round3(o.width),
                                    "hinge": side_name(o.hinge), "swingSide": side_name(o.swing_side), "swing": round3(o.swing),
                                    "sill": round3(o.sill), "height": round3(o.height),
                                })).collect::<Vec<_>>(),
                                "note": w.note,
                            });
                            if let Some(o) = v.as_object_mut() {
                                o.remove("note");
                                if w.note.trim().is_empty() {
                                    o.remove("follow");
                                }
                            }
                            v
                        })
                        .collect(),
                ),
            );
        }
        if want("spaces") {
            o.insert(
                "spaces".into(),
                Value::Array(
                    plan.spaces
                        .iter()
                        .map(|sp| {
                            json!({
                                "id": sp.id, "name": sp.display_name(), "area": round3(sp.area() / 1_000_000.0),
                                "centroid": [round3(sp.centroid.x), round3(sp.centroid.y)], "seed": [round3(sp.seed.x), round3(sp.seed.y)],
                                "vertices": sp.polygon.len(),
                            })
                        })
                        .collect(),
                ),
            );
        }
        if want("labels") {
            o.insert(
                "labels".into(),
                Value::Array(
                    plan.labels
                        .iter()
                        .map(|l| json!({"id": l.id, "text": l.text, "at": [round3(l.at.x), round3(l.at.y)], "height": round3(l.height)}))
                        .collect(),
                ),
            );
        }
        o.insert("underlay".into(), json!(plan.underlay));
        o.insert("built".into(), json!(st.built.iter().map(|h| h.hex()).collect::<Vec<_>>()));
        o.insert("path".into(), json!(st.path));
    }
    Ok(out)
}

fn run_view(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.view";
    let plan = state(s, CMD)?.get().map_err(|e| bad(CMD, e))?.clone();
    let opts = ViewOptions {
        width: p.get("width").and_then(Value::as_u64).unwrap_or(1600).clamp(16, 8192) as u32,
        height: p.get("height").and_then(Value::as_u64).unwrap_or(1200).clamp(16, 8192) as u32,
        grid: bool_or(p, "grid", true),
        labels: bool_or(p, "labels", true),
        axes: bool_or(p, "axes", true),
        spaces: bool_or(p, "spaces", true),
        margin: 0.02,
    };
    let r = cadcraft_plan::view::render(&plan, &opts).map_err(|e| bad(CMD, e))?;
    if let Some(path) = str_param(p, "path") {
        write_bytes(CMD, path, &r.png)?;
    }
    let mut out = json!({
        "width": r.width, "height": r.height,
        "bounds": [[round3(r.bounds.min.x), round3(r.bounds.min.y)], [round3(r.bounds.max.x), round3(r.bounds.max.y)]],
        "labelsWritten": r.labels_written,
        "bytes": r.png.len(),
    });
    if bool_or(p, "image", true) {
        out["pngBase64"] = json!(crate::cmd::file::base64_encode(&r.png));
    }
    Ok(out)
}

fn run_edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.edit";
    let script = match (p.get("commands"), p.get("commands").and_then(Value::as_str)) {
        (Some(Value::Array(a)), _) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
        (_, Some(t)) => t.to_string(),
        _ => return Err(bad(CMD, "`commands` (a text block or a list of lines) is required")),
    };
    if script.len() > cadcraft_plan::MAX_EDIT_BYTES {
        return Err(bad(CMD, format!("`commands` is larger than {} KiB", cadcraft_plan::MAX_EDIT_BYTES >> 10)));
    }
    let st = state(s, CMD)?;
    let plan = st.get_mut().map_err(|e| bad(CMD, e))?;
    let outcome = cadcraft_plan::apply_edits(plan, &script);
    // Rooms follow the walls: a doorway that moved is a room boundary that moved.
    let mut rooms = 0usize;
    if bool_or(p, "autoSpaces", false) {
        rooms = cadcraft_plan::detect_spaces(plan, &SpaceOptions::default()).len();
    }
    let revision = plan.revision;
    Ok(json!({
        "applied": outcome.applied,
        "rejected": outcome.rejected.iter().map(|r| json!({"line": r.line, "command": r.command, "reason": r.reason})).collect::<Vec<_>>(),
        "created": outcome.created,
        "deleted": outcome.deleted,
        "revision": revision,
        "spaces": rooms,
        "hint": if outcome.rejected.is_empty() { "call plan.view to check the result" } else { "fix the rejected lines and send them again" },
    }))
}

fn run_spaces(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.spaces";
    let st = state(s, CMD)?;
    let plan = st.get_mut().map_err(|e| bad(CMD, e))?;
    let seeds = p.get("seeds").and_then(Value::as_array).map(|a| a.iter().filter_map(super::point_value).collect::<Vec<_>>()).unwrap_or_default();
    let opts = SpaceOptions {
        resolution: f64_or(p, "resolution", 20.0).clamp(2.0, 500.0),
        min_area: f64_or(p, "minArea", 0.5).max(0.0),
        close_pixels: p.get("closePixels").and_then(Value::as_u64).unwrap_or(1).min(64) as u32,
        seeds,
        max_rooms: 200,
    };
    let spaces = cadcraft_plan::detect_spaces(plan, &opts);
    Ok(json!({
        "count": spaces.len(),
        "spaces": spaces.iter().map(|s| json!({
            "id": s.id, "name": s.display_name(), "area": round3(s.area() / 1_000_000.0),
            "centroid": [round3(s.centroid.x), round3(s.centroid.y)],
        })).collect::<Vec<_>>(),
        "hint": "name a room with `S1 name 客厅` in plan.edit, or `plan.build` to draw them",
    }))
}

fn run_build(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.build";
    let replace = bool_or(p, "replace", true);
    let layers: Option<Vec<String>> =
        p.get("layers").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
    let bo = match &layers {
        Some(l) if !l.is_empty() => BuildOptions::with_layers(l),
        _ => BuildOptions::default(),
    };
    let plan = state(s, CMD)?.get().map_err(|e| bad(CMD, e))?.clone();
    let mut generated = Vec::new();
    cadcraft_plan::build(&plan, &bo, &mut generated);
    if generated.len() > cadcraft_plan::MAX_GENERATED {
        return Err(bad(CMD, format!("the plan would draw more than {} objects", cadcraft_plan::MAX_GENERATED)));
    }
    let old: Vec<cadcraft_doc::Handle> = if replace { std::mem::take(&mut state(s, CMD)?.built) } else { Vec::new() };
    let replaced = old.len();
    let mut handles = Vec::with_capacity(generated.len());
    let space = s.space();
    {
        let d = s.doc_mut().map_err(|e| bad(CMD, e.to_string()))?;
        for name in LAYERS {
            d.ensure_layer(name);
        }
        style_layers(d);
        for h in &old {
            d.remove_entity(*h);
        }
        for g in &generated {
            let mut common = Common { layer: g.layer.into(), ..Common::default() };
            if g.layer == cadcraft_plan::build::LAYER_AXIS {
                common.linetype = "CENTER".into();
            }
            let h = d.add(&space, common, g.kind.clone()).map_err(|e| bad(CMD, e.to_string()))?;
            handles.push(h);
        }
    }
    let st = state(s, CMD)?;
    st.built = handles.clone();
    Ok(json!({
        "handles": handles.iter().map(|h| h.hex()).collect::<Vec<_>>(),
        "count": handles.len(),
        "replaced": replaced,
        "walls": plan.walls.len(),
        "openings": plan.walls.iter().map(|w| w.openings.len()).sum::<usize>(),
        "spaces": plan.spaces.len(),
        "layers": LAYERS,
    }))
}

fn run_save(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.save";
    let path = str_param(p, "path").ok_or_else(|| bad(CMD, "`path` is required"))?.to_string();
    let plan = state(s, CMD)?.get().map_err(|e| bad(CMD, e))?.clone();
    let doc = plan.to_document();
    let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| bad(CMD, e.to_string()))?;
    write_bytes(CMD, &path, &bytes)?;
    state(s, CMD)?.path = Some(path.clone());
    Ok(json!({ "path": path, "bytes": bytes.len(), "schema": SCHEMA }))
}

fn run_open(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.open";
    let path = str_param(p, "path").ok_or_else(|| bad(CMD, "`path` is required"))?.to_string();
    let bytes = read_file(CMD, &path)?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| bad(CMD, format!("{path}: {e}")))?;
    let plan = cadcraft_plan::Plan::from_document(&v).map_err(|e| bad(CMD, format!("{path}: {e}")))?;
    let summary = plan_summary(&plan);
    let st = state(s, CMD)?;
    st.plan = Some(plan);
    st.built.clear();
    st.path = Some(path.clone());
    Ok(json!({ "path": path, "plan": summary }))
}

fn run_calibrate(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "plan.calibrate";
    let st = state(s, CMD)?;
    let plan = st.get_mut().map_err(|e| bad(CMD, e))?;
    if let Some(m) = p.get("mmPerPixel").and_then(Value::as_f64) {
        if !(m.is_finite() && m > 0.0) {
            return Err(bad(CMD, "`mmPerPixel` must be positive"));
        }
        let factor = m / plan.mm_per_pixel.max(1e-12);
        scale_plan(plan, factor);
        plan.mm_per_pixel = m;
        plan.touch();
        return Ok(json!({ "mmPerPixel": m, "scaledBy": factor }));
    }
    let a = super::point_req(CMD, p, "p1")?;
    let b = super::point_req(CMD, p, "p2")?;
    let distance = super::f64_req(CMD, p, "distance")?;
    if !distance.is_finite() || distance <= 0.0 {
        return Err(bad(CMD, "`distance` must be positive (millimetres)"));
    }
    let measured = a.dist(b);
    if measured < 1e-6 {
        return Err(bad(CMD, "`p1` and `p2` are the same point"));
    }
    let factor = distance / measured;
    scale_plan(plan, factor);
    plan.mm_per_pixel *= factor;
    plan.touch();
    Ok(json!({ "mmPerPixel": plan.mm_per_pixel, "scaledBy": factor, "distance": distance }))
}

fn run_help(_s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(json!({
        "edit": cadcraft_plan::edit_help(),
        "verbs": ["offset", "move", "copy", "array", "thickness", "justify", "split", "join", "trim", "reverse", "delete"],
        "ids": {"axis": "A1", "wall": "W1", "opening": "O1", "space": "S1", "label": "T1"},
        "chinese": "移动 偏移 延申 修剪 删除 合并 打断 复制 阵列 对齐 墙厚 命名",
        "flow": ["plan.import", "plan.view", "plan.edit", "plan.view", "plan.spaces", "plan.build"],
    }))
}

// ---------------- helpers ----------------

/// Scale every length in the plan by `factor` (used by calibration).
fn scale_plan(plan: &mut cadcraft_plan::Plan, factor: f64) {
    if !(factor.is_finite() && factor > 0.0) {
        return;
    }
    for a in &mut plan.axes {
        a.a = a.a * factor;
        a.b = a.b * factor;
    }
    for w in &mut plan.walls {
        for q in &mut w.path {
            *q = *q * factor;
        }
        w.thickness *= factor;
        w.height *= factor;
        for o in &mut w.openings {
            o.at *= factor;
            o.width *= factor;
            o.sill *= factor;
            o.height *= factor;
        }
    }
    for sp in &mut plan.spaces {
        for q in &mut sp.polygon {
            *q = *q * factor;
        }
        sp.seed = sp.seed * factor;
        sp.centroid = sp.centroid * factor;
    }
    for l in &mut plan.labels {
        l.at = l.at * factor;
        l.height *= factor;
    }
}

fn plan_summary(plan: &cadcraft_plan::Plan) -> Value {
    let bounds = plan.bounds();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    counts.insert("axes", plan.axes.len());
    counts.insert("walls", plan.walls.len());
    counts.insert("openings", plan.walls.iter().map(|w| w.openings.len()).sum());
    counts.insert("spaces", plan.spaces.len());
    counts.insert("labels", plan.labels.len());
    json!({
        "name": plan.name,
        "revision": plan.revision,
        "mmPerPixel": plan.mm_per_pixel,
        "underlay": plan.underlay,
        "counts": counts,
        "bounds": if bounds.is_empty() { Value::Null } else {
            json!([[round3(bounds.min.x), round3(bounds.min.y)], [round3(bounds.max.x), round3(bounds.max.y)]])
        },
    })
}

fn style_layers(d: &mut Drawing) {
    use cadcraft_doc::color::Color;
    let styles: [(&str, Color, Option<&str>); 6] = [
        (cadcraft_plan::build::LAYER_AXIS, Color::Index(1), Some("CENTER")),
        (cadcraft_plan::build::LAYER_WALL, Color::Index(7), None),
        (cadcraft_plan::build::LAYER_DOOR, Color::Index(2), None),
        (cadcraft_plan::build::LAYER_WINDOW, Color::Index(4), None),
        (cadcraft_plan::build::LAYER_SPACE, Color::Index(3), None),
        (cadcraft_plan::build::LAYER_ANNO, Color::Index(8), None),
    ];
    if d.linetype("CENTER").is_none() {
        d.linetypes.push(cadcraft_doc::Linetype::simple("CENTER", "Center ____ _ ____", &[1.2, -0.25, 0.25, -0.25]));
    }
    for (name, color, lt) in styles {
        if let Some(l) = d.layer_mut(name) {
            l.color = color;
            if let Some(lt) = lt {
                l.linetype = lt.to_string();
            }
        }
    }
}

fn opening_name(k: cadcraft_plan::OpeningKind) -> &'static str {
    match k {
        cadcraft_plan::OpeningKind::Door => "door",
        cadcraft_plan::OpeningKind::Window => "window",
        cadcraft_plan::OpeningKind::Opening => "opening",
    }
}

fn side_name(s: cadcraft_plan::Side) -> &'static str {
    match s {
        cadcraft_plan::Side::Left => "left",
        cadcraft_plan::Side::Right => "right",
    }
}

fn round3(v: f64) -> f64 {
    if v.is_finite() { (v * 1000.0).round() / 1000.0 } else { 0.0 }
}

/// The underlay bytes: `path`, or `data` (base64 PNG/JPEG).
fn read_underlay(cmd: &str, p: &Value) -> Result<Vec<u8>> {
    if let Some(path) = str_param(p, "path") {
        return read_file(cmd, path);
    }
    if let Some(data) = str_param(p, "data") {
        let bytes = crate::cmd::file::base64_decode(data).ok_or_else(|| bad(cmd, "`data` is not valid base64"))?;
        if bytes.len() > MAX_UNDERLAY_BYTES {
            return Err(bad(cmd, format!("`data` is larger than {} MiB", MAX_UNDERLAY_BYTES >> 20)));
        }
        return Ok(bytes);
    }
    Err(bad(cmd, "an image `path` or base64 `data` is required"))
}

#[cfg(not(target_arch = "wasm32"))]
fn read_file(cmd: &str, path: &str) -> Result<Vec<u8>> {
    let max = if path.to_ascii_lowercase().ends_with(".cfplan") { MAX_PLAN_BYTES } else { MAX_UNDERLAY_BYTES };
    crate::capped_read::read_capped(std::path::Path::new(path), max).map_err(|e| bad(cmd, format!("{path}: {e}")))
}

#[cfg(target_arch = "wasm32")]
fn read_file(cmd: &str, _path: &str) -> Result<Vec<u8>> {
    Err(bad(cmd, "the browser build has no file system: pass the bytes as `data`"))
}

#[cfg(not(target_arch = "wasm32"))]
fn write_bytes(cmd: &str, path: &str, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = std::path::Path::new(path).parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| bad(cmd, format!("{}: {e}", dir.display())))?;
    }
    crate::atomic_write::write_atomic(std::path::Path::new(path), bytes).map_err(|e| bad(cmd, format!("{path}: {e}")))
}

#[cfg(target_arch = "wasm32")]
fn write_bytes(cmd: &str, path: &str, _bytes: &[u8]) -> Result<()> {
    let _ = path;
    Err(bad(cmd, "the browser build has no file system"))
}

/// The space a plan's entities go into: model space, as a building plan belongs there.
pub fn plan_space() -> Space {
    Space::Model
}

/// What an edit outcome means for a caller that only wants to know whether to retry.
pub fn script_ok(o: &EditOutcome) -> bool {
    o.rejected.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_plan::{Plan, Wall};

    fn session_with_plan() -> Session {
        let mut s = Session::new();
        s.new_drawing(false);
        let mut p = Plan::new("t");
        p.walls.push(Wall::straight("W1", cadcraft_geom::Vec2::ZERO, cadcraft_geom::Vec2::new(6000.0, 0.0), 200.0));
        s.state_mut().expect("a document").plan.plan = Some(p);
        s
    }

    #[test]
    fn new_plan_reports_its_counts() {
        let mut s = Session::new();
        s.new_drawing(false);
        let v = s.execute("plan.new", &json!({"name": "Unit A"})).expect("plan.new");
        assert_eq!(v["plan"]["name"], "Unit A");
        assert_eq!(v["plan"]["counts"]["walls"], 0);
    }

    #[test]
    fn inspect_lists_walls_with_their_openings() {
        let mut s = session_with_plan();
        s.execute("plan.edit", &json!({"commands": "O1 add W1 door 3000 900"})).expect("edit");
        let v = s.execute("plan.inspect", &json!({})).expect("inspect");
        let w = &v["walls"][0];
        assert_eq!(w["id"], "W1");
        assert_eq!(w["openings"][0]["kind"], "door");
        assert_eq!(v["counts"]["openings"], 1);
    }

    #[test]
    fn an_edit_reports_rejected_lines() {
        let mut s = session_with_plan();
        let v = s.execute("plan.edit", &json!({"commands": "W9 thickness 300"})).expect("edit");
        assert_eq!(v["rejected"][0]["line"], 1);
        assert_eq!(v["applied"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn a_drawing_without_a_plan_says_so() {
        let mut s = Session::new();
        s.new_drawing(false);
        let e = s.execute("plan.inspect", &json!({})).expect_err("no plan");
        assert!(e.to_string().contains("plan.new"), "{e}");
    }

    #[test]
    fn build_writes_into_the_plan_layers_and_a_rebuild_replaces_them() {
        let mut s = session_with_plan();
        s.execute("plan.spaces", &json!({})).ok();
        let v = s.execute("plan.build", &json!({})).expect("build");
        let n = v["count"].as_u64().expect("a count");
        assert!(n > 0);
        let layers: Vec<String> = s.doc().expect("doc").layers.iter().map(|l| l.name.clone()).collect();
        for l in LAYERS {
            assert!(layers.iter().any(|x| x == l), "{l} is missing");
        }
        let v2 = s.execute("plan.build", &json!({})).expect("rebuild");
        assert_eq!(v2["replaced"].as_u64(), Some(n));
    }

    #[test]
    fn calibrating_scales_every_length() {
        let mut s = session_with_plan();
        s.execute("plan.calibrate", &json!({"p1": [0, 0], "p2": [6000, 0], "distance": 12000})).expect("calibrate");
        let v = s.execute("plan.inspect", &json!({})).expect("inspect");
        assert!((v["walls"][0]["thickness"].as_f64().unwrap_or(0.0) - 400.0).abs() < 1e-6);
    }

    #[test]
    fn the_help_lists_the_flow() {
        let mut s = Session::new();
        let v = s.execute("plan.help", &json!({})).expect("help");
        assert!(v["edit"].as_str().is_some_and(|t| t.contains("offset")));
        assert_eq!(v["flow"].as_array().map(Vec::len), Some(6));
    }
}
