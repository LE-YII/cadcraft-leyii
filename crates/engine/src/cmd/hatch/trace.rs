use super::{arcs, window};

use crate::{EngineError, Result, Session};
use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, HatchLoop, Space, ViewportBounds, entity_bounds};
use cadcraft_geom::{Bounds2, PolyVertex, Polyline, Vec2, point_in_polygon};
use std::collections::HashSet;
/// The tolerance curves are flattened with for boundary tracing, in a space with extents `ext`.
pub(super) fn outline_tol(ext: Bounds2) -> f64 {
    (ext.width() + ext.height()).max(1e-9) / 20000.0
}

/// Whether `e` can bound a hatch or be an island in it: it is in the boundary set `only`, if there
/// is one, and shown, also by the active MSPACE viewport, which does not draw the layers in `frozen`.
fn candidate(d: &Drawing, frozen: &[String], only: Option<&HashSet<Handle>>, e: &Entity) -> bool {
    d.is_visible(e) && !crate::select::on_frozen_layer(frozen, e) && only.is_none_or(|hs| hs.contains(&e.handle))
}

/// Tessellated outlines of every visible curve in the space (hatch boundary candidates), each
/// with the handle of the object it came from and its exact piece ([`arcs::pieces_of`]), and
/// the flattening tolerance. `ext` is the candidates' extents ([`candidate_extents`]), which the
/// caller measured once for its own tolerances too. When `only` is `Some`, only those handles are used.
/// `frozen`: the layers frozen in the active viewport ([`Session::viewport_frozen`]).
pub(super) fn outlines(d: &Drawing, space: &Space, frozen: &[String], only: Option<&HashSet<Handle>>, ext: Bounds2) -> window::Outlines {
    let ftol = outline_tol(ext);
    let mut o = window::Outlines { polys: Vec::new(), owners: Vec::new(), pieces: Vec::new(), ftol };
    let Some(store) = d.space(space) else { return o };
    let mut view = ViewportBounds::new(frozen);
    for e in store.iter() {
        if !candidate(d, frozen, only, e)
            || matches!(e.kind, EntityKind::Hatch(_) | EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Dimension(_))
        {
            continue;
        }
        let polys = object_polys(d, e, &mut view, ftol, ext);
        o.owners.extend(std::iter::repeat_n(e.handle, polys.len()));
        o.pieces.extend(arcs::pieces_of(e, polys.len()));
        o.polys.extend(polys);
    }
    o
}

/// The extents of the boundary candidates: the space, or only the objects that are a [`candidate`]
/// when there is a boundary set or the active viewport freezes layers, so the objects left out
/// don't coarsen the tolerances the loops are traced with.
/// Construction lines and rays have empty `entity_bounds`, so their base points and `pick` are
/// included when no finite geometry sets the extent or when a boundary set contains them.
fn candidate_extents(d: &Drawing, space: &Space, frozen: &[String], only: Option<&HashSet<Handle>>, pick: Option<Vec2>) -> Bounds2 {
    let mut b = if only.is_none() && frozen.is_empty() {
        d.extents(space)
    } else {
        let Some(store) = d.space(space) else { return Bounds2::EMPTY };
        let mut view = ViewportBounds::new(frozen);
        store.iter().filter(|e| candidate(d, frozen, only, e)).fold(Bounds2::EMPTY, |b, e| b.union(&view.entity_bounds(d, e)))
    };
    if let Some(store) = d.space(space) {
        let include_infinite = b.is_empty()
            || only.is_some() && store.iter().any(|e| candidate(d, frozen, only, e) && matches!(e.kind, EntityKind::XLine(_) | EntityKind::Ray(_)));
        if include_infinite {
            for e in store.iter() {
                if candidate(d, frozen, only, e)
                    && let EntityKind::XLine(x) | EntityKind::Ray(x) = &e.kind
                {
                    b.add(x.base.xy());
                }
            }
            if let Some(p) = pick {
                b.add(p);
            }
        }
    }
    b
}

/// An object's outline as polylines (tolerance `tol`), infinite lines clipped to a generous
/// box around the extents `ext`, without the parts of a block that `view` does not draw.
pub(super) fn object_polys<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64, ext: Bounds2) -> Vec<Vec<Vec2>> {
    match &e.kind {
        EntityKind::XLine(x) => {
            let v = x.dir.xy();
            let base = x.base.xy();
            if !(base.is_finite() && v.is_finite() && v.len2() > 1e-24) {
                return Vec::new();
            }
            let dir = v.normalized();
            let r = (ext.width() + ext.height()).max(1.0) * 4.0;
            let center = if ext.is_empty() { base } else { ext.center() };
            let m = base + dir * (center - base).dot(dir);
            vec![vec![m - dir * r, m + dir * r]]
        }
        EntityKind::Ray(x) => {
            let v = x.dir.xy();
            let base = x.base.xy();
            if !(base.is_finite() && v.is_finite() && v.len2() > 1e-24) {
                return Vec::new();
            }
            let dir = v.normalized();
            let r = (ext.width() + ext.height()).max(1.0) * 4.0;
            let center = if ext.is_empty() { base } else { ext.center() };
            let reach = base.dist(center) + r;
            vec![vec![base, base + dir * reach]]
        }
        _ => crate::select::hit_polylines_in(d, e, view, tol),
    }
}

/// The objects behind input polylines (indices into `owners`), without repeats.
fn handles_of(owners: &[Handle], idx: &[usize]) -> Vec<Handle> {
    let mut hs: Vec<Handle> = idx.iter().filter_map(|&i| owners.get(i).copied()).collect();
    hs.sort_unstable();
    hs.dedup();
    hs
}

/// Closed loops of entities that are closed curves (for islands and "select objects").
pub(super) fn closed_loop(d: &Drawing, e: &Entity) -> Option<Vec<PolyVertex>> {
    match &e.kind {
        EntityKind::Circle(c) => {
            let ctr = c.center.xy();
            Some(vec![PolyVertex::with_bulge(ctr - Vec2::X * c.radius, 1.0), PolyVertex::with_bulge(ctr + Vec2::X * c.radius, 1.0)])
        }
        EntityKind::LwPolyline(p) if p.closed || p.vertices.first().zip(p.vertices.last()).is_some_and(|(a, b)| a.p.near(b.p, 1e-9)) => {
            Some(p.vertices.clone())
        }
        EntityKind::Ellipse(el) => {
            let ge = cadcraft_geom::Ellipse { center: el.center.xy(), major: el.major.xy(), ratio: el.ratio, start: el.start, end: el.end };
            if !ge.is_full() {
                return None;
            }
            let mut pts = Vec::new();
            ge.tessellate(el.major.xy().len() * 1e-3, &mut pts);
            pts.pop();
            Some(pts.into_iter().map(PolyVertex::new).collect())
        }
        EntityKind::Spline(sp) if sp.closed => Some(sp.tessellate(1e-3).into_iter().map(PolyVertex::new).collect()),
        _ => {
            let _ = d;
            None
        }
    }
}

/// Open curves that can make up an island together (a square drawn as four LINEs, two ARCs
/// forming a circle, the inner lines of multiline walls around a room). Closed objects are
/// islands on their own (see `closed_loop`).
pub(super) fn island_curve(d: &Drawing, e: &Entity) -> bool {
    matches!(
        e.kind,
        EntityKind::Line(_)
            | EntityKind::Arc(_)
            | EntityKind::Ellipse(_)
            | EntityKind::LwPolyline(_)
            | EntityKind::Polyline3d(_)
            | EntityKind::Spline(_)
            | EntityKind::MLine(_)
    ) && closed_loop(d, e).is_none()
}

/// HPGAPTOL: the widest gap between curve ends that still closes a boundary (0–5000).
pub(super) fn gap_tolerance(d: &Drawing) -> f64 {
    let g = d.header.f64("HPGAPTOL", 0.0);
    if g.is_finite() { g.clamp(0.0, 5000.0) } else { 0.0 }
}

/// Boundary loops (outer + islands) around an internal point.
pub(crate) fn loops_at(s: &Session, p: Vec2) -> Result<Vec<HatchLoop>> {
    loops_at_in(s, p, None, true, false)
}

/// True when `q` is within `eps` of an edge of the closed outline `poly`.
fn on_outline(poly: &[Vec2], q: Vec2, eps: f64) -> bool {
    let n = poly.len();
    (0..n).any(|i| {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let ab = b - a;
        let t = if ab.len2() > 0.0 { ((q - a).dot(ab) / ab.len2()).clamp(0.0, 1.0) } else { 0.0 };
        q.dist(a + ab * t) <= eps
    })
}

/// How close points must be to meet when a boundary is traced, in a space with extents `ext`.
fn trace_tol(ext: Bounds2) -> f64 {
    ((ext.width() + ext.height()) * 1e-9).max(1e-9)
}

enum IslandCurve {
    None,
    Circle(cadcraft_geom::Circle),
    Ellipse(cadcraft_geom::Ellipse),
    Spline(cadcraft_geom::Spline),
}

struct IslandCandidate {
    loop_: HatchLoop,
    /// The loop's vertices without those that only split a straight edge, joined once for the
    /// comparisons against the other candidates.
    joined: Vec<PolyVertex>,
    curve: IslandCurve,
    from_region: bool,
}

impl IslandCandidate {
    fn new(loop_: HatchLoop, curve: IslandCurve, from_region: bool, tol: f64) -> Self {
        let joined = join_collinear(&loop_.vertices, tol);
        IslandCandidate { loop_, joined, curve, from_region }
    }
}

fn entity_island_curve(e: &Entity) -> IslandCurve {
    match &e.kind {
        EntityKind::Circle(c) => IslandCurve::Circle(cadcraft_geom::Circle::new(c.center.xy(), c.radius)),
        EntityKind::Ellipse(el) => {
            let ge = cadcraft_geom::Ellipse { center: el.center.xy(), major: el.major.xy(), ratio: el.ratio, start: el.start, end: el.end };
            if ge.is_full() { IslandCurve::Ellipse(ge) } else { IslandCurve::None }
        }
        EntityKind::Spline(sp) if sp.closed => IslandCurve::Spline(sp.clone()),
        _ => IslandCurve::None,
    }
}

/// If every segment of `vs` is a circular arc on the same circle forming one full turn, returns
/// that circle.
fn loop_circle(vs: &[PolyVertex], tol: f64) -> Option<cadcraft_geom::Circle> {
    if vs.len() < 2 || vs.iter().any(|v| v.bulge == 0.0 || !v.p.is_finite() || !v.bulge.is_finite()) {
        return None;
    }
    let n = vs.len();
    let mut center = Vec2::ZERO;
    let mut radius = 0.0;
    let mut ccw = false;
    let mut total_sweep = 0.0;
    for i in 0..n {
        let a = vs.get(i)?;
        let b = vs.get((i + 1) % n)?;
        let (arc, arc_ccw) = cadcraft_geom::bulge_to_arc(a.p, b.p, a.bulge)?;
        if !arc.center.is_finite() || !arc.radius.is_finite() || arc.radius <= tol {
            return None;
        }
        if i == 0 {
            center = arc.center;
            radius = arc.radius;
            ccw = arc_ccw;
        } else if arc_ccw != ccw || !arc.center.near(center, tol * 4.0) || (arc.radius - radius).abs() > tol * 4.0 {
            return None;
        }
        total_sweep += arc.sweep();
    }
    ((total_sweep - std::f64::consts::TAU).abs() <= 1e-4).then(|| cadcraft_geom::Circle::new(center, radius))
}

fn same_circle(a: &cadcraft_geom::Circle, b: &cadcraft_geom::Circle, eps: f64) -> bool {
    a.center.near(b.center, eps) && (a.radius - b.radius).abs() <= eps
}

/// Shortest Euclidean distance from `q` to the full ellipse `el`.
fn ellipse_dist(el: &cadcraft_geom::Ellipse, q: Vec2) -> f64 {
    let ma = el.major.len();
    let mb = ma * el.ratio;
    if !q.is_finite() || !el.center.is_finite() || !el.major.is_finite() || !el.ratio.is_finite() || ma <= 1e-12 || mb <= 1e-12 {
        return f64::INFINITY;
    }
    let ux = el.major / ma;
    let uy = ux.perp();
    let d = q - el.center;
    let (px, py) = (d.dot(ux), d.dot(uy));
    if px == 0.0 && py == 0.0 {
        return ma.min(mb);
    }
    let mut t = (py / mb).atan2(px / ma);
    let dist2 = |angle: f64| {
        let (s, c) = angle.sin_cos();
        let ex = ma * c - px;
        let ey = mb * s - py;
        ex * ex + ey * ey
    };
    let mut best = dist2(t);
    for _ in 0..3 {
        let (s, c) = t.sin_cos();
        let ex = ma * c - px;
        let ey = mb * s - py;
        let g1 = -ma * s * ex + mb * c * ey;
        let g2 = ma * ma * s * s + mb * mb * c * c - ma * c * ex - mb * s * ey;
        if g2 <= 1e-24 {
            break;
        }
        let nt = t - g1 / g2;
        let nd2 = dist2(nt);
        if nd2 < best {
            t = nt;
            best = nd2;
        } else {
            break;
        }
    }
    best.sqrt()
}

fn same_ellipse(a: &cadcraft_geom::Ellipse, b: &cadcraft_geom::Ellipse, eps: f64) -> bool {
    let ma_a = a.major.len();
    let mb_a = ma_a * a.ratio;
    let ma_b = b.major.len();
    let mb_b = ma_b * b.ratio;
    if !a.center.near(b.center, eps) || (ma_a - ma_b).abs() > eps || (mb_a - mb_b).abs() > eps {
        return false;
    }
    [0.0, std::f64::consts::FRAC_PI_2, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2]
        .into_iter()
        .all(|t| ellipse_dist(b, a.at_param(t)) <= eps && ellipse_dist(a, b.at_param(t)) <= eps)
}

fn wrap_pi(mut a: f64) -> f64 {
    while a <= -std::f64::consts::PI {
        a += std::f64::consts::TAU;
    }
    while a > std::f64::consts::PI {
        a -= std::f64::consts::TAU;
    }
    a
}

fn poly_approximates_circle(poly: &[PolyVertex], c: &cadcraft_geom::Circle, vertex_eps: f64, chord_eps: f64) -> bool {
    if poly.len() < 8
        || !c.center.is_finite()
        || !c.radius.is_finite()
        || c.radius <= vertex_eps
        || poly.iter().any(|v| v.bulge != 0.0 || !v.p.is_finite())
    {
        return false;
    }
    let n = poly.len();
    let mut dir = 0.0_f64;
    let mut sum = 0.0;
    let mut edges = 0usize;
    for i in 0..n {
        let (Some(va), Some(vb)) = (poly.get(i), poly.get((i + 1) % n)) else { return false };
        let (a, b) = (va.p, vb.p);
        if (a.dist(c.center) - c.radius).abs() > vertex_eps {
            return false;
        }
        if a.near(b, vertex_eps) {
            continue;
        }
        if (a.mid(b).dist(c.center) - c.radius).abs() > chord_eps {
            return false;
        }
        let (ra, rb) = (a - c.center, b - c.center);
        let dt = ra.cross(rb).atan2(ra.dot(rb));
        if dt.abs() > std::f64::consts::FRAC_PI_4 + 1e-3 || (dir != 0.0 && dt * dir <= 0.0) {
            return false;
        }
        if dir == 0.0 && dt != 0.0 {
            dir = dt.signum();
        }
        sum += dt;
        edges += 1;
    }
    edges >= 8 && (sum.abs() - std::f64::consts::TAU).abs() <= 1e-3
}

fn poly_approximates_ellipse(poly: &[PolyVertex], el: &cadcraft_geom::Ellipse, vertex_eps: f64, chord_eps: f64) -> bool {
    let ma = el.major.len();
    if poly.len() < 8
        || !el.center.is_finite()
        || !el.major.is_finite()
        || !el.ratio.is_finite()
        || ma <= 1e-12
        || el.ratio <= 1e-12
        || poly.iter().any(|v| v.bulge != 0.0 || !v.p.is_finite())
    {
        return false;
    }
    let n = poly.len();
    let mut dir = 0.0_f64;
    let mut sum = 0.0;
    let mut edges = 0usize;
    for i in 0..n {
        let (Some(va), Some(vb)) = (poly.get(i), poly.get((i + 1) % n)) else { return false };
        let (a, b) = (va.p, vb.p);
        if ellipse_dist(el, a) > vertex_eps {
            return false;
        }
        if a.near(b, vertex_eps) {
            continue;
        }
        if ellipse_dist(el, a.mid(b)) > chord_eps {
            return false;
        }
        let dt = wrap_pi(el.param_of(b) - el.param_of(a));
        if dt.abs() > std::f64::consts::FRAC_PI_4 + 1e-3 || (dir != 0.0 && dt * dir <= 0.0) {
            return false;
        }
        if dir == 0.0 && dt != 0.0 {
            dir = dt.signum();
        }
        sum += dt;
        edges += 1;
    }
    edges >= 8 && (sum.abs() - std::f64::consts::TAU).abs() <= 1e-3
}

fn spline_samples(sp: &cadcraft_geom::Spline) -> Vec<(f64, Vec2)> {
    let Some(knots) = sp.knots.get(sp.degree..=sp.control.len()) else { return Vec::new() };
    let spans: Vec<(f64, f64)> = knots.windows(2).filter_map(|w| (w[1] > w[0]).then_some((w[0], w[1]))).collect();
    if spans.is_empty() {
        return Vec::new();
    }
    let sub = (256 / spans.len().max(1)).clamp(4, 32);
    let mut out = Vec::with_capacity(spans.len().saturating_mul(sub).min(2048) + 1);
    for (a, b) in spans {
        if out.len() + sub > 2048 {
            break;
        }
        for k in 0..sub {
            let t = a + (b - a) * (k as f64 / sub as f64);
            out.push((t, sp.eval(t)));
        }
    }
    let (_, hi) = sp.domain();
    out.push((hi, sp.eval(hi)));
    out
}

fn spline_dist(sp: &cadcraft_geom::Spline, samples: &[(f64, Vec2)], q: Vec2) -> f64 {
    let mut best_i = 0usize;
    let mut best_d2 = f64::INFINITY;
    for (i, w) in samples.windows(2).enumerate() {
        let [(_, a), (_, b)] = w else { continue };
        let ab = *b - *a;
        let t = if ab.len2() > 0.0 { ((q - *a).dot(ab) / ab.len2()).clamp(0.0, 1.0) } else { 0.0 };
        let d2 = (q - (*a + ab * t)).len2();
        if d2 < best_d2 {
            best_d2 = d2;
            best_i = i;
        }
    }
    let (Some(&(mut lo, _)), Some(&(mut hi, _))) = (samples.get(best_i.saturating_sub(1)), samples.get((best_i + 2).min(samples.len() - 1))) else {
        return best_d2.sqrt();
    };
    let phi = 0.5 * (5.0_f64.sqrt() - 1.0);
    let mut x1 = hi - phi * (hi - lo);
    let mut x2 = lo + phi * (hi - lo);
    let mut f1 = (sp.eval(x1) - q).len2();
    let mut f2 = (sp.eval(x2) - q).len2();
    let mut min_d2 = best_d2.min(f1).min(f2);
    for _ in 0..36 {
        if f1 < f2 {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = hi - phi * (hi - lo);
            f1 = (sp.eval(x1) - q).len2();
            min_d2 = min_d2.min(f1);
        } else {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = lo + phi * (hi - lo);
            f2 = (sp.eval(x2) - q).len2();
            min_d2 = min_d2.min(f2);
        }
    }
    min_d2.sqrt()
}

fn poly_approximates_spline(poly: &[PolyVertex], sp: &cadcraft_geom::Spline, vertex_eps: f64, chord_eps: f64) -> bool {
    if !sp.is_valid() || poly.len() < 3 || poly.iter().any(|v| v.bulge != 0.0 || !v.p.is_finite()) {
        return false;
    }
    let poly_pts: Vec<Vec2> = poly.iter().map(|v| v.p).collect();
    let pb = Bounds2::from_points(poly_pts.iter().copied());
    let sb = sp.bounds();
    if pb.is_empty() || sb.is_empty() || pb.min.dist(sb.min) > chord_eps || pb.max.dist(sb.max) > chord_eps {
        return false;
    }
    let samples = spline_samples(sp);
    if samples.len() < 2 || poly_pts.len().saturating_mul(samples.len()) > 4_000_000 {
        return false;
    }
    let n = poly_pts.len();
    for i in 0..n {
        let (Some(&a), Some(&b)) = (poly_pts.get(i), poly_pts.get((i + 1) % n)) else { return false };
        if spline_dist(sp, &samples, a) > vertex_eps || spline_dist(sp, &samples, a.mid(b)) > chord_eps {
            return false;
        }
    }
    samples.iter().all(|&(_, p)| on_outline(&poly_pts, p, chord_eps))
}

fn same_island(a: &IslandCandidate, b: &IslandCandidate, tol: f64, ftol: f64) -> bool {
    let (ja, jb) = (&a.joined, &b.joined);
    if same_vertices_within(ja, jb, tol) {
        return true;
    }
    let vertex_eps = tol * 4.0;
    match (&a.curve, &b.curve) {
        (IslandCurve::Circle(ca), IslandCurve::Circle(cb)) => same_circle(ca, cb, vertex_eps),
        (IslandCurve::Ellipse(ea), IslandCurve::Ellipse(eb)) => same_ellipse(ea, eb, vertex_eps),
        (IslandCurve::Ellipse(el), IslandCurve::Circle(c)) | (IslandCurve::Circle(c), IslandCurve::Ellipse(el)) => {
            let ma = el.major.len();
            let mb = ma * el.ratio;
            el.center.near(c.center, vertex_eps) && (ma - c.radius).abs() <= vertex_eps && (mb - c.radius).abs() <= vertex_eps
        }
        (IslandCurve::Circle(c), IslandCurve::None) => poly_approximates_circle(jb, c, vertex_eps, (c.radius * 1e-3).max(ftol) * 2.0),
        (IslandCurve::None, IslandCurve::Circle(c)) => poly_approximates_circle(ja, c, vertex_eps, (c.radius * 1e-3).max(ftol) * 2.0),
        (IslandCurve::Ellipse(el), IslandCurve::None) => poly_approximates_ellipse(jb, el, vertex_eps, (el.major.len() * 1e-3).max(ftol) * 2.0),
        (IslandCurve::None, IslandCurve::Ellipse(el)) => poly_approximates_ellipse(ja, el, vertex_eps, (el.major.len() * 1e-3).max(ftol) * 2.0),
        (IslandCurve::Spline(sp), IslandCurve::None) => poly_approximates_spline(jb, sp, vertex_eps, 1e-3_f64.max(ftol) * 2.0),
        (IslandCurve::None, IslandCurve::Spline(sp)) => poly_approximates_spline(ja, sp, vertex_eps, 1e-3_f64.max(ftol) * 2.0),
        _ => false,
    }
}

fn dedup_islands(candidates: Vec<IslandCandidate>, tol: f64, ftol: f64) -> Vec<HatchLoop> {
    let mut unique: Vec<IslandCandidate> = Vec::with_capacity(candidates.len());
    for c in candidates {
        if let Some(existing) = unique.iter_mut().find(|u| same_island(u, &c, tol, ftol)) {
            for s in c.loop_.sources {
                if !existing.loop_.sources.contains(&s) {
                    existing.loop_.sources.push(s);
                }
            }
            if matches!(existing.curve, IslandCurve::None) && !matches!(c.curve, IslandCurve::None) {
                existing.curve = c.curve;
            }
            if existing.from_region && !c.from_region {
                existing.loop_.vertices = c.loop_.vertices;
                existing.joined = c.joined;
                existing.from_region = false;
            }
        } else {
            unique.push(c);
        }
    }
    unique.into_iter().map(|c| c.loop_).collect()
}

pub(super) fn loops_at_in(s: &Session, p: Vec2, only: Option<&HashSet<Handle>>, islands: bool, merge_crossing: bool) -> Result<Vec<HatchLoop>> {
    let d = s.doc()?;
    let space = s.space();
    let frozen = s.viewport_frozen();
    let ext = candidate_extents(d, &space, frozen, only, Some(p));
    let tol = trace_tol(ext);
    let outlines = outlines(d, &space, frozen, only, ext);
    let ftol = outlines.ftol;
    // Only the curves around the point are searched (#1014).
    let near = window::boundary_near(&outlines, p, tol, gap_tolerance(d), window::radii(ext.width() + ext.height()))?;
    let (owners, pieces) = (near.owners(&outlines), near.pieces(&outlines));
    let found = near.boundary;
    let outer = found.outer;
    let ob = Bounds2::from_points(outer.iter().copied());
    let sources = handles_of(&owners, &found.outer_sources);
    // The traced outline is flattened: circular runs become arcs again (#1167).
    let mut loops =
        vec![HatchLoop { vertices: arcs::with_arcs(&outer, &found.outer_edges, &pieces, ftol), outer: true, boundary_flags: None, sources }];
    if !islands {
        return Ok(loops);
    }
    // Islands: closed objects entirely inside the outer loop that don't contain the pick point.
    // A region's own loops are candidates too, so a boundary set holding a region keeps its holes
    // (its outer loop is the traced boundary itself, and is dropped as the same loop).
    let mut island_candidates: Vec<IslandCandidate> = Vec::new();
    if let Some(store) = d.space(&space) {
        for e in store.iter() {
            if !candidate(d, frozen, only, e) {
                continue;
            }
            let (candidates, mut entity_curve, from_region): (Vec<Vec<PolyVertex>>, Option<IslandCurve>, bool) = match &e.kind {
                // A region's loops are tested one by one: its own outer loop is the traced
                // boundary itself, and its other loops can reach past a boundary traced in one
                // of its faces. The entity-wide box is the shortcut for single-loop objects.
                EntityKind::Region(r) => (r.loops.iter().map(|l| l.vertices.clone()).collect(), None, true),
                _ => {
                    if !ob.contains_box(&entity_bounds(d, e, 0)) {
                        continue;
                    }
                    (closed_loop(d, e).into_iter().collect(), Some(entity_island_curve(e)), false)
                }
            };
            for vs in candidates {
                let lb = Bounds2::from_points(vs.iter().map(|v| v.p));
                if !ob.contains_box(&lb) {
                    continue;
                }
                let pts = Polyline { vertices: vs.clone(), closed: true }.tessellate(tol.max(lb.width() * 1e-3));
                let inside = pts.iter().all(|q| point_in_polygon(&outer, *q) || outer.iter().any(|o| o.near(*q, tol * 10.0)));
                // A copy of the outer loop lies on it: a loop just inside it (a thin strip
                // between them) has nearly the same area but is still an island. Straight edges
                // compare at tracing precision; curves also within the flattening of the outer.
                let eps = if vs.iter().any(|v| v.bulge != 0.0) { (tol * 10.0).max(ftol * 2.0) } else { tol * 10.0 };
                let same_as_outer = (cadcraft_geom::shoelace(&pts).abs() - cadcraft_geom::shoelace(&outer).abs()).abs() < tol.max(1e-6) * 1000.0
                    && pts.iter().all(|q| on_outline(&outer, *q, eps));
                if inside && !same_as_outer && !point_in_polygon(&pts, p) {
                    let curve = entity_curve
                        .take()
                        .filter(|c| !matches!(c, IslandCurve::None))
                        .unwrap_or_else(|| loop_circle(&vs, tol).map_or(IslandCurve::None, IslandCurve::Circle));
                    island_candidates.push(IslandCandidate::new(
                        HatchLoop { vertices: vs, outer: false, boundary_flags: None, sources: vec![e.handle] },
                        curve,
                        from_region,
                        tol,
                    ));
                }
            }
        }
    }
    // Islands made of separate open curves (four LINEs around a square). Groups that include a
    // closed object were handled above, object by object.
    let mut crossing_islands = Vec::new();
    for island in &found.islands {
        let open_curves = !island.sources.is_empty()
            && island.sources.iter().all(|&i| owners.get(i).and_then(|h| d.entity(*h)).is_some_and(|e| island_curve(d, e)));
        if open_curves {
            let sources = handles_of(&owners, &island.sources);
            let vs = arcs::with_arcs(&island.outline, &island.edges, &pieces, ftol);
            let curve = loop_circle(&vs, tol).map_or(IslandCurve::None, IslandCurve::Circle);
            island_candidates.push(IslandCandidate::new(HatchLoop { vertices: vs, outer: false, boundary_flags: None, sources }, curve, false, tol));
        } else if merge_crossing {
            crossing_islands.push(island);
        }
    }
    let mut island_loops = dedup_islands(island_candidates, tol, ftol);
    if merge_crossing && !crossing_islands.is_empty() {
        let pad = ftol * 4.0 + tol * 10.0;
        let mut merged = vec![false; island_loops.len()];
        let mut replacements = Vec::new();
        for island in crossing_islands {
            let ih: HashSet<Handle> = handles_of(&owners, &island.sources).into_iter().collect();
            if ih.is_empty() {
                continue;
            }
            let ib = Bounds2::from_points(island.outline.iter().copied()).expand(pad);
            let matched: Vec<usize> = island_loops
                .iter()
                .enumerate()
                .filter(|(idx, l)| {
                    if merged[*idx] || !l.sources.iter().any(|h| ih.contains(h)) {
                        return false;
                    }
                    let poly = Polyline { vertices: l.vertices.clone(), closed: true };
                    // Part of the island only when it lies on the island's traced outline: a loop
                    // strictly inside it (the hole of a region) is its own island, nested.
                    ib.contains_box(&poly.bounds()) && poly.tessellate(ftol).iter().any(|q| on_outline(&island.outline, *q, pad))
                })
                .map(|(idx, _)| idx)
                .collect();
            if matched.len() >= 2 {
                for idx in matched {
                    merged[idx] = true;
                }
                replacements.push(HatchLoop {
                    vertices: arcs::with_arcs(&island.outline, &island.edges, &pieces, ftol),
                    outer: false,
                    boundary_flags: None,
                    sources: handles_of(&owners, &island.sources),
                });
            }
        }
        if !replacements.is_empty() {
            let mut idx = 0;
            island_loops.retain(|_| {
                let keep = !merged[idx];
                idx += 1;
                keep
            });
            island_loops.extend(replacements);
        }
    }
    loops.extend(island_loops);
    Ok(loops)
}

pub(crate) fn loops_from_handles(s: &Session, hs: &[Handle]) -> Result<Vec<HatchLoop>> {
    let d = s.doc()?;
    let mut loops = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // An object selected twice is one boundary.
    for h in hs.iter().filter(|h| seen.insert(**h)) {
        if let Some(vs) = d.entity(*h).and_then(|e| closed_loop(d, e)) {
            loops.push(HatchLoop { vertices: vs, outer: loops.is_empty(), boundary_flags: None, sources: vec![*h] });
        }
    }
    if loops.is_empty() {
        return Err(EngineError::Other("No closed boundary objects selected.".into()));
    }
    Ok(loops)
}

/// How closely two boundary loops must match to be the same loop.
const LOOP_EPS: f64 = 1e-6;

/// The loop's vertices without those that only split a straight edge: what [`same_joined`]
/// compares. Join each loop once, then compare the results pair by pair.
pub(super) fn joined_vertices(l: &HatchLoop) -> Vec<PolyVertex> {
    join_collinear(&l.vertices, LOOP_EPS)
}

/// True when two loops joined by [`joined_vertices`] have the same vertex sequence (ignoring
/// cyclic shift and winding order). Loops with different vertex counts differ at once.
pub(super) fn same_joined(a: &[PolyVertex], b: &[PolyVertex]) -> bool {
    same_vertices_within(a, b, LOOP_EPS)
}

/// True when two vertex loops match within `eps` (ignoring cyclic shift and winding order).
fn same_vertices_within(a: &[PolyVertex], b: &[PolyVertex], eps: f64) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let n = a.len();
    if n == 0 {
        return true;
    }
    let near = |v1: &PolyVertex, v2: &PolyVertex| v1.p.near(v2.p, eps) && (v1.bulge - v2.bulge).abs() < 1e-6;
    (0..n).any(|k| (0..n).all(|i| near(&a[i], &b[(i + k) % n])))
        || (0..n).any(|k| {
            (0..n).all(|i| {
                let j = (k + n - (i % n)) % n;
                let prev_j = (j + n - 1) % n;
                a[i].p.near(b[j].p, eps) && (a[i].bulge + b[prev_j].bulge).abs() < 1e-6
            })
        })
}

/// Deduplicate boundary loops that describe the same boundary in the same role. A loop that is
/// one pick's outer loop and another's island (a pick inside a circle and one around it) stays
/// twice: merged, the island would be gone and the even-odd fill would leave the circle empty.
pub(super) fn dedup_loops(loops: &mut Vec<HatchLoop>) {
    let mut unique: Vec<HatchLoop> = Vec::with_capacity(loops.len());
    let mut joined: Vec<Vec<PolyVertex>> = Vec::with_capacity(loops.len());
    for l in loops.drain(..) {
        let jl = joined_vertices(&l);
        if let Some(i) = unique.iter().zip(&joined).position(|(u, ju)| u.outer == l.outer && same_joined(ju, &jl)) {
            for s in l.sources {
                if !unique[i].sources.contains(&s) {
                    unique[i].sources.push(s);
                }
            }
        } else {
            unique.push(l);
            joined.push(jl);
        }
    }
    *loops = unique;
}

/// The closed loop `vs` without vertices that only split a straight edge (within `eps` of
/// the line between their neighbours, and between them). Checks each vertex against its
/// current neighbours, going back to the one before after a removal, in linear time.
pub(super) fn join_collinear(vs: &[PolyVertex], eps: f64) -> Vec<PolyVertex> {
    let n = vs.len();
    if n <= 3 {
        return vs.to_vec();
    }
    let mut prev: Vec<usize> = (0..n).map(|i| (i + n - 1) % n).collect();
    let mut next: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
    let mut gone = vec![false; n];
    let mut alive = n;
    let mut i = 0;
    while i < n && alive > 3 {
        if gone[i] {
            i += 1;
            continue;
        }
        let (p, q) = (prev[i], next[i]);
        let (before, cur, after) = (vs[p], vs[i], vs[q]);
        let ab = after.p - before.p;
        let t = if ab.len2() > 0.0 { (cur.p - before.p).dot(ab) / ab.len2() } else { -1.0 };
        if before.bulge == 0.0 && cur.bulge == 0.0 && (0.0..=1.0).contains(&t) && cur.p.dist(before.p + ab * t) <= eps {
            gone[i] = true;
            alive -= 1;
            next[p] = q;
            prev[q] = p;
            // The vertex before it has a new neighbour: look at it again.
            i = if p < i { p } else { i + 1 };
        } else {
            i += 1;
        }
    }
    vs.iter().zip(&gone).filter(|(_, g)| !**g).map(|(v, _)| *v).collect()
}
