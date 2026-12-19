//! DIST: two-point reports and multi-segment paths, including viewport picks.
use super::arcs;
use super::measure::{fmt_a, fmt_d, length_input, length_prompt};
use super::point::{point3_req, z_at};
use crate::cmd::{bad, helpers};
use crate::snap::ViewportPoint;
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::EntityKind;
use cadcraft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

/// The angle of `d` up from the XY plane.
fn angle_from_xy(d: Vec3) -> f64 {
    d.z.atan2(d.xy().len())
}

/// The delta from `a` to `b` along the axes of the current UCS (the World UCS while that is
/// tilted): what DIST's report shows.
fn dist_delta(s: &Session, a: Vec3, b: Vec3) -> Vec3 {
    let u = s.input_ucs();
    // The difference turned onto the axes: converting each point first would subtract a far
    // origin and round a short distance away.
    let d = b - a;
    Vec3::new(d.dot(u.x), d.dot(u.y), d.dot(u.z()))
}

/// DIST's report: the distance, the angles and the deltas `d`, measured in the current UCS.
fn dist_text(s: &Session, dist: f64, d: Vec3) -> String {
    format!(
        "Distance = {},  Angle in XY Plane = {},  Angle from XY Plane = {}\nDelta X = {},  Delta Y = {},   Delta Z = {}",
        fmt_d(s, dist),
        fmt_a(s, d.xy().angle()),
        fmt_a(s, angle_from_xy(d)),
        fmt_d(s, d.x),
        fmt_d(s, d.y),
        fmt_d(s, d.z)
    )
}

pub(super) fn run_dist(s: &mut Session, p: &Value) -> Result<Value> {
    let a = point3_req(s, "dist", p, "p1")?;
    let b = point3_req(s, "dist", p, "p2")?;
    let d = b - a;
    let distance = d.len();
    if !distance.is_finite() {
        return Err(bad("dist", "the distance is too large"));
    }
    s.distance = distance;
    s.last_point = a.xy();
    // Top level: the world values, as ID's x, y, z are; `ucs` has what the message shows.
    let du = dist_delta(s, a, b);
    Ok(json!({
        "distance": distance,
        "angle": d.xy().angle().to_degrees(),
        "angleFromXY": angle_from_xy(d).to_degrees(),
        "dx": d.x,
        "dy": d.y,
        "dz": d.z,
        "ucs": {
            "angle": du.xy().angle().to_degrees(),
            "angleFromXY": angle_from_xy(du).to_degrees(),
            "dx": du.x,
            "dy": du.y,
            "dz": du.z,
        },
        "message": dist_text(s, distance, du),
    }))
}

#[derive(Default)]
pub(in crate::cmd) struct DistM {
    first: Option<Vec2>,
    first_source: Option<ViewportPoint>,
    /// Multiple points: the points so far, the first included.
    multi: Option<Vec<Vec2>>,
    sources: Vec<Option<ViewportPoint>>,
    /// Asking for the length of a segment (the Length option).
    length: bool,
    /// The bulge of the segment that starts at each point (the Arc option).
    bulges: Vec<f64>,
    arcs: arcs::Arcs,
}

/// Total length of the segments through `pts`, each with its bulge in `bulges`.
fn path_len(pts: &[Vec2], bulges: &[f64]) -> f64 {
    if arcs::has_arcs(bulges) {
        return arcs::polyline(pts, bulges, false).len();
    }
    pts.windows(2)
        .map(|w| match w {
            [a, b] => a.dist(*b),
            _ => 0.0,
        })
        .sum()
}

/// Where the paper point `p`, computed near `last` (an arc option's end point), lies in the model
/// space of the viewport `last` was picked through (the last of `sources`).
fn follow_source(sources: &[Option<ViewportPoint>], last: Vec2, p: Vec2) -> Option<ViewportPoint> {
    let source = sources.last().copied().flatten()?;
    let point = source.point + (p - last) / source.scale;
    (source.scale.abs() > 1e-12 && point.is_finite()).then_some(ViewportPoint { point, ..source })
}

/// Model units apply only when every point was snapped through one and the same viewport.
fn model_points(sources: &[Option<ViewportPoint>]) -> Option<Vec<Vec2>> {
    let viewport = sources.first().copied().flatten()?.viewport;
    sources.iter().map(|s| s.filter(|s| s.viewport == viewport).map(|s| s.point)).collect()
}

/// A running total uses model units only while the whole path belongs to one viewport.
fn echo_path(s: &mut Session, pts: &[Vec2], bulges: &[f64], sources: &[Option<ViewportPoint>]) {
    let model = model_points(sources);
    let length = path_len(model.as_deref().unwrap_or(pts), bulges);
    s.echo(format!("Distance = {}", fmt_d(s, length)));
}

impl Interactive for DistM {
    fn name(&self) -> &'static str {
        "DIST"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        if self.length {
            return length_prompt();
        }
        if let Some(p) = self.multi.as_deref().and_then(|pts| self.arcs.prompt(s, pts, &self.bulges, "")) {
            return p;
        }
        match (&self.multi, self.first) {
            (Some(pts), _) if pts.len() < 2 => {
                Prompt::new("Specify second point", Accept::POINT).kw(&["Arc", "Length", "Undo"]).base_opt(pts.last().copied())
            }
            (Some(pts), _) => Prompt::new("Specify next point", Accept::POINT)
                .kw(&["Arc", "Length", "Undo", "Total"])
                .default("Total")
                .base_opt(pts.last().copied()),
            (None, None) => Prompt::new("Specify first point", Accept::POINT),
            (None, Some(a)) => Prompt::new("Specify second point", Accept::POINT).kw(&["Multiple points"]).base(a),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Some(pts) = &mut self.multi {
            if self.length {
                let model = model_points(&self.sources);
                if let Some(p) = length_input(model.as_deref().unwrap_or(pts), &self.bulges, i)? {
                    let source = model.as_ref().and_then(|_| self.sources.last().copied().flatten());
                    let paper = match (source, pts.last()) {
                        (Some(source), Some(last)) => *last + (p - source.point) * source.scale,
                        _ => p,
                    };
                    if !paper.is_finite() {
                        return Err(bad("dist", "the next point is too large"));
                    }
                    arcs::push(pts, &mut self.bulges, paper, 0.0);
                    self.sources.push(source.map(|source| ViewportPoint { point: p, ..source }));
                    echo_path(s, pts, &self.bulges, &self.sources);
                }
                self.length = false;
                return Ok(Step::Continue);
            }
            if self.arcs.asking() {
                let last = pts.last().copied();
                // A picked end point keeps its own viewport; an end computed from the answers follows the
                // last point's. In model units, a typed radius or chord length is in model units too.
                let picked_end = match i {
                    Input::Point(p) if self.arcs.asks_end_point() => Some(p),
                    _ => None,
                };
                let i = match model_points(&self.sources).and(self.sources.last().copied().flatten()) {
                    Some(source) => self.arcs.scale_typed_size(i, source.scale),
                    None => i,
                };
                if self.arcs.answer(s, i, pts, &mut self.bulges)? {
                    // The arc can end off the picked point (CEnter projects it onto the circle).
                    let source = match (picked_end, last, pts.last()) {
                        (Some(p), _, Some(end)) => follow_source(&[s.picked_viewport], p, *end),
                        (None, Some(last), Some(end)) => follow_source(&self.sources, last, *end),
                        _ => None,
                    };
                    self.sources.push(source);
                    echo_path(s, pts, &self.bulges, &self.sources);
                }
                return Ok(Step::Continue);
            }
            match i {
                Input::Point(p) => {
                    self.arcs.point(pts, &mut self.bulges, p)?;
                    self.sources.push(s.picked_viewport);
                    echo_path(s, pts, &self.bulges, &self.sources);
                }
                Input::Keyword(k) if k == "Undo" && pts.len() > 1 => {
                    self.arcs.undo(pts, &mut self.bulges);
                    self.sources.pop();
                }
                Input::Keyword(k) if k == "Length" => self.length = true,
                Input::Keyword(k) if k == "Total" => return self.total(s, false),
                Input::Keyword(k) if k == "CLose" && self.arcs.on => {
                    self.arcs.close(pts, &mut self.bulges)?;
                    return self.total(s, true);
                }
                Input::Keyword(k) if !self.arcs.keyword(&k, pts) => {
                    s.echo(format!("{k}: not available yet"));
                }
                Input::Enter => return self.total(s, false),
                _ => {}
            }
            return Ok(Step::Continue);
        }
        match (self.first, i) {
            (None, Input::Point(p)) => {
                self.first = Some(p);
                self.first_source = s.picked_viewport;
                Ok(Step::Continue)
            }
            (Some(first), Input::Point(b)) => {
                let (a, b) = match (self.first_source, s.picked_viewport) {
                    (Some(first), Some(second)) if first.viewport == second.viewport => (first.point, second.point),
                    _ => (first, b),
                };
                let (za, zb) = if self.first_source.is_some() || s.picked_viewport.is_some() { (0.0, 0.0) } else { (z_at(s, a), z_at(s, b)) };
                let (a, b) = (Vec3::new(a.x, a.y, za), Vec3::new(b.x, b.y, zb));
                let distance = (b - a).len();
                if !distance.is_finite() {
                    // The first point stays LASTPOINT, as after a measurement.
                    s.last_point = first;
                    return Err(bad("dist", "the distance is too large"));
                }
                let t = dist_text(s, distance, dist_delta(s, a, b));
                for l in t.lines() {
                    s.echo(l.to_string());
                }
                if s.person_input() {
                    s.distance_readout = Some(t);
                }
                // As in AutoCAD, the second point doesn't become LASTPOINT: the first stays.
                s.distance = distance;
                s.last_point = first;
                Ok(Step::Done)
            }
            (Some(a), Input::Keyword(k)) if k == "Multiple points" => {
                self.multi = Some(vec![a]);
                self.sources = vec![self.first_source];
                Ok(Step::Continue)
            }
            (_, Input::Enter) => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<EntityKind> {
        match &self.multi {
            Some(pts) => self.arcs.preview(pts, &self.bulges, c, false),
            None => self.first.map(|a| vec![helpers::line(a, c)]).unwrap_or_default(),
        }
    }
}

impl DistM {
    /// Report the total distance and end; `closed` adds the closing segment (CLose).
    fn total(&self, s: &mut Session, closed: bool) -> Result<Step> {
        let model = model_points(&self.sources);
        let d = model
            .as_deref()
            .or(self.multi.as_deref())
            .map_or(0.0, |pts| if closed { arcs::polyline(pts, &self.bulges, true).len() } else { path_len(pts, &self.bulges) });
        if !d.is_finite() {
            return Err(bad("dist", "the distance is too large"));
        }
        s.echo(format!("Distance = {}", fmt_d(s, d)));
        s.distance = d;
        Ok(Step::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::{Input, Session, Vec2};

    #[test]
    fn two_point_readout_follows_history_until_cancel_or_next_command() {
        let mut s = Session::new();
        for next in ["", "dist", "line"] {
            s.start("di").unwrap();
            s.input(Input::Point(Vec2::ZERO)).unwrap();
            let mark = s.log_mark();
            s.input(Input::Point(Vec2::new(3., 4.))).unwrap();
            assert_eq!(s.distance_readout.as_ref().unwrap(), &s.log_since(mark).join("\n"));
            assert_eq!(s.distance, 5.);
            if next.is_empty() {
                s.cancel();
            } else {
                s.start(next).unwrap();
            }
            assert!(s.distance_readout.is_none());
            s.cancel();
        }
    }
}
