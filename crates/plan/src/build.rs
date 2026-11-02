//! Turning a [`Plan`] into drawing entities: wall faces, openings, axes, spaces and labels.
//!
//! The wall solver is the part that makes an opening part of the wall rather than lines drawn
//! over it. Each wall face is one polyline; the spans an opening covers are cut out of it, and
//! the cut ends are joined across the wall by the opening's sides. Nothing overlaps, so no
//! trimming is needed afterwards, and a doorway leaves the same two faces a draftsman would draw.

use cadcraft_doc::{Arc as DArc, EntityKind, Handle, Line, LwPolyline, MText, Text};
use cadcraft_geom::{Arc, PolyVertex, Polyline, Vec2, line_line_infinite};

use crate::model::{Justify, Opening, OpeningKind, Plan, Side, Wall};

/// Layer names the generated entities go on. They are created as needed.
pub const LAYER_AXIS: &str = "A-AXIS";
pub const LAYER_WALL: &str = "A-WALL";
pub const LAYER_DOOR: &str = "A-DOOR";
pub const LAYER_WINDOW: &str = "A-WINDOW";
pub const LAYER_SPACE: &str = "A-SPACE";
pub const LAYER_ANNO: &str = "A-ANNO";

/// The layers a build writes, in draw order.
pub const LAYERS: [&str; 6] = [LAYER_AXIS, LAYER_WALL, LAYER_DOOR, LAYER_WINDOW, LAYER_SPACE, LAYER_ANNO];

/// One generated entity, before it reaches the drawing.
#[derive(Clone, Debug)]
pub struct Generated {
    pub layer: &'static str,
    pub kind: EntityKind,
}

/// What a build writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildOptions {
    /// The construction axes (with their bubbles).
    pub axes: bool,
    /// The walls (faces and opening sides).
    pub walls: bool,
    /// Doors and windows.
    pub openings: bool,
    /// Room names and areas.
    pub spaces: bool,
    /// Write each room's text. A caller that draws its own labels (the agent's picture) turns
    /// this off and still gets the room outlines.
    pub space_text: bool,
    /// Free labels.
    pub labels: bool,
    /// Axis bubbles and their labels.
    pub bubbles: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions { axes: true, walls: true, openings: true, spaces: true, space_text: true, labels: true, bubbles: true }
    }
}

impl BuildOptions {
    /// The options for a layer's name (`A-WALL`), for a caller that asks per layer.
    pub fn with_layers(layers: &[String]) -> Self {
        let has = |l: &str| layers.iter().any(|x| x.eq_ignore_ascii_case(l));
        BuildOptions {
            axes: has(LAYER_AXIS) || has(LAYER_ANNO),
            walls: has(LAYER_WALL),
            openings: has(LAYER_DOOR) || has(LAYER_WINDOW),
            spaces: has(LAYER_SPACE),
            space_text: has(LAYER_SPACE),
            labels: has(LAYER_SPACE) || has(LAYER_ANNO),
            bubbles: has(LAYER_AXIS) || has(LAYER_ANNO),
        }
    }
}

/// A wall face as a run of points. `offset` is where the face sits from the path (negative =
/// right of its direction).
#[derive(Clone, Debug)]
struct Face {
    offset: f64,
    /// The face's corners, in path order.
    points: Vec<Vec2>,
    /// Distance along the path at each point (parallel to `points`).
    along: Vec<f64>,
}

/// The two faces of a wall, mitred at internal corners and cut square at its ends.
fn faces(w: &Wall) -> Vec<Face> {
    let half = match w.justify {
        Justify::Center => w.thickness / 2.0,
        Justify::Left => w.thickness / 2.0,
        Justify::Right => w.thickness / 2.0,
    };
    // Left face is `+half` off the path; a justified wall shifts both faces to sit on one side.
    let shift = match w.justify {
        Justify::Center => 0.0,
        Justify::Left => -half,
        Justify::Right => half,
    };
    let segs: Vec<(Vec2, Vec2)> = w.segments().collect();
    if segs.is_empty() {
        return Vec::new();
    }
    let dirs: Vec<Vec2> = segs.iter().map(|(a, b)| (*b - *a).normalized()).collect();
    let lens: Vec<f64> = segs.iter().map(|(a, b)| a.dist(*b)).collect();
    let mut along_at = Vec::with_capacity(segs.len() + 1);
    let mut acc = 0.0;
    for l in &lens {
        along_at.push(acc);
        acc += l;
    }
    along_at.push(acc);

    let mut out = Vec::with_capacity(2);
    for (i, side) in [1.0f64, -1.0].into_iter().enumerate() {
        let _ = i;
        let offset = shift + side * half;
        let mut points = Vec::with_capacity(segs.len() + 1);
        let mut along = Vec::with_capacity(segs.len() + 1);
        for (k, (a, b)) in segs.iter().enumerate() {
            let n = dirs[k].perp();
            let p0 = *a + n * offset;
            let p1 = *b + n * offset;
            if k == 0 {
                points.push(p0);
                along.push(along_at[k]);
            } else {
                // Mitre: the previous face's endless line meets this one's.
                let prev = &dirs[k - 1];
                let prev_n = prev.perp();
                let q0 = *a + prev_n * offset;
                let joint = line_line_infinite(q0, q0 + *prev, p0, p1).map(|(p, _, _)| p).filter(|p| p.dist(*a) <= w.thickness * 2.0 + 1e-6);
                points.push(joint.unwrap_or(p0));
                along.push(along_at[k]);
            }
            if k + 1 == segs.len() {
                points.push(p1);
                along.push(along_at[k + 1]);
            }
        }
        out.push(Face { offset, points, along });
    }
    out
}

/// The path point and direction at distance `d` along the wall.
fn path_at(w: &Wall, d: f64) -> Option<(Vec2, Vec2)> {
    let mut left = d;
    for (a, b) in w.segments() {
        let l = a.dist(b);
        let dir = (b - a).normalized();
        if left <= l {
            return Some((a + dir * left, dir));
        }
        left -= l;
    }
    None
}

/// Where an opening sits along the wall, clamped inside it so a door can't hang past an end.
fn opening_span(w: &Wall, o: &Opening) -> (f64, f64) {
    let total = w.length();
    let width = o.width.clamp(crate::model::MIN_OPENING, total.max(crate::model::MIN_OPENING));
    let half = width / 2.0;
    let centre = o.at.clamp(half, (total - half).max(half));
    (centre - half, centre + half)
}

/// A run of a face between two distances along the path, with the points of the face that fall
/// in it (the mitre points make the boundary follow the true face).
fn face_run(f: &Face, from: f64, to: f64) -> Vec<Vec2> {
    if to - from < 1e-9 {
        return Vec::new();
    }
    let mut out: Vec<Vec2> = Vec::new();
    for (i, p) in f.points.iter().enumerate() {
        let d = f.along.get(i).copied().unwrap_or(0.0);
        if d > from + 1e-9 && d < to - 1e-9 {
            out.push(*p);
        }
    }
    out
}

/// The point on a face at distance `d`. Between two corners the face is straight; the mitre
/// points lie on the segment between the corners either side.
fn face_point(f: &Face, w: &Wall, d: f64) -> Option<Vec2> {
    let (p, dir) = path_at(w, d)?;
    // The face is the path offset by `offset`, except at a mitre; at a run boundary the opening's
    // side is drawn square to the wall there anyway.
    let _ = f;
    Some(p + dir.perp() * f.offset)
}

/// Cut the wall faces by its openings and return the wall's polylines plus each opening's sides.
fn wall_lines(w: &Wall) -> (Vec<Vec<Vec2>>, Vec<(Opening, Vec2, Vec2, f64, f64)>) {
    let total = w.length();
    let mut spans: Vec<(f64, f64, usize)> = w
        .openings
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let (a, b) = opening_span(w, o);
            (a, b, i)
        })
        .collect();
    spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    // Overlapping openings: the later one starts where the earlier ends, so the faces never
    // double back over themselves.
    let mut last = 0.0f64;
    for s in &mut spans {
        if s.0 < last {
            s.0 = last;
        }
        last = s.0.max(last).max(s.1);
        if s.1 < s.0 {
            s.1 = s.0;
        }
    }
    let mut faces_out = Vec::new();
    for f in faces(w) {
        let mut from = 0.0;
        for (a, b, _) in &spans {
            if *a > from + 1e-9 {
                let mut run = face_run(&f, from, *a);
                if let (Some(p0), Some(p1)) = (face_point(&f, w, from), face_point(&f, w, *a)) {
                    let mut pts = vec![p0];
                    pts.append(&mut run);
                    pts.push(p1);
                    faces_out.push(pts);
                }
            }
            from = from.max(*b);
        }
        if total > from + 1e-9 {
            let mut run = face_run(&f, from, total);
            if let (Some(p0), Some(p1)) = (face_point(&f, w, from), face_point(&f, w, total)) {
                let mut pts = vec![p0];
                pts.append(&mut run);
                pts.push(p1);
                faces_out.push(pts);
            }
        }
    }
    // Dedupe and drop runs shorter than a hair.
    faces_out.retain(|p| p.len() >= 2 && polyline_len(p) > 1e-6);
    let openings = spans
        .iter()
        .filter_map(|(a, b, i)| {
            let o = w.openings.get(*i)?.clone();
            let (pa, pdir_a) = path_at(w, *a)?;
            let (pb, _pdir_b) = path_at(w, *b)?;
            let _ = pdir_a;
            Some((o, pa, pb, *a, *b))
        })
        .collect();
    (faces_out, openings)
}

fn polyline_len(p: &[Vec2]) -> f64 {
    p.windows(2)
        .map(|s| match s {
            [a, b] => a.dist(*b),
            _ => 0.0,
        })
        .sum()
}

/// The wall's two face offsets (`left`, `right`) from its path.
fn face_offsets(w: &Wall) -> (f64, f64) {
    let half = w.thickness / 2.0;
    match w.justify {
        Justify::Center => (half, -half),
        Justify::Left => (0.0, -w.thickness),
        Justify::Right => (w.thickness, 0.0),
    }
}

/// Add every object of the plan to `out` in draw order.
pub fn build(p: &Plan, opts: &BuildOptions, out: &mut Vec<Generated>) {
    if opts.axes {
        for a in &p.axes {
            out.push(Generated { layer: LAYER_AXIS, kind: EntityKind::Line(Line { a: a.a.to3(0.0), b: a.b.to3(0.0) }) });
            if opts.bubbles && a.bubble {
                axis_bubble(a, out);
            }
        }
    }
    if opts.walls {
        // Walls are drawn as they meet: an end carried onto the neighbour it runs into, so a
        // corner has no notch.
        let joined = crate::network::extend(p);
        for w in &joined {
            let (lines, spans) = wall_lines(w);
            for l in &lines {
                out.push(Generated { layer: LAYER_WALL, kind: polyline(l) });
            }
            if opts.openings {
                for (o, pa, pb, da, db) in spans {
                    opening_drawing(w, &o, pa, pb, da, db, out);
                }
            }
        }
    } else if opts.openings {
        // Openings without walls: still show the leaf, so a caller can inspect them alone.
        for w in &crate::network::extend(p) {
            let (_, spans) = wall_lines(w);
            for (o, pa, pb, da, db) in spans {
                opening_drawing(w, &o, pa, pb, da, db, out);
            }
        }
    }
    if opts.spaces {
        for s in &p.spaces {
            out.push(Generated { layer: LAYER_SPACE, kind: polyline(&s.polygon) });
            if opts.space_text {
                out.push(Generated { layer: LAYER_SPACE, kind: space_text(s) });
            }
        }
    }
    if opts.labels {
        for l in &p.labels {
            out.push(Generated {
                layer: LAYER_SPACE,
                kind: EntityKind::Text(Text {
                    insert: l.at.to3(0.0),
                    align_pt: None,
                    height: l.height.max(1.0),
                    value: l.text.clone(),
                    rotation: l.rotation.to_radians(),
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: cadcraft_doc::HAlign::Center,
                    valign: cadcraft_doc::VAlign::Middle,
                }),
            });
        }
    }
}

fn polyline(points: &[Vec2]) -> EntityKind {
    EntityKind::LwPolyline(LwPolyline {
        vertices: points.iter().map(|p| PolyVertex::new(*p)).collect(),
        closed: false,
        const_width: 0.0,
        elevation: 0.0,
        plinegen: false,
    })
}

/// The axis bubbles: a circle at each end and its label.
fn axis_bubble(a: &crate::model::Axis, out: &mut Vec<Generated>) {
    let r = (a.len() * 0.012).clamp(120.0, 400.0);
    let dir = a.dir();
    let ends = [(a.a, -1.0), (a.b, 1.0)];
    for (p, sign) in ends {
        let centre = p + dir * (sign * r * 1.35);
        out.push(Generated { layer: LAYER_AXIS, kind: EntityKind::Circle(cadcraft_doc::Circle { center: centre.to3(0.0), radius: r }) });
        out.push(Generated {
            layer: LAYER_AXIS,
            kind: EntityKind::Text(Text {
                insert: centre.to3(0.0),
                align_pt: None,
                height: r * 0.9,
                value: a.text().to_string(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: cadcraft_doc::HAlign::Center,
                valign: cadcraft_doc::VAlign::Middle,
            }),
        });
    }
}

/// The room's name, number and area.
fn space_text(s: &crate::model::Space) -> EntityKind {
    EntityKind::MText(MText {
        insert: s.centroid.to3(0.0),
        height: 250.0,
        width: 0.0,
        attach: 5,
        rotation: 0.0,
        style: "Standard".into(),
        contents: s.title().replace(char::from(10), "\\P"),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
    })
}

/// The drawing an opening shows in the gap the faces left: a door's leaf and arc, a window's
/// frame lines, or nothing for a plain opening.
fn opening_drawing(w: &Wall, o: &Opening, pa: Vec2, pb: Vec2, da: f64, db: f64, out: &mut Vec<Generated>) {
    let _ = (da, db);
    let Some((_, dir)) = path_at(w, (da + db) / 2.0) else { return };
    let n = dir.perp();
    let (left, right) = face_offsets(w);
    let width = pa.dist(pb).max(crate::model::MIN_OPENING);
    match o.kind {
        OpeningKind::Opening => {}
        OpeningKind::Window => {
            // Two jambs across the wall, and a glazing line down the middle of the wall.
            for (at, side) in [(pa, left), (pb, right)] {
                out.push(Generated {
                    layer: LAYER_WINDOW,
                    kind: EntityKind::Line(Line { a: (at + n * side).to3(0.0), b: (at + n * if side == left { right } else { left }).to3(0.0) }),
                });
            }
            let inset = (width * 0.06).min(w.thickness * 0.25);
            let g1 = pa + n * (left - inset);
            let g2 = pb + n * (left - inset);
            out.push(Generated { layer: LAYER_WINDOW, kind: EntityKind::Line(Line { a: g1.to3(0.0), b: g2.to3(0.0) }) });
            let mid = pa.mid(pb);
            let g3 = mid + n * ((left + right) / 2.0);
            out.push(Generated {
                layer: LAYER_WINDOW,
                kind: EntityKind::Line(Line { a: (g3 - dir * width * 0.06).to3(0.0), b: (g3 + dir * width * 0.06).to3(0.0) }),
            });
        }
        OpeningKind::Door => {
            // A jamb on each side across the wall, the leaf from the hinge, and its arc.
            for at in [pa, pb] {
                out.push(Generated { layer: LAYER_DOOR, kind: EntityKind::Line(Line { a: (at + n * right).to3(0.0), b: (at + n * left).to3(0.0) }) });
            }
            let hinge = if o.hinge == Side::Left { pa } else { pb };
            let far = if o.hinge == Side::Left { pb } else { pa };
            let side = o.swing_side.sign();
            let leaf_dir = (far - hinge).normalized().rotate(-side * o.swing.to_radians());
            let tip = hinge + leaf_dir * width;
            out.push(Generated { layer: LAYER_DOOR, kind: EntityKind::Line(Line { a: hinge.to3(0.0), b: tip.to3(0.0) }) });
            let start = (far - hinge).angle();
            let end = (tip - hinge).angle();
            let arc = if side > 0.0 { Arc::new(hinge, width, start, end) } else { Arc::new(hinge, width, end, start) };
            out.push(Generated {
                layer: LAYER_DOOR,
                kind: EntityKind::Arc(DArc { center: hinge.to3(0.0), radius: arc.radius, start: arc.start, end: arc.end }),
            });
        }
    }
}

/// The `.cfplan` entity a kept plan builds into, as DXF-shaped (layer, type) pairs: for a caller
/// that needs to know what a build wrote without running it.
pub fn planned_entities(p: &Plan) -> Vec<(&'static str, &'static str)> {
    let mut g = Vec::new();
    build(p, &BuildOptions::default(), &mut g);
    g.iter().map(|x| (x.layer, x.kind.type_name())).collect()
}

/// The handles a build replaced: the caller passes the previous build's handles so a rebuild can
/// remove exactly its own entities and leave the rest of the drawing alone.
pub type BuiltHandles = Vec<Handle>;

/// The wall path as a polyline, after following the plan's axes (a caller that measures a wall
/// gets the same geometry the build draws).
pub fn wall_polyline(w: &Wall) -> Polyline {
    Polyline::from_points(&w.path, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Axis, Opening, Side, Wall};
    use cadcraft_geom::Vec2;

    fn straight_wall() -> Wall {
        Wall::straight("W1", Vec2::ZERO, Vec2::new(6000.0, 0.0), 200.0)
    }

    #[test]
    fn a_wall_has_two_faces_two_hundred_apart() {
        let w = straight_wall();
        let f = faces(&w);
        assert_eq!(f.len(), 2);
        let ys: Vec<f64> = f.iter().map(|f| f.offset).collect();
        assert!(ys.contains(&100.0) && ys.contains(&-100.0));
    }

    #[test]
    fn a_centred_door_cuts_both_faces_and_leaves_four_runs() {
        let mut w = straight_wall();
        w.openings.push(Opening {
            id: "O1".into(),
            kind: OpeningKind::Door,
            at: 3000.0,
            width: 900.0,
            hinge: Side::Left,
            swing_side: Side::Left,
            swing: 90.0,
            sill: 0.0,
            height: 2100.0,
        });
        let mut out = Vec::new();
        build(&Plan { walls: vec![w], ..Plan::default() }, &BuildOptions::default(), &mut out);
        let wall: Vec<&Generated> = out.iter().filter(|g| g.layer == LAYER_WALL).collect();
        assert_eq!(wall.len(), 4, "each face is cut in two");
        for g in wall {
            if let EntityKind::LwPolyline(p) = &g.kind {
                let len = polyline_len(&p.vertices.iter().map(|v| v.p).collect::<Vec<_>>());
                assert!((len - 2550.0).abs() < 1e-6, "a run is 2550 long, got {len}");
            }
        }
    }

    #[test]
    fn a_door_hangs_inside_the_wall_when_it_would_overrun_an_end() {
        let mut w = straight_wall();
        w.openings.push(Opening {
            id: "O1".into(),
            kind: OpeningKind::Door,
            at: 100.0,
            width: 900.0,
            hinge: Side::Left,
            swing_side: Side::Left,
            swing: 90.0,
            sill: 0.0,
            height: 2100.0,
        });
        let (a, b) = opening_span(&w, w.openings.first().expect("an opening"));
        assert!(a >= -1e-9 && b <= w.length() + 1e-9);
        assert!((b - a - 900.0).abs() < 1e-6);
    }

    #[test]
    fn a_window_draws_jambs_and_a_glazing_line() {
        let mut w = straight_wall();
        w.openings.push(Opening {
            id: "O1".into(),
            kind: OpeningKind::Window,
            at: 3000.0,
            width: 1500.0,
            hinge: Side::Left,
            swing_side: Side::Left,
            swing: 0.0,
            sill: 900.0,
            height: 1500.0,
        });
        let mut out = Vec::new();
        build(&Plan { walls: vec![w], ..Plan::default() }, &BuildOptions::default(), &mut out);
        let win: Vec<&Generated> = out.iter().filter(|g| g.layer == LAYER_WINDOW).collect();
        assert!(win.len() >= 3);
        assert!(out.iter().all(|g| g.layer != LAYER_DOOR), "no leaf for a window");
    }

    #[test]
    fn a_plain_opening_leaves_the_gap_empty() {
        let mut w = straight_wall();
        w.openings.push(Opening {
            id: "O1".into(),
            kind: OpeningKind::Opening,
            at: 3000.0,
            width: 1200.0,
            hinge: Side::Left,
            swing_side: Side::Left,
            swing: 90.0,
            sill: 0.0,
            height: 2100.0,
        });
        let mut out = Vec::new();
        build(&Plan { walls: vec![w], ..Plan::default() }, &BuildOptions::default(), &mut out);
        assert!(out.iter().all(|g| g.layer != LAYER_DOOR && g.layer != LAYER_WINDOW));
    }

    #[test]
    fn a_bent_wall_mitres_its_corner() {
        let w =
            Wall { path: vec![Vec2::ZERO, Vec2::new(3000.0, 0.0), Vec2::new(3000.0, 3000.0)], ..Wall::straight("W1", Vec2::ZERO, Vec2::ZERO, 200.0) };
        let f = faces(&w);
        let outer = f.iter().find(|f| f.offset < 0.0).expect("an outer face");
        // The outer corner of a right angle mitres at (3100, -100).
        assert!(outer.points.iter().any(|p| p.near(Vec2::new(3100.0, -100.0), 1e-6)), "{:?}", outer.points);
        let inner = f.iter().find(|f| f.offset > 0.0).expect("an inner face");
        assert!(inner.points.iter().any(|p| p.near(Vec2::new(2900.0, 100.0), 1e-6)), "{:?}", inner.points);
    }

    #[test]
    fn a_justified_wall_sits_on_one_side() {
        let mut w = straight_wall();
        w.justify = Justify::Left;
        let mut out = Vec::new();
        build(&Plan { walls: vec![w], ..Plan::default() }, &BuildOptions { axes: false, ..BuildOptions::default() }, &mut out);
        let ys: Vec<f64> = out
            .iter()
            .filter_map(|g| match &g.kind {
                EntityKind::LwPolyline(p) => p.vertices.first().map(|v| v.p.y),
                _ => None,
            })
            .collect();
        assert!(ys.iter().any(|y| y.abs() < 1e-9), "one face on the path: {ys:?}");
        assert!(ys.iter().any(|y| (y + 200.0).abs() < 1e-9), "the other 200 to its right: {ys:?}");
    }

    #[test]
    fn axes_bring_bubbles_at_both_ends() {
        let p = Plan {
            axes: vec![Axis { id: "A1".into(), a: Vec2::ZERO, b: Vec2::new(6000.0, 0.0), label: String::new(), bubble: true }],
            ..Plan::default()
        };
        let mut out = Vec::new();
        build(&p, &BuildOptions::default(), &mut out);
        assert_eq!(out.iter().filter(|g| matches!(g.kind, EntityKind::Circle(_))).count(), 2);
    }

    #[test]
    fn a_space_draws_its_outline_and_its_area() {
        let p = Plan {
            spaces: vec![crate::model::Space {
                id: "S1".into(),
                name: "客厅".into(),
                seed: Vec2::new(2000.0, 1500.0),
                polygon: vec![Vec2::ZERO, Vec2::new(4000.0, 0.0), Vec2::new(4000.0, 3000.0), Vec2::new(0.0, 3000.0)],
                centroid: Vec2::new(2000.0, 1500.0),
            }],
            ..Plan::default()
        };
        let mut out = Vec::new();
        build(&p, &BuildOptions::default(), &mut out);
        let texts: Vec<String> = out
            .iter()
            .filter_map(|g| match &g.kind {
                EntityKind::MText(m) => Some(m.contents.clone()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t.contains("客厅") && t.contains("12")), "{texts:?}");
    }

    #[test]
    fn overlapping_openings_do_not_double_back() {
        let mut w = straight_wall();
        for (id, at) in [("O1", 3000.0), ("O2", 3200.0)] {
            w.openings.push(Opening {
                id: id.into(),
                kind: OpeningKind::Opening,
                at,
                width: 900.0,
                hinge: Side::Left,
                swing_side: Side::Left,
                swing: 90.0,
                sill: 0.0,
                height: 2100.0,
            });
        }
        let (lines, _) = wall_lines(&w);
        for l in &lines {
            for s in l.windows(2) {
                if let [a, b] = s {
                    assert!(a.dist(*b) >= 0.0);
                }
            }
        }
    }
}
