//! Read-only boundary geometry for picking, editing and associative refills.
//! Callers choose the candidate entities and consume the loops.
use super::arcs;
use crate::{EngineError, Result, Session};
use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, HatchLoop, entity_bounds};
use cadcraft_geom::{Bounds2, PolyVertex, Polyline, Vec2, point_in_polygon, region};

/// The tolerance curves are flattened with for boundary tracing, in a space with extents `ext`.
pub(super) fn outline_tol(ext: Bounds2) -> f64 {
    (ext.width() + ext.height()).max(1e-9) / 20000.0
}

/// Region operations return indices into the flattened polylines. Keep their source
/// handles and exact curves in the same order for association and arc reconstruction.
pub(super) struct Trace {
    polys: Vec<Vec<Vec2>>,
    owners: Vec<Handle>,
    pieces: Vec<Option<arcs::Piece>>,
    flatten: f64,
    snap: f64,
    gap: f64,
}

impl Trace {
    pub(super) fn new<'a>(d: &Drawing, ext: Bounds2, entities: impl Iterator<Item = &'a Entity>) -> Self {
        let flatten = outline_tol(ext);
        let snap = ((ext.width() + ext.height()) * 1e-9).max(1e-9);
        let mut polys = Vec::new();
        let mut owners = Vec::new();
        let mut pieces = Vec::new();
        for e in entities {
            let curves = object_polys(d, e, flatten, ext);
            owners.extend(std::iter::repeat_n(e.handle, curves.len()));
            pieces.extend(arcs::pieces_of(e, curves.len()));
            polys.extend(curves);
        }
        // A line ending on a true curve (e.g. an ellipse) can stop short of its chords.
        let polys = region::snap_ends(&polys, flatten, snap);
        Self { polys, owners, pieces, flatten, snap, gap: gap_tolerance(d) }
    }

    fn vertices(&self, pts: &[Vec2], edges: &[Option<usize>]) -> Vec<PolyVertex> {
        arcs::with_arcs(pts, edges, &self.pieces, self.flatten)
    }

    /// Follow the old face when possible, falling back to the outline of its sources.
    pub(super) fn retrace(&self, inside: Option<Vec2>) -> Option<Vec<PolyVertex>> {
        let (pts, edges) = inside
            .and_then(|p| region::enclosing_loop_edges_gap(&self.polys, p, self.snap, self.gap))
            .or_else(|| region::outline_edges(&self.polys, self.snap, self.gap))?;
        Some(self.vertices(&pts, &edges))
    }
}

/// An object's outline as polylines (tolerance `tol`), infinite lines clipped to a generous
/// box around the extents `ext`.
fn object_polys(d: &Drawing, e: &Entity, tol: f64, ext: Bounds2) -> Vec<Vec<Vec2>> {
    let mut polys = crate::select::hit_polylines(d, e, tol);
    if matches!(e.kind, EntityKind::XLine(_) | EntityKind::Ray(_)) {
        let r = (ext.width() + ext.height()).max(1.0) * 4.0;
        for pl in &mut polys {
            if let [a, b] = pl.as_slice() {
                let m = a.mid(*b);
                let dir = (*b - *a).normalized();
                *pl = vec![m - dir * r, m + dir * r];
            }
        }
    }
    polys
}

/// The objects behind input polylines (indices into `owners`), without repeats.
fn handles_of(owners: &[Handle], idx: &[usize]) -> Vec<Handle> {
    let mut hs: Vec<Handle> = idx.iter().filter_map(|&i| owners.get(i).copied()).collect();
    hs.sort_unstable();
    hs.dedup();
    hs
}

/// Closed loops of entities that are closed curves (for islands and "select objects").
pub(super) fn closed_loop(e: &Entity) -> Option<Vec<PolyVertex>> {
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
        _ => None,
    }
}

/// Open curves that can make up an island together (a square drawn as four LINEs, two ARCs
/// forming a circle, the inner lines of multiline walls around a room). Closed objects are
/// islands on their own (see `closed_loop`).
fn island_curve(e: &Entity) -> bool {
    matches!(
        e.kind,
        EntityKind::Line(_)
            | EntityKind::Arc(_)
            | EntityKind::Ellipse(_)
            | EntityKind::LwPolyline(_)
            | EntityKind::Polyline3d(_)
            | EntityKind::Spline(_)
            | EntityKind::MLine(_)
    ) && closed_loop(e).is_none()
}

/// HPGAPTOL: the widest gap between curve ends that still closes a boundary (0–5000).
fn gap_tolerance(d: &Drawing) -> f64 {
    let g = d.header.f64("HPGAPTOL", 0.0);
    if g.is_finite() { g.clamp(0.0, 5000.0) } else { 0.0 }
}

/// Boundary loops (outer + islands) around an internal point.
pub(super) fn loops_at(s: &Session, p: Vec2) -> Result<Vec<HatchLoop>> {
    let d = s.doc()?;
    let space = s.space();
    let candidates = d.space(&space).into_iter().flat_map(|store| store.iter()).map(|e| e.as_ref()).filter(|e| {
        d.is_visible(e) && !matches!(e.kind, EntityKind::Hatch(_) | EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Dimension(_))
    });
    let trace = Trace::new(d, d.extents(&space), candidates);
    let tol = trace.snap;
    let owners = &trace.owners;
    let found =
        region::boundary_at_gap(&trace.polys, p, tol, trace.gap).ok_or_else(|| EngineError::Other("Valid hatch boundary not found.".into()))?;
    let outer = found.outer;
    let ob = Bounds2::from_points(outer.iter().copied());
    let sources = handles_of(owners, &found.outer_sources);
    let outer_area = cadcraft_geom::shoelace(&outer).abs();
    // The traced outline is flattened: circular runs become arcs again (#1167).
    let mut loops = vec![HatchLoop { vertices: trace.vertices(&outer, &found.outer_edges), outer: true, boundary_flags: None, sources }];
    // Islands: closed objects entirely inside the outer loop that don't contain the pick point.
    if let Some(store) = d.space(&space) {
        for e in store.iter() {
            if !d.is_visible(e) {
                continue;
            }
            let eb = entity_bounds(d, e, 0);
            if !ob.contains_box(&eb) {
                continue;
            }
            if let Some(vs) = closed_loop(e) {
                let pts = Polyline { vertices: vs.clone(), closed: true }.tessellate(tol.max(eb.width() * 1e-3));
                let inside = pts.iter().all(|q| point_in_polygon(&outer, *q) || outer.iter().any(|o| o.near(*q, tol * 10.0)));
                let same_as_outer = (cadcraft_geom::shoelace(&pts).abs() - outer_area).abs() < tol.max(1e-6) * 1000.0;
                if inside && !same_as_outer && !point_in_polygon(&pts, p) {
                    loops.push(HatchLoop { vertices: vs, outer: false, boundary_flags: None, sources: vec![e.handle] });
                }
            }
        }
    }
    // Islands made of separate open curves (four LINEs around a square). Groups that include a
    // closed object were handled above, object by object.
    for island in found.islands {
        let open_curves =
            !island.sources.is_empty() && island.sources.iter().all(|&i| owners.get(i).and_then(|h| d.entity(*h)).is_some_and(|e| island_curve(e)));
        if open_curves {
            let sources = handles_of(owners, &island.sources);
            loops.push(HatchLoop { vertices: trace.vertices(&island.outline, &island.edges), outer: false, boundary_flags: None, sources });
        }
    }
    Ok(loops)
}

pub(super) fn loops_from_handles(s: &Session, hs: &[Handle]) -> Result<Vec<HatchLoop>> {
    let d = s.doc()?;
    let mut loops = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // An object selected twice is one boundary.
    for h in hs.iter().filter(|h| seen.insert(**h)) {
        if let Some(vs) = d.entity(*h).and_then(|e| closed_loop(e)) {
            loops.push(HatchLoop { vertices: vs, outer: loops.is_empty(), boundary_flags: None, sources: vec![*h] });
        }
    }
    if loops.is_empty() {
        return Err(EngineError::Other("No closed boundary objects selected.".into()));
    }
    Ok(loops)
}

/// True when two loops have the same vertex sequence (ignoring cyclic shift and winding order).
pub(super) fn same_loop(a: &HatchLoop, b: &HatchLoop) -> bool {
    if a.vertices.len() != b.vertices.len() {
        return false;
    }
    let n = a.vertices.len();
    if n == 0 {
        return true;
    }
    let near = |v1: &PolyVertex, v2: &PolyVertex| v1.p.near(v2.p, 1e-6) && (v1.bulge - v2.bulge).abs() < 1e-6;
    (0..n).any(|k| (0..n).all(|i| near(&a.vertices[i], &b.vertices[(i + k) % n])))
        || (0..n).any(|k| {
            (0..n).all(|i| {
                let j = (k + n - (i % n)) % n;
                let prev_j = (j + n - 1) % n;
                a.vertices[i].p.near(b.vertices[j].p, 1e-6) && (a.vertices[i].bulge + b.vertices[prev_j].bulge).abs() < 1e-6
            })
        })
}

/// Deduplicate boundary loops that describe the same boundary in the same role. A loop that is
/// one pick's outer loop and another's island (a pick inside a circle and one around it) stays
/// twice: merged, the island would be gone and the even-odd fill would leave the circle empty.
pub(super) fn dedup_loops(loops: &mut Vec<HatchLoop>) {
    let mut unique: Vec<HatchLoop> = Vec::with_capacity(loops.len());
    for l in loops.drain(..) {
        if let Some(existing) = unique.iter_mut().find(|u| u.outer == l.outer && same_loop(u, &l)) {
            for s in l.sources {
                if !existing.sources.contains(&s) {
                    existing.sources.push(s);
                }
            }
        } else {
            unique.push(l);
        }
    }
    *loops = unique;
}
