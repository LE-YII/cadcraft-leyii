//! Joining walls where they meet.
//!
//! A traced plan arrives as separate wall pieces: the top wall and the left wall stop short of
//! the corner, because the drawing showed two strokes crossing rather than one wall with a
//! mitre. Drawn as they are, the corner has a notch and the rooms do not close.
//!
//! [`extend`] fixes that without touching the parameters: for each wall end it looks for another
//! wall whose centre line passes close by, and moves the end onto the crossing point. The result
//! is what [`crate::build`] draws and what [`crate::spaces`] fills, so a room closes at the
//! corner its walls actually make. The plan itself keeps the ends the user or the tracer gave.

use cadcraft_geom::{Vec2, line_line_infinite};

use crate::model::{Plan, Wall};

/// How far past a wall's end another wall's centre line may run and still be a join, as a
/// multiple of the two walls' half-thickness.
const JOIN_REACH: f64 = 1.6;

/// The plan's walls with their ends carried onto the walls they meet.
pub fn extend(plan: &Plan) -> Vec<Wall> {
    plan.walls.iter().map(|w| joined(plan, w)).collect()
}

/// A copy of `w` whose ends meet its neighbours.
pub fn joined(plan: &Plan, w: &Wall) -> Wall {
    let mut out = w.clone();
    if out.path.len() < 2 {
        return out;
    }
    let reach = w.thickness * JOIN_REACH;
    let Some(first) = out.path.first().copied() else { return out };
    let Some(last) = out.path.last().copied() else { return out };
    if let Some(p) = meet_at(plan, w, first, reach)
        && let Some(q) = out.path.first_mut()
    {
        *q = p;
    }
    if let Some(p) = meet_at(plan, w, last, reach)
        && let Some(q) = out.path.last_mut()
    {
        *q = p;
    }
    out
}

/// Where another wall's centre line crosses this wall's first segment, near `end`.
///
/// Only a crossing just past the end counts: that is a wall running on by a wall's thickness,
/// which is how a corner or a T is drawn. A crossing in the middle of the wall is an existing
/// junction the faces already pass; it is not moved.
fn meet_at(plan: &Plan, w: &Wall, end: Vec2, reach: f64) -> Option<Vec2> {
    let (a, b) = w.segments().next()?;
    let (a, b) = if end.dist(a) <= end.dist(b) { (a, b) } else { (b, a) };
    let dir = (b - a).normalized();
    let len = a.dist(b);
    let mut best: Option<(f64, Vec2)> = None;
    for other in &plan.walls {
        if other.id == w.id {
            continue;
        }
        for (c, d) in other.segments() {
            let allowance = reach + other.thickness * 0.5;
            // The other wall must reach the neighbourhood of this end, or be long enough to
            // cross it anyway (a wall drawn a little short of the corner).
            let near = c.dist(end).min(d.dist(end));
            if near > allowance * 2.0 && !crosses_near(c, d, end, allowance) {
                continue;
            }
            let Some((x, t, u)) = line_line_infinite(a, b, c, d) else { continue };
            let along = t * len;
            if !(-allowance..=len + allowance).contains(&along) || !(-0.05..=1.05).contains(&u) {
                continue;
            }
            let past = (x - end).dot(dir);
            if past.abs() > allowance {
                continue;
            }
            let score = past.abs();
            if best.is_none_or(|(s, _)| score < s) {
                best = Some((score, x));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Whether the segment `c`–`d` passes within `r` of `p` (so a wall just short of the corner
/// still counts).
fn crosses_near(c: Vec2, d: Vec2, p: Vec2, r: f64) -> bool {
    let dir = (d - c).normalized();
    if dir == Vec2::ZERO {
        return c.dist(p) <= r;
    }
    let t = (p - c).dot(dir).clamp(0.0, c.dist(d));
    (c + dir * t).dist(p) <= r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l_plan() -> Plan {
        let mut p = Plan::new("t");
        // A horizontal wall and a vertical one meeting at (6000, 0); each stops a little short.
        p.walls.push(Wall::straight("W1", Vec2::ZERO, Vec2::new(5900.0, 0.0), 200.0));
        p.walls.push(Wall::straight("W2", Vec2::new(6000.0, 100.0), Vec2::new(6000.0, 4000.0), 200.0));
        p
    }

    #[test]
    fn a_corner_is_closed() {
        let p = l_plan();
        let walls = extend(&p);
        assert!(walls[0].path.iter().any(|q| q.near(Vec2::new(6000.0, 0.0), 1.0)), "{:?}", walls[0].path);
    }

    #[test]
    fn the_plan_itself_is_untouched() {
        let p = l_plan();
        let before = p.walls.clone();
        let _ = extend(&p);
        assert_eq!(p.walls, before);
    }

    #[test]
    fn a_wall_that_already_meets_keeps_its_end() {
        let mut p = Plan::new("t");
        p.walls.push(Wall::straight("W1", Vec2::ZERO, Vec2::new(6000.0, 0.0), 200.0));
        p.walls.push(Wall::straight("W2", Vec2::new(6000.0, 0.0), Vec2::new(6000.0, 4000.0), 200.0));
        let walls = extend(&p);
        assert_eq!(walls[0].path, vec![Vec2::ZERO, Vec2::new(6000.0, 0.0)]);
    }

    #[test]
    fn a_crossing_in_the_middle_does_not_move_an_end() {
        let mut p = Plan::new("t");
        p.walls.push(Wall::straight("W1", Vec2::ZERO, Vec2::new(6000.0, 0.0), 200.0));
        p.walls.push(Wall::straight("W2", Vec2::new(3000.0, -2000.0), Vec2::new(3000.0, 2000.0), 200.0));
        let walls = extend(&p);
        assert_eq!(walls[0].path, vec![Vec2::ZERO, Vec2::new(6000.0, 0.0)]);
    }

    #[test]
    fn a_wall_far_away_is_not_joined() {
        let mut p = Plan::new("t");
        p.walls.push(Wall::straight("W1", Vec2::ZERO, Vec2::new(6000.0, 0.0), 200.0));
        p.walls.push(Wall::straight("W2", Vec2::new(9000.0, 0.0), Vec2::new(9000.0, 4000.0), 200.0));
        let walls = extend(&p);
        assert_eq!(walls[0].path, vec![Vec2::ZERO, Vec2::new(6000.0, 0.0)]);
    }
}
