//! AREA and MEASUREGEOM volume share object measurement and the interactive boundary.
use super::arcs;
use super::measure::{fmt_d, fmt_volume, length_input, length_prompt};
use crate::cmd::{bad, f64_req, points_param, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::{EntityKind, Handle};
use cadcraft_geom::{Polyline, Vec2};
use serde_json::{Value, json};
use std::collections::VecDeque;

pub(super) fn area_of(pts: &[Vec2]) -> (f64, f64) {
    let a = cadcraft_geom::shoelace(pts).abs();
    let n = pts.len();
    let per: f64 = (0..n).filter_map(|i| Some(pts.get(i)?.dist(*pts.get((i + 1) % n)?))).sum();
    (a, per)
}

/// `points` as given, `None` when it is absent; a `points` that is not a list of points is an
/// error, never a fall back to the selection.
fn given_points(p: &Value, cmd: &str) -> Result<Option<Vec<Vec2>>> {
    match p.get("points") {
        None | Some(Value::Null) => Ok(None),
        Some(_) => points_param(p, "points").map(Some).ok_or_else(|| bad(cmd, "`points` must be a list of [x, y] points")),
    }
}

fn selected_area(s: &Session, p: &Value, cmd: &str) -> Result<(f64, f64)> {
    let h = targets(s, p)?.first().copied().ok_or_else(|| bad(cmd, "`points` or `handle` is required"))?;
    object_area(s, h)
}

pub(super) fn run_area(s: &mut Session, p: &Value) -> Result<Value> {
    let (a, per) = if let Some(pts) = given_points(p, "area")? { area_of(&pts) } else { selected_area(s, p, "area")? };
    if let Some(what) = too_large(a, per) {
        return Err(bad("area", format!("the {what} is too large")));
    }
    s.area = a;
    s.perimeter = per;
    Ok(json!({ "area": a, "perimeter": per, "message": area_text(s, a, per) }))
}

fn area_text(s: &Session, a: f64, per: f64) -> String {
    format!("Area = {}, Perimeter = {}", fmt_area(s, a), fmt_d(s, per))
}

/// MEASUREGEOM's Volume option: the area of a polygon of three or more points, or of a 2D object
/// as AREA measures it (an open polyline as if closed), times the absolute value of a height.
pub(in crate::cmd) fn run_volume(s: &mut Session, p: &Value) -> Result<Value> {
    let a = if let Some(pts) = given_points(p, "volume.measure")? {
        if pts.len() < 3 {
            return Err(bad("volume.measure", "`points` needs 3 or more [x,y] points"));
        }
        area_of(&pts).0
    } else {
        selected_area(s, p, "volume.measure")?.0
    };
    let height = f64_req("volume.measure", p, "height")?;
    let v = a * height.abs();
    if !v.is_finite() {
        return Err(bad("volume.measure", "the volume is too large"));
    }
    Ok(json!({ "volume": v, "area": a, "height": height, "message": volume_text(s, v) }))
}

fn volume_text(s: &Session, v: f64) -> String {
    format!("Volume = {}", fmt_volume(s, v))
}

/// "area" or "perimeter" when that value is past f64's range, `None` when both can be reported.
fn too_large(a: f64, per: f64) -> Option<&'static str> {
    if !a.is_finite() {
        Some("area")
    } else if !per.is_finite() {
        Some("perimeter")
    } else {
        None
    }
}

/// Area and perimeter of a closed object (AREA's Object option).
pub(super) fn object_area(s: &Session, h: Handle) -> Result<(f64, f64)> {
    let d = s.doc()?;
    let e = d.entity(h).ok_or_else(|| bad("area", "no such object"))?;
    Ok(match &e.kind {
        EntityKind::Circle(c) => (c.radius * c.radius * cadcraft_geom::PI, c.radius * cadcraft_geom::TAU),
        EntityKind::LwPolyline(pl) => {
            // An open polyline is measured as if closed for the area, but its perimeter is its own length (AutoCAD's AREA help).
            let mut g = Polyline { vertices: pl.vertices.clone(), closed: pl.closed };
            let perimeter = g.len();
            g.closed = true;
            (g.area().abs(), perimeter)
        }
        EntityKind::Ellipse(el) => {
            let arc = cadcraft_geom::Ellipse { center: el.center.xy(), major: el.major.xy(), ratio: el.ratio, start: el.start, end: el.end };
            if !arc.is_full() {
                return Err(bad("area", "object has no area"));
            }
            let a = el.major.xy().len();
            let b = a * el.ratio;
            // The perimeter integrated around the ellipse, not a closed-form estimate (those
            // fall short as the ellipse flattens: 0.3% on a 100:1 one).
            (cadcraft_geom::PI * a * b, arc.arc_length_from(0.0, cadcraft_geom::TAU))
        }
        EntityKind::Hatch(hh) => hatch_area(hh, usize::MAX).ok_or_else(|| bad("area", "object has no area"))?,
        EntityKind::Region(r) => (r.area(), r.perimeter()),
        // Like an open polyline: the area closed by the chord, the perimeter its own length.
        EntityKind::Spline(sp) if sp.is_valid() => {
            let b = sp.bounds();
            let pts = sp.tessellate_spans((b.min.dist(b.max) * 1e-7).max(1e-12));
            // A length past f64's range is too large to report, as a polyline's is, not 0.
            (cadcraft_geom::shoelace(&pts).abs(), sp.checked_length().unwrap_or(f64::INFINITY))
        }
        _ => return Err(bad("area", "object has no area")),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AreaMode {
    /// Measure one area and end.
    #[default]
    Single,
    /// Add each measured area to the running total.
    Add,
    /// Subtract each measured area from the running total.
    Subtract,
}

#[derive(Default)]
pub(in crate::cmd) struct AreaM {
    pts: Vec<Vec2>,
    mode: AreaMode,
    total: f64,
    /// Selecting objects (the Object option).
    object: bool,
    /// Asking for the length of a segment (the Length option).
    length: bool,
    /// Measuring volumes (MEASUREGEOM's Volume option): each area is multiplied by the absolute value of a height.
    volume: bool,
    /// Areas measured in volume mode that still wait for their height, oldest first.
    pending: VecDeque<f64>,
    /// The first point of a height given by two points.
    height_from: Option<Vec2>,
    /// The bulge of the segment that starts at each point (the Arc option).
    bulges: Vec<f64>,
    arcs: arcs::Arcs,
}

impl AreaM {
    /// MEASUREGEOM's Volume option: AREA's prompts, then a height for each area.
    pub(in crate::cmd) fn volume() -> Self {
        AreaM { volume: true, ..AreaM::default() }
    }
    fn mode_prefix(&self) -> &'static str {
        match self.mode {
            AreaMode::Single => "",
            AreaMode::Add => "(ADD mode) ",
            AreaMode::Subtract => "(SUBTRACT mode) ",
        }
    }
    /// The Add and Subtract keywords: "Add area" and "Subtract area", or "Add volume" and
    /// "Subtract volume".
    fn mode_keywords(&self) -> (&'static str, &'static str) {
        if self.volume { ("Add volume", "Subtract volume") } else { ("Add area", "Subtract area") }
    }
    /// The running total with `v` added or subtracted; in single mode, the total as it is.
    fn total_with(&self, v: f64) -> f64 {
        match self.mode {
            AreaMode::Single => self.total,
            AreaMode::Add => self.total + v,
            AreaMode::Subtract => self.total - v,
        }
    }
    /// Input while a height is pending: typed, or given by two points (their distance).
    fn height_input(&mut self, s: &mut Session, i: Input) -> Step {
        match (i, self.height_from) {
            (Input::Point(p), None) => self.height_from = Some(p),
            (Input::Point(p), Some(from)) => {
                self.height_from = None;
                return self.height(s, p.dist(from));
            }
            (Input::Text(t), None) => match crate::units::parse_distance(&t).filter(|v| v.is_finite()) {
                Some(h) => return self.height(s, h),
                None => s.echo("Requires a distance."),
            },
            (Input::Enter, None) => s.echo("Requires a height."),
            (Input::Enter, Some(_)) => s.echo("Requires a second point."),
            (Input::Text(_), Some(_)) => s.echo("Requires a point."),
            _ => {}
        }
        Step::Continue
    }

    /// Input while the objects to measure are picked.
    fn object_input(&mut self, s: &mut Session, i: Input) -> Step {
        match i {
            Input::Pick(hs) => {
                for h in hs {
                    match object_area(s, h) {
                        Ok((a, per)) => {
                            if self.measured(s, a, per) == Step::Done {
                                return Step::Done;
                            }
                            // A single volume takes the first object with an area.
                            if self.volume && self.mode == AreaMode::Single {
                                break;
                            }
                        }
                        Err(_) => s.echo("The selected object has no area."),
                    }
                }
            }
            Input::Enter => {
                self.object = false;
                if self.mode == AreaMode::Single {
                    return Step::Done;
                }
            }
            Input::Text(_) | Input::Keyword(_) => s.echo("*Invalid selection*"),
            _ => {}
        }
        Step::Continue
    }

    /// Measure the oldest pending area's volume with height `h`.
    fn height(&mut self, s: &mut Session, h: f64) -> Step {
        match self.pending.front().map(|a| a * h.abs()) {
            Some(v) if v.is_finite() && self.total_with(v).is_finite() => {
                self.pending.pop_front();
                self.volume_measured(s, v)
            }
            _ => {
                s.echo("The volume is too large.");
                Step::Continue
            }
        }
    }
    /// Report a volume (and the running total in add/subtract mode); ends the command in single mode.
    fn volume_measured(&mut self, s: &mut Session, v: f64) -> Step {
        s.echo(volume_text(s, v));
        if self.mode == AreaMode::Single {
            return Step::Done;
        }
        self.total = self.total_with(v);
        s.echo(format!("Total volume = {}", fmt_volume(s, self.total)));
        Step::Continue
    }
    /// Report an area (and the running total in add/subtract mode); ends the command in single mode.
    /// In volume mode the area waits for its height instead.
    /// An area, perimeter or total past f64's range is not reported or added to the total.
    fn measured(&mut self, s: &mut Session, a: f64, per: f64) -> Step {
        if self.volume {
            if !a.is_finite() {
                s.echo("The area is too large.");
                return if self.mode == AreaMode::Single { Step::Done } else { Step::Continue };
            }
            self.pending.push_back(a);
            return Step::Continue;
        }
        let total = self.total_with(a);
        if let Some(what) = too_large(a, per).or_else(|| (!total.is_finite()).then_some("total area")) {
            s.echo(format!("The {what} is too large."));
            return if self.mode == AreaMode::Single { Step::Done } else { Step::Continue };
        }
        s.echo(area_text(s, a, per));
        // AREA: this area, or in Add and Subtract mode the running total; PERIMETER: this area's.
        s.perimeter = per;
        if self.mode == AreaMode::Single {
            s.area = a;
            return Step::Done;
        }
        self.total = total;
        s.area = total;
        s.echo(format!("Total area = {}", fmt_area(s, self.total)));
        Step::Continue
    }
    /// Close the boundary picked so far (Enter or Total at the next-point prompt).
    /// An arc segment (the Arc option) can close an area of two points.
    fn close(&mut self, s: &mut Session) -> Step {
        let pts = std::mem::take(&mut self.pts);
        let bulges = std::mem::take(&mut self.bulges);
        self.arcs = arcs::Arcs::default();
        let curved = arcs::has_arcs(&bulges);
        if pts.len() < if curved { 2 } else { 3 } {
            return if self.mode == AreaMode::Single { Step::Done } else { Step::Continue };
        }
        let (a, per) = if curved {
            let g = arcs::polyline(&pts, &bulges, true);
            (g.area().abs(), g.len())
        } else {
            area_of(&pts)
        };
        self.measured(s, a, per)
    }
}

impl Interactive for AreaM {
    fn name(&self) -> &'static str {
        if self.volume { "MEASUREGEOM" } else { "AREA" }
    }
    fn prompt(&self, s: &Session) -> Prompt {
        if !self.pending.is_empty() {
            return match self.height_from {
                Some(p) => Prompt::new("Specify second point", Accept::POINT).base(p),
                None => Prompt::new(format!("{}Specify height", self.mode_prefix()), Accept::POINT_OR_NUMBER),
            };
        }
        if self.object {
            return Prompt::new(format!("{}Select objects", self.mode_prefix()), Accept::SELECT);
        }
        if self.length {
            return length_prompt();
        }
        if let Some(p) = self.arcs.prompt(s, &self.pts, &self.bulges, self.mode_prefix()) {
            return p;
        }
        let next = format!("{}Specify next point", self.mode_prefix());
        let (add, subtract) = self.mode_keywords();
        match (self.pts.len(), self.mode) {
            (0, AreaMode::Single) => Prompt::new("Specify first corner point", Accept::POINT).kw(&["Object", add, subtract]).default("Object"),
            (0, AreaMode::Add) => Prompt::new("Specify first corner point", Accept::POINT).kw(&["Object", subtract]),
            (0, AreaMode::Subtract) => Prompt::new("Specify first corner point", Accept::POINT).kw(&["Object", add]),
            (1, _) => Prompt::new(next, Accept::POINT).kw(&["Arc", "Length", "Undo"]).base_opt(self.pts.last().copied()),
            _ => Prompt::new(next, Accept::POINT).kw(&["Arc", "Length", "Undo", "Total"]).default("Total").base_opt(self.pts.last().copied()),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if !self.pending.is_empty() {
            return Ok(self.height_input(s, i));
        }
        if self.object {
            return Ok(self.object_input(s, i));
        }
        if self.length {
            if let Some(p) = length_input(&self.pts, &self.bulges, i, 1.0)? {
                arcs::push(&mut self.pts, &mut self.bulges, p, 0.0);
            }
            self.length = false;
            return Ok(Step::Continue);
        }
        if self.arcs.asking() {
            self.arcs.answer(s, i, &mut self.pts, &mut self.bulges)?;
            return Ok(Step::Continue);
        }
        match i {
            Input::Point(p) => self.arcs.point(&mut self.pts, &mut self.bulges, p)?,
            Input::Keyword(k) => match k.as_str() {
                "Object" => self.object = true,
                "Add area" | "Add volume" => self.mode = AreaMode::Add,
                "Subtract area" | "Subtract volume" => self.mode = AreaMode::Subtract,
                "Undo" => self.arcs.undo(&mut self.pts, &mut self.bulges),
                "Length" => self.length = true,
                "Total" => return Ok(self.close(s)),
                "CLose" if self.arcs.on => {
                    self.arcs.close(&self.pts, &mut self.bulges)?;
                    return Ok(self.close(s));
                }
                k => {
                    if !self.arcs.keyword(k, &self.pts) {
                        s.echo(format!("{k}: not available yet"));
                    }
                }
            },
            Input::Enter if self.pts.is_empty() => match self.mode {
                // Enter takes the default, Object; in add/subtract mode it ends the command.
                AreaMode::Single => self.object = true,
                AreaMode::Add | AreaMode::Subtract => return Ok(Step::Done),
            },
            Input::Enter => return Ok(self.close(s)),
            _ => {}
        }
        Ok(Step::Continue)
    }
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<EntityKind> {
        if self.pts.is_empty() || self.object || self.length {
            return Vec::new();
        }
        self.arcs.preview(&self.pts, &self.bulges, c, true)
    }
}

pub fn hatch_area(h: &cadcraft_doc::Hatch, max_work: usize) -> Option<(f64, f64)> {
    // Odd parity, as drawn: a loop nested inside an odd number of other loops is an unfilled
    // island. The loops the fill keeps (a repeated loop once; an outer loop and an island
    // that are the same boundary cancel), each measured exactly with its arcs.
    let kept = cadcraft_render::hatch_fill_loop_indices(h, 1e-3);
    let vertices: usize = kept.iter().map(|(_, l)| l.len()).sum();
    if kept.len().saturating_mul(vertices) > max_work {
        return None;
    }
    let geoms: Vec<Polyline> =
        kept.iter().filter_map(|(i, _)| h.loops.get(*i)).map(|l| Polyline { vertices: l.vertices.clone(), closed: true }).collect();
    let polys: Vec<Vec<Vec2>> = kept.into_iter().map(|(_, p)| p).collect();
    // Nested as the fill nests them: loops may share an edge.
    let depths = cadcraft_render::hatch_nesting_depths(&polys.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let nested = |areas: &[f64]| -> f64 { areas.iter().zip(&depths).map(|(a, depth)| if depth % 2 == 0 { *a } else { -a }).sum() };
    let by_nesting = nested(&geoms.iter().map(|g| g.area().abs()).collect::<Vec<_>>());
    let perimeter = geoms.iter().map(Polyline::len).sum();
    // That is the area unless loops cross each other or themselves. Then what they cut each other
    // into is measured, or how much crossing changes the area of the flattened loops when they are
    // too many or too fine for that.
    let filled = cadcraft_geom::bool2d::even_odd_area(&geoms).ok().or_else(|| {
        let flat = cadcraft_render::flat_fill(&geoms)?;
        let change = flat.filled - nested(&flat.loops);
        (change.abs() > flat.slack).then_some(by_nesting + change)
    });
    // A difference this small is rounding.
    let area = filled.filter(|a| (a - by_nesting).abs() > a.abs() * 1e-9).unwrap_or(by_nesting);
    Some((area, perimeter))
}

use super::measure::fmt_area;
