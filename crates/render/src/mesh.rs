//! Backend-independent display list packing for interactive drawing. No graphics
//! device is needed: the host can prepare these streams on a worker and upload once.

use crate::{DisplayList, Kind};
use cadcraft_color::Rgb;
use cadcraft_geom::{Bounds2, Vec2};

/// Line/triangle vertex: position (2 × f32, relative to the origin) + sRGB colour (4 × u8,
/// premultiplied by its alpha: transparent objects blend with what is under them).
pub const VERTEX_SIZE: usize = 12;
/// Wide-line / point instance: a, b (2 × f32 each) + colour (4 × u8) + width in points (f32) +
/// length along its polyline before `a`, in world units (f32; dashing).
/// Negative length denotes a circle: `a` is its centre, `b` is (sector, count),
/// and `-length` is radius. Zero width requests a one-device-pixel hairline.
pub const INSTANCE_SIZE: usize = 28;
/// Point markers are 1.5 × 1.5 points (as on the CPU path).
const POINT_SIZE: f32 = 1.5;

/// Opacity of filled areas in the selection and hover highlight: see-through, so the lines and
/// text on (and under) a highlighted hatch stay visible, as the reference app's dot pattern does.
pub const HIGHLIGHT_FILL_ALPHA: f32 = 0.5;

/// `c` at `alpha` opacity, premultiplied (as the pipelines blend).
fn translucent(c: [u8; 4], alpha: f32) -> [u8; 4] {
    let a = alpha.clamp(0.0, 1.0);
    let m = |v: u8| (f32::from(v) * a).round() as u8;
    [m(c[0]), m(c[1]), m(c[2]), m(c[3])]
}

/// Little-endian, origin-relative vertex streams in drawing order.
#[derive(Default)]
pub struct PackedMesh {
    pub lines: Vec<u8>,
    pub tris: Vec<u8>,
    pub quads: Vec<u8>,
    /// Draw-order breaks, one before each wipeout mask: the fill vertices, line vertices and
    /// quad instances drawn before it. Each group is drawn fills, lines, quads in turn.
    pub breaks: Vec<[usize; 3]>,
}

impl PackedMesh {
    pub fn line_vertices(&self) -> usize {
        self.lines.len() / VERTEX_SIZE
    }
    pub fn tri_vertices(&self) -> usize {
        self.tris.len() / VERTEX_SIZE
    }
    pub fn quad_instances(&self) -> usize {
        self.quads.len() / INSTANCE_SIZE
    }
}

fn rel(p: Vec2, origin: Vec2) -> [f32; 2] {
    [(p.x - origin.x) as f32, (p.y - origin.y) as f32]
}

fn push_vertex(out: &mut Vec<u8>, p: [f32; 2], c: [u8; 4]) {
    // Write a complete vertex with one capacity check, not one per component.
    out.extend_from_slice([p[0].to_le_bytes(), p[1].to_le_bytes(), c].as_flattened());
}

fn push_instance(out: &mut Vec<u8>, a: [f32; 2], b: [f32; 2], c: [u8; 4], width: f32, start: f32) {
    let fields = [a[0].to_le_bytes(), a[1].to_le_bytes(), b[0].to_le_bytes(), b[1].to_le_bytes(), c, width.to_le_bytes(), start.to_le_bytes()];
    out.extend_from_slice(fields.as_flattened());
}

/// Lineweight in screen points for a primitive (as on the CPU path), or `None` for a hairline.
/// How lineweights show on the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Weights {
    /// Every line is a hairline (LWDISPLAY off).
    #[default]
    Off,
    /// Model space: a screen width that follows the lineweight but not the zoom.
    Screen,
    /// A layout: the width the line has on the paper, at this many screen points per millimetre
    /// of it, so it grows and shrinks with the sheet and looks as it plots.
    Paper(f32),
}

impl Weights {
    /// The width in screen points of a line `lw` millimetres wide, at `ppp` pixels per point. On a
    /// layout it is whole pixels and never under one, as the shader draws it.
    pub fn points(self, lw: f32, ppp: f32) -> f32 {
        match self {
            Weights::Paper(per_mm) => (lw * per_mm * ppp).round_ties_even().max(1.0) / ppp,
            _ => self.stored(lw).unwrap_or(1.0),
        }
    }

    /// The width vertex data stores for a line `lw` millimetres wide, or `None` for a hairline:
    /// screen points, or on a layout the millimetres themselves, negated. The shader scales those
    /// to the view, so zooming uploads nothing. A layout's hairlines are lines of almost no width,
    /// which the shader draws one pixel wide: with the others in one array, each covers those behind it.
    pub fn stored(self, lw: f32) -> Option<f32> {
        match self {
            Weights::Screen if lw > 0.0 => Some((lw * 3.78).min(12.0)).filter(|w| *w > 1.0),
            Weights::Paper(_) => Some(-lw.max(1e-9)),
            _ => None,
        }
    }

    /// Screen points per millimetre of paper (`CanvasCallback::points_per_mm`); 0 off a layout.
    pub fn points_per_mm(self) -> f32 {
        if let Weights::Paper(per_mm) = self { per_mm } else { 0.0 }
    }

    /// What vertex data made with these weights is reused by: the zoom is not part of it.
    pub fn mesh_key(self) -> u8 {
        match self {
            Weights::Off => 0,
            Weights::Screen => 1,
            Weights::Paper(_) => 2,
        }
    }
}

/// Where segment `i` of a polyline meets others: 0 at neither end, 1 at its start (the segment
/// before it covers that end), 2 also at its end (the last one of a closed polyline). The shader
/// leaves those ends of a transparent line to the other segment: drawn twice, they would show as
/// darker spots.
fn joint(pts: &[Vec2], i: usize) -> f32 {
    let closes = i + 2 == pts.len() && pts.first() == pts.last();
    match (i, closes) {
        (0, _) => 0.0,
        (_, false) => 1.0,
        (_, true) => 2.0,
    }
}

pub fn wide_width(lw: f32, lwdisplay: bool) -> Option<f32> {
    if !lwdisplay || lw <= 0.0 {
        return None;
    }
    let w = (lw * 3.78).clamp(1.0, MAX_WIDTH);
    (w > 1.0).then_some(w)
}

/// `c` with alpha `a`, premultiplied (as the pipelines blend).
fn premultiplied(c: Rgb, a: u8) -> [u8; 4] {
    if a == 255 {
        return [c.0, c.1, c.2, a];
    }
    let k = |v: u8| u8::try_from((u32::from(v) * u32::from(a) + 127) / 255).unwrap_or(v);
    [k(c.0), k(c.1), k(c.2), a]
}

// Small symbols need just one enclosing quad. Larger rings use a narrow
// circumscribed strip to avoid shading the entire disc. These are coverage
// bounds only, not the visible contour. Never exceed the original segment budget.
fn circle_quads(points: usize) -> usize {
    match points {
        0..=20 => 1,
        21..=80 => 16,
        _ => 32,
    }
}

fn push_circle(out: &mut Vec<u8>, circle: cadcraft_geom::Circle, origin: Vec2, points: usize, color: [u8; 4], width: f32) {
    let center = rel(circle.center, origin);
    let sectors = circle_quads(points);
    for i in 0..sectors {
        push_instance(out, center, [i as f32, sectors as f32], color, width, -(circle.radius as f32));
    }
}

/// How many primitives [`build_mesh_until`] counts or converts between two looks at whether to stop.
pub const PRIMS_PER_ASK: usize = 64;

/// Convert a display list into vertex data relative to `origin`, colours resolved against `bg`.
///
/// Each array is counted first and allocated once at its final size. Grown by doubling, the quads
/// (wide-line segments and point markers) of a list near its budget passed 1 GiB, and their next
/// size was more than one allocation can take on a 32-bit target (the web build), which panics
/// with "capacity overflow" (#1603). For a list within the display budget (`MAX_DISPLAY_POINTS`,
/// 64M points) no array here passes 1.8 GB.
///
/// `cancelled` is asked before each [`PRIMS_PER_ASK`] primitives, both while they are counted and
/// while they are converted; once it answers true the part made so far is thrown away and the
/// result is `None`. A list of no primitives is never asked.
pub fn build_mesh_until(
    list: &DisplayList,
    origin: Vec2,
    bg: Rgb,
    weights: impl Into<Weights>,
    cancelled: &mut dyn FnMut() -> bool,
) -> Option<PackedMesh> {
    let weights = weights.into();
    let (mut lines, mut quads) = (0usize, 0usize);
    for (i, prim) in list.prims.iter().enumerate() {
        if i.is_multiple_of(PRIMS_PER_ASK) && cancelled() {
            return None;
        }
        let n = list.points(prim).len();
        match prim.kind {
            Kind::Polyline if list.circle(prim).is_some() => quads = quads.saturating_add(circle_quads(n)),
            Kind::Polyline if weights.stored(prim.lw).is_some() => quads = quads.saturating_add(n.saturating_sub(1)),
            Kind::Polyline => lines = lines.saturating_add(n.saturating_sub(1).saturating_mul(2)),
            Kind::Point => quads = quads.saturating_add(n.min(1)),
            _ => {}
        }
    }
    let mut m = PackedMesh {
        lines: Vec::with_capacity(lines.saturating_mul(VERTEX_SIZE)),
        tris: Vec::with_capacity(list.tris.len().saturating_mul(VERTEX_SIZE)),
        quads: Vec::with_capacity(quads.saturating_mul(INSTANCE_SIZE)),
        breaks: Vec::new(),
    };
    for (i, prim) in list.prims.iter().enumerate() {
        if i.is_multiple_of(PRIMS_PER_ASK) && cancelled() {
            return None;
        }
        let col = premultiplied(prim.display_rgb(bg), prim.alpha());
        let pts = list.points(prim);
        if let Some(circle) = list.circle(prim) {
            push_circle(&mut m.quads, circle, origin, pts.len(), col, weights.stored(prim.lw).unwrap_or(0.0));
            continue;
        }
        match prim.kind {
            Kind::Polyline => match weights.stored(prim.lw) {
                Some(w) => {
                    for (i, s) in pts.windows(2).enumerate() {
                        if let [a, b] = s {
                            push_instance(&mut m.quads, rel(*a, origin), rel(*b, origin), col, w, if w < 0. { joint(pts, i) } else { 0. });
                        }
                    }
                }
                None => {
                    for s in pts.windows(2) {
                        if let [a, b] = s {
                            push_vertex(&mut m.lines, rel(*a, origin), col);
                            push_vertex(&mut m.lines, rel(*b, origin), col);
                        }
                    }
                }
            },
            Kind::Tris => {
                for t in pts.as_chunks::<3>().0 {
                    for q in t {
                        push_vertex(&mut m.tris, rel(*q, origin), col);
                    }
                }
            }
            Kind::Mask => {
                m.breaks.push([m.tri_vertices(), m.line_vertices(), m.quad_instances()]);
                for t in pts.as_chunks::<3>().0 {
                    for q in t {
                        push_vertex(&mut m.tris, rel(*q, origin), premultiplied(bg, prim.alpha()));
                    }
                }
            }
            Kind::Point => {
                if let Some(q) = pts.first() {
                    let p = rel(*q, origin);
                    push_instance(&mut m.quads, p, p, col, POINT_SIZE, 0.0);
                }
            }
            // Drawn on the CPU each frame (clipped to the view).
            Kind::Infinite { .. } => {}
            // Drawn by the canvas as a textured mesh.
            Kind::Image { .. } => {}
        }
    }
    Some(m)
}

/// Vertex data drawing primitives `prims` of `list` in `color` (the selection highlight), as on
/// the CPU path: lines `width` points wide, and fills filled, or with `dashed` (SELECTIONEFFECT 0;
/// the callback's `dash` dashes the lines) outlined. A wipeout is always outlined, since filling it
/// would hide the drawing; infinite lines are left to the CPU (they are clipped per frame).
///
/// Each array is counted first and allocated once at its final size, as in [`build_mesh_until`]: grown
/// by doubling, the quads of a selection of more than about 38 million segments passed 1 GiB, and
/// their next size was more than one allocation can take on the web build (#1603). Fill outlines
/// are worked out once, while counting, and kept until they are drawn.
pub fn build_highlight_mesh(list: &DisplayList, prims: &[usize], origin: Vec2, color: [u8; 4], width: f32, dashed: bool) -> PackedMesh {
    let selected = || prims.iter().filter_map(|&i| list.prims.get(i));
    // As many as the loop below draws, kind by kind.
    let (mut tris, mut quads) = (0usize, 0usize);
    let mut outlines = Vec::new();
    for prim in selected() {
        let n = list.points(prim).len();
        match prim.kind {
            Kind::Polyline if !dashed && list.circle(prim).is_some() => quads = quads.saturating_add(circle_quads(n)),
            Kind::Polyline => quads = quads.saturating_add(n.saturating_sub(1)),
            Kind::Point => quads = quads.saturating_add(n.min(1)),
            Kind::Tris if !dashed => tris = tris.saturating_add(n / 3 * 3),
            Kind::Tris | Kind::Mask => {
                let lines = list.fill_outlines(prim);
                quads = lines.iter().fold(quads, |q, line| q.saturating_add(line.len().saturating_sub(1)));
                outlines.push(lines);
            }
            Kind::Infinite { .. } => {}
            Kind::Image { .. } => quads = quads.saturating_add(n),
        }
    }
    let mut m = PackedMesh {
        tris: Vec::with_capacity(tris.saturating_mul(VERTEX_SIZE)),
        quads: Vec::with_capacity(quads.saturating_mul(INSTANCE_SIZE)),
        ..PackedMesh::default()
    };
    let mut outlines = outlines.into_iter();
    for prim in selected() {
        let pts = list.points(prim);
        match prim.kind {
            Kind::Polyline => {
                if !dashed && let Some(circle) = list.circle(prim) {
                    push_circle(&mut m.quads, circle, origin, pts.len(), color, width);
                    continue;
                }
                let mut run = 0.0;
                for s in pts.windows(2) {
                    if let [a, b] = s {
                        push_instance(&mut m.quads, rel(*a, origin), rel(*b, origin), color, width, run as f32);
                        run += a.dist(*b);
                    }
                }
            }
            Kind::Point => {
                if let Some(q) = pts.first() {
                    let p = rel(*q, origin);
                    push_instance(&mut m.quads, p, p, color, 3.0, 0.0);
                }
            }
            Kind::Tris if !dashed => {
                let fill = translucent(color, HIGHLIGHT_FILL_ALPHA);
                for t in pts.as_chunks::<3>().0 {
                    for q in t {
                        push_vertex(&mut m.tris, rel(*q, origin), fill);
                    }
                }
            }
            Kind::Tris | Kind::Mask => {
                for line in outlines.next().unwrap_or_default() {
                    let mut run = 0.0;
                    for s in line.windows(2) {
                        if let [a, b] = s {
                            push_instance(&mut m.quads, rel(*a, origin), rel(*b, origin), color, width, run as f32);
                            run += a.dist(*b);
                        }
                    }
                }
            }
            Kind::Infinite { .. } => {}
            Kind::Image { .. } => {
                let mut run = 0.0;
                for (a, b) in pts.iter().zip(pts.iter().cycle().skip(1)) {
                    push_instance(&mut m.quads, rel(*a, origin), rel(*b, origin), color, width, run as f32);
                    run += a.dist(*b);
                }
            }
        }
    }
    m
}

/// A screen-space line cap can extend beyond the box of its endpoints. The host
/// pads its culling window for this width. Wider custom strokes draw unculled.
pub const MAX_WIDTH: f32 = 12.0;

/// Consecutive groups never split a line or triangle. Keep this table much smaller
/// than the mesh even for the largest allowed drawing.
const RUN: usize = 96;
const _: () = assert!(RUN.is_multiple_of(6));

#[derive(Default)]
struct Runs {
    groups: Vec<Bounds2>,
    bounds: Bounds2,
}

impl Runs {
    fn new(bytes: &[u8], instances: bool) -> Self {
        let stride = if instances { INSTANCE_SIZE } else { VERTEX_SIZE };
        if bytes.len() < 64 * 1024 {
            return Self::default();
        }
        let mut runs = Self { groups: Vec::with_capacity(bytes.len().div_ceil(RUN * stride)), ..Self::default() };
        // Use the rounded positions the shader sees, not the original f64 coordinates.
        let point = |x, y| Vec2::new(f64::from(f32::from_le_bytes(x)), f64::from(f32::from_le_bytes(y)));
        for group in bytes.chunks(RUN * stride) {
            let mut bounds = Bounds2::EMPTY;
            for v in group.chunks_exact(stride) {
                let &[x, y, ..] = v.as_chunks::<4>().0 else { return Self::default() };
                let start = point(x, y);
                if !start.is_finite() {
                    return Self::default();
                }
                bounds.add(start);
                if instances {
                    let &[_, _, x, y, _, width, run] = v.as_chunks::<4>().0 else { return Self::default() };
                    let end = point(x, y);
                    if !end.is_finite() || !(0.0..=MAX_WIDTH).contains(&f32::from_le_bytes(width)) {
                        return Self::default();
                    }
                    let run = f32::from_le_bytes(run);
                    if run < 0.0 {
                        if !run.is_finite() {
                            return Self::default();
                        }
                        let r = f64::from(-run);
                        bounds.add(start - Vec2::new(r, r));
                        bounds.add(start + Vec2::new(r, r));
                    } else {
                        bounds.add(end);
                    }
                }
            }
            runs.bounds = runs.bounds.union(&bounds);
            runs.groups.push(bounds);
        }
        runs
    }

    fn visible(&self, range: std::ops::Range<usize>, window: Option<Bounds2>, splits: &mut usize, mut draw: impl FnMut(std::ops::Range<usize>)) {
        if range.is_empty() {
            return;
        }
        let Some(window) = window else { return draw(range) };
        let first = range.start / RUN;
        let Some(groups) = self.groups.get(first..range.end.div_ceil(RUN)) else { return draw(range) };
        let mut run: Option<std::ops::Range<usize>> = None;
        for (i, b) in groups.iter().enumerate() {
            if !window.intersects(b) {
                continue;
            }
            let start = (first + i) * RUN;
            let end = (start + RUN).min(range.end);
            if let Some(last) = &mut run {
                // Submitting an extra draw for a very short gap costs more than clipping it.
                if start - last.end <= 2 * RUN || *splits == 0 {
                    last.end = end;
                    continue;
                }
                *splits -= 1;
                draw(last.clone());
            }
            run = Some(start.max(range.start)..end);
        }
        if let Some(last) = run {
            draw(last);
        }
    }
}

/// Traverses the same three streams in the same order as the unculled mesh,
/// including wipeout breaks. No allocation, reordering or vertex upload per pan.
#[derive(Default)]
pub struct Visibility {
    streams: [Runs; 3],
    counts: [usize; 3],
    breaks: Vec<[usize; 3]>,
}

impl Visibility {
    /// Consume the CPU streams after uploading them. Only the group bounds and
    /// draw-order breaks stay resident; no second copy of the vertices is kept.
    pub fn new(mesh: PackedMesh) -> Self {
        let counts = [mesh.tri_vertices(), mesh.line_vertices(), mesh.quad_instances()];
        let streams = [Runs::new(&mesh.tris, false), Runs::new(&mesh.lines, false), Runs::new(&mesh.quads, true)];
        Self { streams, counts, breaks: mesh.breaks }
    }

    /// Calls `draw` with stream number (0 fills, 1 lines, 2 instances) and vertex or
    /// instance range. `window` is in origin-relative vertex coordinates, padded by the host for
    /// rasterization and line caps. `None` draws everything (e.g. transformed previews).
    pub fn draw(&self, window: Option<Bounds2>, draw: &mut dyn FnMut(usize, std::ops::Range<usize>)) {
        let windows = self.streams.each_ref().map(|s| window.filter(|w| !s.groups.is_empty() && !w.contains_box(&s.bounds)));
        let mut from = [0; 3];
        // A disordered drawing must not turn a single batch into thousands of calls.
        // Once exhausted, remaining groups can still drop their invisible prefixes/tails.
        let mut splits = 128;
        for to in self.breaks.iter().copied().chain(std::iter::once(self.counts)) {
            for (i, stream) in self.streams.iter().enumerate() {
                stream.visible(from[i]..to[i], windows[i], &mut splits, |r| draw(i, r));
            }
            from = to;
        }
    }
}

impl From<bool> for Weights {
    fn from(on: bool) -> Self {
        if on { Self::Screen } else { Self::Off }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLOR: [u8; 4] = [60, 70, 80, 255];
    const FAR: [f32; 2] = [100., 100.];
    fn visible(v: &Visibility) -> Vec<(usize, std::ops::Range<usize>)> {
        let mut out = Vec::new();
        let view = Bounds2::new(Vec2::ZERO, Vec2::new(1., 1.));
        v.draw(Some(view), &mut |i, r| out.push((i, r)));
        out
    }

    #[test]
    fn culling_preserves_crossing_primitives_and_wipeout_order() {
        let mut mesh = PackedMesh::default();
        let total = RUN * 64;
        for i in 0..total {
            // Every endpoint of the crossing segment and every corner of the
            // enclosing triangle is off screen. Neither primitive may be split.
            let a = match i {
                0 => [-5., 0.5],
                1 => [5., 0.5],
                _ => FAR,
            };
            push_vertex(&mut mesh.lines, a, COLOR);
            let b = match i {
                0 => [-5., -5.],
                1 => [10., -5.],
                2 => [-5., 10.],
                _ => FAR,
            };
            push_vertex(&mut mesh.tris, b, COLOR);
            let end = if i == total - 1 { [-50., -50.] } else { FAR };
            push_instance(&mut mesh.quads, FAR, end, COLOR, MAX_WIDTH, 0.);
        }
        // The break is deliberately within the first group in each stream.
        mesh.breaks.push([0, 2, 1]);
        let v = Visibility::new(mesh);
        assert_eq!(visible(&v), vec![(1, 0..2), (0, 0..RUN), (1, 2..RUN), (2, total - RUN..total)]);
        let mut all = Vec::new();
        v.draw(None, &mut |i, r| all.push((i, r)));
        assert_eq!(all, vec![(1, 0..2), (2, 0..1), (0, 0..total), (1, 2..total), (2, 1..total)]);
    }

    #[test]
    fn culling_limits_extra_draws_without_losing_visible_segments() {
        let mut mesh = PackedMesh::default();
        for i in 0..RUN * 1024 {
            push_vertex(&mut mesh.lines, if i % (RUN * 4) == 0 { [0., 0.] } else { FAR }, COLOR);
        }
        let ranges = visible(&Visibility::new(mesh));
        assert!(ranges.len() <= 129);
        assert!(ranges.windows(2).all(|p| p[0].1.end <= p[1].1.start));
        for i in (0..RUN * 1024).step_by(RUN * 4) {
            assert!(ranges.iter().any(|(_, r)| r.contains(&i) && r.contains(&(i + 1))));
        }
    }

    #[test]
    fn unbounded_strokes_and_invalid_positions_fall_back_to_full_streams() {
        let mut mesh = PackedMesh::default();
        let n = RUN * 64;
        for i in 0..n {
            push_vertex(&mut mesh.lines, if i == 0 { [f32::NAN, 0.] } else { FAR }, COLOR);
            push_instance(&mut mesh.quads, FAR, FAR, COLOR, MAX_WIDTH + 1., 0.);
        }
        assert_eq!(visible(&Visibility::new(mesh)), vec![(1, 0..n), (2, 0..n)]);
    }
}
