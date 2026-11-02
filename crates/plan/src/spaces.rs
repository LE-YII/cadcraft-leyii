//! Finding the rooms a plan encloses, and giving each one a name.
//!
//! A room is the free area inside the walls. The walls are rasterised to a mask at a scale where
//! the thinnest wall is a few pixels wide, a flood fill labels the free pixels, and each label's
//! boundary is traced and simplified. A wall with a doorway is still a wall: the fill stays
//! inside because the doors are drawn as leaves and arcs, which also block the fill.
//!
//! The result is what lets an agent talk about rooms by id: `S1`, `S2`… — and lets a later
//! construction-drawing step place fixtures, notes and schedules by room rather than by
//! coordinates.

use std::collections::{BTreeMap, VecDeque};

use cadcraft_geom::{Bounds2, Vec2, point_in_polygon};

use crate::model::{Plan, Space, polygon_area, polygon_centroid};

/// How to find the rooms.
#[derive(Clone, Debug)]
pub struct SpaceOptions {
    /// Millimetres per mask pixel. Smaller is more precise and slower; 20 mm keeps a 100 mm wall
    /// five pixels wide.
    pub resolution: f64,
    /// The smallest room kept, in m². Below this a gap between walls is a shaft or a mistake.
    pub min_area: f64,
    /// Grow the walls by this many mask pixels before filling, so a hairline gap between two
    /// strokes does not leak two rooms into one.
    pub close_pixels: u32,
    /// Seed points to label rooms by hand (a point inside each room). Empty: every room found.
    pub seeds: Vec<Vec2>,
    /// The most rooms one plan may have: a plan with more is a decoding accident.
    pub max_rooms: usize,
}

impl Default for SpaceOptions {
    fn default() -> Self {
        SpaceOptions { resolution: 20.0, min_area: 0.5, close_pixels: 1, seeds: Vec::new(), max_rooms: 200 }
    }
}

/// Find the plan's rooms; `spaces` replaces the plan's list and returns it.
///
/// An existing space with the same seed point keeps its name, so re-running detection after an
/// edit does not lose the names an agent or a user gave.
pub fn detect(plan: &mut Plan, opts: &SpaceOptions) -> Vec<Space> {
    let found = rooms(plan, opts);
    let mut named: BTreeMap<String, String> = plan.spaces.iter().map(|s| (s.id.clone(), s.name.clone())).collect();
    let mut out = Vec::new();
    for (i, mut s) in found.into_iter().enumerate() {
        s.id = format!("S{}", i + 1);
        if let Some(old) = plan.spaces.iter().find(|o| o.seed.dist(s.seed) <= opts.resolution.max(1.0)) {
            s.name = named.remove(&old.id).unwrap_or_default();
        }
        out.push(s);
    }
    plan.spaces = out.clone();
    plan.touch();
    out
}

/// The rooms of `plan`, without changing it.
pub fn rooms(plan: &Plan, opts: &SpaceOptions) -> Vec<Space> {
    let res = opts.resolution.clamp(2.0, 500.0);
    let bounds = plan.bounds();
    if bounds.is_empty() {
        return Vec::new();
    }
    let pad = res * 8.0;
    let b = bounds.expand(pad);
    let w = ((b.width() / res).ceil() as usize).clamp(8, 4096);
    let h = ((b.height() / res).ceil() as usize).clamp(8, 4096);
    let to_px = |p: Vec2| ((p.x - b.min.x) / res, (h as f64) - (p.y - b.min.y) / res);
    let to_world = |x: usize, y: usize| Vec2::new(b.min.x + (x as f64 + 0.5) * res, b.min.y + (h as f64 - y as f64 - 0.5) * res);

    // Walls blocked, in mask pixels, grown by `close_pixels`; their ends are joined first, so a
    // room closes at the corner its walls actually make.
    let mut blocked = vec![false; w * h];
    let joined = crate::network::extend(plan);
    for wall in &joined {
        let half = wall.thickness / 2.0 + opts.close_pixels as f64 * res;
        let mut mark = |x: usize, y: usize| {
            if x < w && y < h {
                blocked[y * w + x] = true;
            }
        };
        for (a, b2) in wall.segments() {
            let dir = (b2 - a).normalized();
            let n = dir.perp();
            let len = a.dist(b2);
            // Both ends reach out by the growth, so two walls across a doorway meet: growing
            // only across the wall would leave the gap exactly as wide as it was.
            let grow = opts.close_pixels as f64 * res;
            let steps = (((len + grow * 2.0) / (res * 0.5)).ceil() as usize).clamp(1, 400_000);
            for k in 0..=steps {
                let t = -grow + (len + grow * 2.0) * k as f64 / steps as f64;
                let centre = a + dir * t;
                let across = ((half / res).ceil() as i64).clamp(0, 64);
                for o in -across..=across {
                    let q = centre + n * (o as f64 * res);
                    let (px, py) = to_px(q);
                    if px.is_finite() && py.is_finite() {
                        let (px, py) = (px.round() as i64, py.round() as i64);
                        if px >= 0 && py >= 0 {
                            mark(px as usize, py as usize);
                        }
                    }
                }
            }
        }
    }
    // The outside of the building is not a room: block beyond the extent so the fill cannot run
    // around the walls. The pad band is one pixel thick at the border already (the array edge),
    // so the fill from a border pixel tells outside from inside.
    let mut label = vec![0u32; w * h];
    let mut next = 0u32;
    let mut regions: Vec<(u32, Vec<usize>)> = Vec::new();
    for start in 0..w * h {
        if blocked[start] || label[start] != 0 {
            continue;
        }
        next += 1;
        let mut q = VecDeque::new();
        q.push_back(start);
        label[start] = next;
        let mut members = Vec::new();
        while let Some(i) = q.pop_front() {
            members.push(i);
            let x = i % w;
            let y = i / w;
            for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let nx = x as i64 + dx;
                let ny = y as i64 + dy;
                if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                    continue;
                }
                let j = ny as usize * w + nx as usize;
                if blocked[j] || label[j] != 0 {
                    continue;
                }
                label[j] = next;
                q.push_back(j);
            }
            if members.len() > w * h {
                break;
            }
        }
        if !members.is_empty() {
            regions.push((next, members));
        }
    }
    // The outside is whatever region reaches the mask's border: not a room.
    let outside: Vec<u32> = regions
        .iter()
        .filter(|(_, m)| {
            m.iter().any(|i| {
                let (x, y) = (i % w, i / w);
                x == 0 || y == 0 || x + 1 == w || y + 1 == h
            })
        })
        .map(|(id, _)| *id)
        .collect();
    let mut out = Vec::new();
    for (id, members) in regions {
        if outside.contains(&id) {
            continue;
        }
        let area_mm2 = members.len() as f64 * res * res;
        if area_mm2 / 1_000_000.0 < opts.min_area {
            continue;
        }
        let Some(poly) = boundary(&label, w, h, id, res, &b) else { continue };
        if poly.len() < 4 {
            continue;
        }
        let simplified = simplify(&poly, res * 1.5);
        let poly = if simplified.len() >= 3 { simplified } else { poly };
        let area = polygon_area(&poly).abs();
        if area / 1_000_000.0 < opts.min_area {
            continue;
        }
        // The seed is a point comfortably inside: the members' mean, checked against the polygon.
        let mean = members.iter().fold(Vec2::ZERO, |acc, i| acc + to_world(i % w, i / w)) / members.len() as f64;
        let Some(seed) = members.iter().map(|i| to_world(i % w, i / w)).find(|p| point_in_polygon(&poly, *p)).or(Some(mean)) else {
            continue;
        };
        let centroid = polygon_centroid(&poly);
        out.push(Space { id: String::new(), name: String::new(), seed, polygon: poly, centroid });
        if out.len() >= opts.max_rooms {
            break;
        }
    }
    // Hand-placed seeds narrow the result to the rooms they name.
    if !opts.seeds.is_empty() {
        out.retain(|room| opts.seeds.iter().any(|s| room.contains(*s)));
    }
    out.sort_by(|a, b| {
        // Reading order: top to bottom, then left to right.
        let ay = -a.centroid.y;
        let by = -b.centroid.y;
        ay.partial_cmp(&by).unwrap_or(std::cmp::Ordering::Equal).then(a.centroid.x.partial_cmp(&b.centroid.x).unwrap_or(std::cmp::Ordering::Equal))
    });
    out
}

/// Trace one region's outer boundary as a polygon in plan coordinates.
///
/// Every cell edge that faces a cell outside the region becomes a directed boundary edge with the
/// region on its left; chaining the edges head to tail gives the outline. This follows a
/// staircase exactly and does not depend on a walk order getting stuck at a saddle.
fn boundary(label: &[u32], w: usize, h: usize, id: u32, res: f64, b: &Bounds2) -> Option<Vec<Vec2>> {
    use std::collections::HashMap;
    let inside = |x: i64, y: i64| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && label[y as usize * w + x as usize] == id;
    // Cell (x, y) has its lower-left corner at (x, y) with y up; the mask's row 0 is the top.
    let world = |x: i64, y: i64| Vec2::new(b.min.x + x as f64 * res, b.min.y + (h as i64 - y) as f64 * res);
    let mut edges: HashMap<(i64, i64), (i64, i64)> = HashMap::new();
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            if !inside(x, y) {
                continue;
            }
            // South, east, north, west neighbours in mask rows (row 0 = top, so "south" is y+1).
            if !inside(x, y + 1) {
                edges.insert((x, y + 1), (x + 1, y + 1));
            }
            if !inside(x + 1, y) {
                edges.insert((x + 1, y + 1), (x + 1, y));
            }
            if !inside(x, y - 1) {
                edges.insert((x + 1, y), (x, y));
            }
            if !inside(x - 1, y) {
                edges.insert((x, y), (x, y + 1));
            }
        }
    }
    if edges.is_empty() {
        return None;
    }
    // Chain edges into loops and keep the longest: a room's outer boundary.
    let mut best: Vec<Vec2> = Vec::new();
    let mut visited = 0usize;
    while !edges.is_empty() && visited < 2_000_000 {
        let Some((&start, _)) = edges.iter().next() else { break };
        let mut loop_pts = Vec::new();
        let mut at = start;
        let plane = |p: (i64, i64)| world(p.0, p.1);
        loop_pts.push(plane(at));
        while let Some(next) = edges.remove(&at) {
            at = next;
            visited += 1;
            if at == start {
                break;
            }
            loop_pts.push(plane(at));
            if loop_pts.len() > 1_000_000 {
                return None;
            }
        }
        if loop_pts.len() > best.len() {
            best = loop_pts;
        }
    }
    if best.len() < 4 {
        return None;
    }
    Some(best)
}

/// Douglas–Peucker: keep the corners that matter at a wall's scale.
fn simplify(points: &[Vec2], tol: f64) -> Vec<Vec2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    if let Some(first) = keep.first_mut() {
        *first = true;
    }
    if let Some(last) = keep.last_mut() {
        *last = true;
    }
    let mut stack = vec![(0usize, points.len() - 1)];
    let mut guard = 0usize;
    while let Some((a, b)) = stack.pop() {
        guard += 1;
        if guard > 100_000 {
            break;
        }
        let (Some(p), Some(q)) = (points.get(a), points.get(b)) else { continue };
        if b <= a + 1 {
            continue;
        }
        let line = cadcraft_geom::Line::new(*p, *q);
        let mut worst = (0usize, 0.0f64);
        for (i, r) in points.iter().enumerate().take(b).skip(a + 1) {
            let d = line.dist(*r);
            if d > worst.1 {
                worst = (i, d);
            }
        }
        if worst.1 > tol {
            if let Some(k) = keep.get_mut(worst.0) {
                *k = true;
            }
            stack.push((a, worst.0));
            stack.push((worst.0, b));
        }
    }
    points.iter().zip(keep).filter_map(|(p, k)| k.then_some(*p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Wall;

    /// A 6 m × 4 m room walled on all four sides.
    fn room_plan() -> Plan {
        let mut p = Plan::new("t");
        for (i, (a, b)) in [
            (Vec2::new(0.0, 0.0), Vec2::new(6000.0, 0.0)),
            (Vec2::new(6000.0, 0.0), Vec2::new(6000.0, 4000.0)),
            (Vec2::new(6000.0, 4000.0), Vec2::new(0.0, 4000.0)),
            (Vec2::new(0.0, 4000.0), Vec2::new(0.0, 0.0)),
        ]
        .into_iter()
        .enumerate()
        {
            p.walls.push(Wall::straight(format!("W{}", i + 1), a, b, 200.0));
        }
        p
    }

    #[test]
    fn a_closed_room_is_found_with_its_area() {
        let mut p = room_plan();
        let rooms = detect(&mut p, &SpaceOptions::default());
        assert_eq!(rooms.len(), 1, "{rooms:?}");
        let area = rooms[0].area() / 1_000_000.0;
        assert!((area - 5.8 * 3.8).abs() < 0.6, "the inner area is about 22 m², got {area}");
        assert_eq!(rooms[0].id, "S1");
        assert!(rooms[0].contains(rooms[0].seed));
    }

    #[test]
    fn two_rooms_are_separated_by_a_wall() {
        let mut p = room_plan();
        p.walls.push(Wall::straight("W5", Vec2::new(3000.0, 0.0), Vec2::new(3000.0, 4000.0), 200.0));
        let rooms = detect(&mut p, &SpaceOptions::default());
        assert_eq!(rooms.len(), 2, "{rooms:?}");
        assert!(rooms[0].area() > 1000.0);
    }

    #[test]
    fn a_gap_in_a_wall_closes_with_the_growth_option() {
        let mut p = room_plan();
        // Break the bottom wall: two pieces with a 300 mm doorway between them.
        p.walls.retain(|w| w.id != "W1");
        p.walls.push(Wall::straight("W1", Vec2::new(0.0, 0.0), Vec2::new(2800.0, 0.0), 200.0));
        p.walls.push(Wall::straight("W6", Vec2::new(3100.0, 0.0), Vec2::new(6000.0, 0.0), 200.0));
        let rooms = detect(&mut p, &SpaceOptions { close_pixels: 0, ..Default::default() });
        assert!(rooms.is_empty(), "an open plan has no closed room: {rooms:?}");
        let rooms = detect(&mut p, &SpaceOptions { close_pixels: 16, ..Default::default() });
        assert_eq!(rooms.len(), 1, "{rooms:?}");
    }

    #[test]
    fn a_named_room_keeps_its_name_across_a_redetect() {
        let mut p = room_plan();
        let mut rooms = detect(&mut p, &SpaceOptions::default());
        rooms[0].name = "客厅".into();
        p.spaces = rooms;
        let rooms = detect(&mut p, &SpaceOptions::default());
        assert_eq!(rooms[0].name, "客厅");
    }

    #[test]
    fn the_outside_is_not_a_room() {
        let mut p = room_plan();
        let rooms = detect(&mut p, &SpaceOptions::default());
        assert_eq!(rooms.len(), 1);
        assert!(!rooms[0].contains(Vec2::new(-1000.0, -1000.0)));
    }

    #[test]
    fn a_seed_narrows_the_rooms() {
        let mut p = room_plan();
        p.walls.push(Wall::straight("W5", Vec2::new(3000.0, 0.0), Vec2::new(3000.0, 4000.0), 200.0));
        let rooms = detect(&mut p, &SpaceOptions { seeds: vec![Vec2::new(1000.0, 2000.0)], ..Default::default() });
        assert_eq!(rooms.len(), 1);
        assert!(rooms[0].contains(Vec2::new(1000.0, 2000.0)));
    }

    #[test]
    fn tiny_gaps_are_not_rooms() {
        let mut p = room_plan();
        // A 300 mm shaft between two walls.
        p.walls.push(Wall::straight("W5", Vec2::new(3000.0, 0.0), Vec2::new(3000.0, 4000.0), 200.0));
        p.walls.push(Wall::straight("W6", Vec2::new(3150.0, 0.0), Vec2::new(3150.0, 4000.0), 200.0));
        let rooms = detect(&mut p, &SpaceOptions { min_area: 1.0, ..Default::default() });
        assert!(rooms.iter().all(|r| r.area() > 1_000_000.0), "{:?}", rooms.iter().map(Space::area).collect::<Vec<_>>());
    }

    #[test]
    fn simplification_keeps_a_rectangle_four_corners() {
        let pts = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1000.0, 0.0),
            Vec2::new(2000.0, 0.0),
            Vec2::new(2000.0, 1000.0),
            Vec2::new(2000.0, 2000.0),
            Vec2::new(0.0, 2000.0),
        ];
        let s = simplify(&pts, 5.0);
        assert_eq!(s.len(), 4, "{s:?}");
    }
}
