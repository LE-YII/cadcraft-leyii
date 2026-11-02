//! The parametric building plan: axes, walls, openings, spaces and labels.
//!
//! A plan is the semantic layer a raster underlay is read into. It never stores the lines a
//! drawing shows: [`crate::build`] derives those from the parameters, so moving a wall or
//! resizing a door regenerates the drawing without anyone trimming a line by hand.
//!
//! Lengths are millimetres in plan space, angles are degrees. Identifiers are stable: deleting
//! an object never renumbers the others.

use std::collections::BTreeMap;

use cadcraft_geom::{Bounds2, Vec2};
use serde::{Deserialize, Serialize};

/// The current `.cfplan` schema.
pub const SCHEMA: u32 = 1;
/// A wall thinner than this is refused (0.1 mm).
pub const MIN_WALL: f64 = 0.1;
/// A wall wider than this is refused (10 m): far past any building wall, and a sign that the
/// underlay's scale was read wrong.
pub const MAX_WALL: f64 = 10_000.0;
/// The thinnest opening kept, and the widest.
pub const MIN_OPENING: f64 = 50.0;
pub const MAX_OPENING: f64 = 20_000.0;
/// Most objects of one kind: a guard for a decoded underlay that produced nonsense.
pub const MAX_OBJECTS: usize = 20_000;

fn default_height() -> f64 {
    3000.0
}
/// How a wall's thickness sits about its path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Justify {
    /// Both faces `thickness / 2` either side of the path (measured from the axis).
    #[default]
    Center,
    /// The first face on the path, the second `thickness` to its left.
    Left,
    /// The second face on the path, the first `thickness` to its right.
    Right,
}

/// A construction axis (grid line). Walls usually follow one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Axis {
    pub id: String,
    pub a: Vec2,
    pub b: Vec2,
    /// The bubble text (`1`, `A`…). Empty: derived from the id.
    #[serde(default)]
    pub label: String,
    /// Draw the end bubbles and the label.
    #[serde(default = "yes")]
    pub bubble: bool,
}

fn yes() -> bool {
    true
}

impl Axis {
    pub fn len(&self) -> f64 {
        self.a.dist(self.b)
    }
    pub fn dir(&self) -> Vec2 {
        (self.b - self.a).normalized()
    }
    /// The label shown in the bubbles.
    pub fn text(&self) -> &str {
        if self.label.trim().is_empty() { &self.id } else { &self.label }
    }
    /// The point at distance `d` along the axis.
    pub fn at(&self, d: f64) -> Vec2 {
        self.a + self.dir() * d
    }
    /// Distance along the axis of the projection of `p`, and that point.
    pub fn project(&self, p: Vec2) -> (f64, Vec2) {
        let d = self.dir();
        let t = (p - self.a).dot(d);
        (t, self.a + d * t)
    }
}

/// What an opening is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpeningKind {
    #[default]
    Door,
    Window,
    /// A plain hole: the wall faces stop, nothing is added.
    Opening,
}

/// A door or window in a wall.
///
/// `at` is the centre's distance from the wall path's start. The opening cuts the wall faces
/// over `[at - width / 2, at + width / 2]`; the size and swing decide what the drawing shows in
/// the gap (a leaf and its arc, a window's glazing line).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Opening {
    pub id: String,
    pub kind: OpeningKind,
    /// Distance of the opening's centre from the wall path's start.
    pub at: f64,
    pub width: f64,
    /// A door's leaf: `left` or `right` of the wall's direction (hinge side).
    #[serde(default)]
    pub hinge: Side,
    /// Which face the leaf opens toward.
    #[serde(default)]
    pub swing_side: Side,
    /// The leaf's opening angle in degrees (90 = square to the wall).
    #[serde(default = "ninety")]
    pub swing: f64,
    /// A window's sill height and the opening's head height above the floor, for later schedules.
    #[serde(default)]
    pub sill: f64,
    #[serde(default = "default_height")]
    pub height: f64,
}

fn ninety() -> f64 {
    90.0
}

/// One side of a wall, along its own direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    /// Left of the wall's direction (the +normal side).
    #[default]
    Left,
    /// Right of the wall's direction.
    Right,
}

impl Side {
    pub fn sign(self) -> f64 {
        match self {
            Side::Left => 1.0,
            Side::Right => -1.0,
        }
    }
    pub fn flipped(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }
    pub fn parse(s: &str) -> Option<Side> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" | "l" | "左" => Some(Side::Left),
            "right" | "r" | "右" => Some(Side::Right),
            _ => None,
        }
    }
}

/// A wall: a polyline path with a thickness and openings.
///
/// A wall with one segment is the common case and follows an axis; drafting a bend is a path with
/// more points, and the faces run round it with mitred corners.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wall {
    pub id: String,
    /// The axis the wall follows. Editing an axis carries its walls when
    /// [`Wall::follow`] is set; the path is kept in step by [`crate::Plan::follow_axes`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<String>,
    /// Whether the path follows its axis.
    #[serde(default = "yes")]
    pub follow: bool,
    pub path: Vec<Vec2>,
    pub thickness: f64,
    #[serde(default)]
    pub justify: Justify,
    /// Storey height, kept for elevations and schedules.
    #[serde(default = "default_height")]
    pub height: f64,
    #[serde(default)]
    pub openings: Vec<Opening>,
    /// Free text (a material, a note).
    #[serde(default)]
    pub note: String,
}

impl Wall {
    /// A straight wall from `a` to `b`.
    pub fn straight(id: impl Into<String>, a: Vec2, b: Vec2, thickness: f64) -> Self {
        Wall {
            id: id.into(),
            axis: None,
            follow: true,
            path: vec![a, b],
            thickness,
            justify: Justify::Center,
            height: default_height(),
            openings: Vec::new(),
            note: String::new(),
        }
    }
    pub fn segments(&self) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
        self.path.windows(2).filter_map(|w| match (w.first(), w.get(1)) {
            (Some(a), Some(b)) => Some((*a, *b)),
            _ => None,
        })
    }
    /// Total path length.
    pub fn length(&self) -> f64 {
        self.segments().map(|(a, b)| a.dist(b)).sum()
    }
    /// The path start and the direction of its first segment.
    pub fn start_dir(&self) -> Option<(Vec2, Vec2)> {
        self.segments().next().map(|(a, b)| (a, (b - a).normalized()))
    }
    /// The point at distance `d` along the path.
    pub fn at(&self, d: f64) -> Option<Vec2> {
        let mut left = d;
        for (a, b) in self.segments() {
            let l = a.dist(b);
            if left <= l || left.is_nan() {
                return Some(a + (b - a).normalized() * left);
            }
            left -= l;
        }
        None
    }
    /// The point on the path nearest `p`, its distance along the path, and the offset off it.
    pub fn project(&self, p: Vec2) -> Option<(f64, Vec2, f64)> {
        let mut best: Option<(f64, Vec2, f64)> = None;
        let mut base = 0.0;
        for (a, b) in self.segments() {
            let l = a.dist(b);
            let t = if l <= 1e-9 { 0.0 } else { ((p - a).dot(b - a) / (l * l)).clamp(0.0, 1.0) };
            let q = a + (b - a) * t;
            let d = p.dist(q);
            if best.is_none_or(|(_, _, bd)| d < bd) {
                best = Some((base + t * l, q, d));
            }
            base += l;
        }
        best
    }
    /// The opening with this id.
    pub fn opening(&self, id: &str) -> Option<&Opening> {
        self.openings.iter().find(|o| o.id == id)
    }
    pub fn opening_mut(&mut self, id: &str) -> Option<&mut Opening> {
        self.openings.iter_mut().find(|o| o.id == id)
    }
}

/// A closed area of the plan: a room, a corridor, a balcony.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    /// The room's name (`客厅`, `卧室 1`…). Empty until someone names it.
    #[serde(default)]
    pub name: String,
    /// A point inside the room (the fill's seed), used to test which area a click or a text
    /// belongs to.
    pub seed: Vec2,
    /// The boundary, counter-clockwise.
    pub polygon: Vec<Vec2>,
    /// Where the name and area go.
    pub centroid: Vec2,
}

impl Space {
    /// The area in mm² (counter-clockwise or clockwise, the sign is dropped).
    pub fn area(&self) -> f64 {
        polygon_area(&self.polygon).abs()
    }
    /// The label a drawing shows: the name, the number, and the area in m².
    pub fn title(&self) -> String {
        format!("{}\n{} m²", self.display_name(), (self.area() / 1_000_000.0 * 100.0).round() / 100.0)
    }
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() { &self.id } else { &self.name }
    }
    pub fn contains(&self, p: Vec2) -> bool {
        cadcraft_geom::point_in_polygon(&self.polygon, p)
    }
}

/// A free text label in the plan (a room name, a note).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    pub id: String,
    pub at: Vec2,
    pub text: String,
    #[serde(default = "label_height")]
    pub height: f64,
    #[serde(default)]
    pub rotation: f64,
}

fn label_height() -> f64 {
    250.0
}

/// Why a plan could not be decoded.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("{0}")]
    Invalid(String),
    #[error("no {kind} `{id}`")]
    Missing { kind: &'static str, id: String },
}

pub type Result<T> = std::result::Result<T, PlanError>;

/// The plan itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub name: String,
    /// Millimetres per pixel of the underlay the plan was read from.
    #[serde(default = "one")]
    pub mm_per_pixel: f64,
    /// Where the underlay's top-left pixel sits in the plan.
    #[serde(default)]
    pub origin: Vec2,
    /// Bumped by every edit; a build records the revision it used.
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub axes: Vec<Axis>,
    #[serde(default)]
    pub walls: Vec<Wall>,
    #[serde(default)]
    pub spaces: Vec<Space>,
    #[serde(default)]
    pub labels: Vec<Label>,
    /// The underlay image the plan was read from (a path, kept for rebuilding and for reference).
    #[serde(default)]
    pub underlay: String,
    /// The highest number handed out per id prefix, so a deleted id is never handed out again.
    #[serde(default)]
    pub counters: BTreeMap<String, u64>,
    /// Readers keep unknown fields so a newer file opens in this build without losing them.
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn one() -> f64 {
    1.0
}

impl Default for Plan {
    fn default() -> Self {
        Plan {
            name: "Plan1".into(),
            mm_per_pixel: 1.0,
            origin: Vec2::ZERO,
            revision: 1,
            axes: Vec::new(),
            walls: Vec::new(),
            spaces: Vec::new(),
            labels: Vec::new(),
            underlay: String::new(),
            counters: BTreeMap::new(),
            extra: BTreeMap::new(),
        }
    }
}

impl Plan {
    pub fn new(name: impl Into<String>) -> Self {
        Plan { name: name.into(), ..Default::default() }
    }

    /// The next free id of `prefix` (`W3` after `W2`): one past the highest number in use or ever
    /// handed out, so a deleted id is never reused and an agent's stale reference can't silently
    /// point at a different object.
    pub fn next_id(&mut self, prefix: &str) -> String {
        let in_use = self
            .ids(prefix)
            .filter_map(|id| id.strip_prefix(prefix))
            .filter_map(|n| n.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        let reached = self.counters.get(prefix).copied().unwrap_or(0);
        let n = in_use.max(reached).saturating_add(1);
        self.counters.insert(prefix.to_string(), n);
        format!("{prefix}{n}")
    }

    fn ids<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        let walls = self.walls.iter().flat_map(|w| std::iter::once(w.id.as_str()).chain(w.openings.iter().map(|o| o.id.as_str())));
        let axes = self.axes.iter().map(|a| a.id.as_str());
        let spaces = self.spaces.iter().map(|s| s.id.as_str());
        let labels = self.labels.iter().map(|l| l.id.as_str());
        axes.chain(walls).chain(spaces).chain(labels).filter(move |id| id.starts_with(prefix))
    }

    pub fn axis(&self, id: &str) -> Option<&Axis> {
        self.axes.iter().find(|a| a.id == id)
    }
    pub fn axis_mut(&mut self, id: &str) -> Option<&mut Axis> {
        self.axes.iter_mut().find(|a| a.id == id)
    }
    pub fn wall(&self, id: &str) -> Option<&Wall> {
        self.walls.iter().find(|w| w.id == id)
    }
    pub fn wall_mut(&mut self, id: &str) -> Option<&mut Wall> {
        self.walls.iter_mut().find(|w| w.id == id)
    }
    pub fn space(&self, id: &str) -> Option<&Space> {
        self.spaces.iter().find(|s| s.id == id)
    }
    pub fn space_mut(&mut self, id: &str) -> Option<&mut Space> {
        self.spaces.iter_mut().find(|s| s.id == id)
    }
    pub fn label_mut(&mut self, id: &str) -> Option<&mut Label> {
        self.labels.iter_mut().find(|l| l.id == id)
    }

    /// The wall holding opening `id`, and the opening's index in it.
    pub fn find_opening(&self, id: &str) -> Option<(&Wall, usize)> {
        self.walls.iter().find_map(|w| w.openings.iter().position(|o| o.id == id).map(|i| (w, i)))
    }
    pub fn opening(&self, id: &str) -> Option<&Opening> {
        self.find_opening(id).and_then(|(w, i)| w.openings.get(i))
    }

    /// Whether any object already has `id` (ids are unique across kinds).
    pub fn has_id(&self, id: &str) -> bool {
        self.axes.iter().any(|a| a.id == id)
            || self.walls.iter().any(|w| w.id == id || w.openings.iter().any(|o| o.id == id))
            || self.spaces.iter().any(|s| s.id == id)
            || self.labels.iter().any(|l| l.id == id)
    }

    /// Copy each axis's endpoints into the walls that follow it, moving their openings with the
    /// wall (an opening keeps its distance from the wall's start).
    pub fn follow_axes(&mut self) {
        let axes: BTreeMap<&str, (&Vec2, &Vec2)> = self.axes.iter().map(|a| (a.id.as_str(), (&a.a, &a.b))).collect();
        for w in &mut self.walls {
            if !w.follow {
                continue;
            }
            let Some(axis) = w.axis.as_deref().and_then(|id| axes.get(id)) else { continue };
            let (a, b) = (axis.0, axis.1);
            if w.path.len() == 2 && (w.path.first() != Some(a) || w.path.get(1) != Some(b)) {
                // Which end is nearer keeps a re-drawn axis from turning the wall round.
                let keep_order = match (w.path.first(), w.path.get(1)) {
                    (Some(p0), Some(p1)) => p0.dist(*a) + p1.dist(*b) <= p0.dist(*b) + p1.dist(*a),
                    _ => true,
                };
                w.path = if keep_order { vec![*a, *b] } else { vec![*b, *a] };
            }
        }
    }

    /// The plan's extent (walls, axes and spaces).
    pub fn bounds(&self) -> Bounds2 {
        let mut b = Bounds2::EMPTY;
        for w in &self.walls {
            let half = w.thickness / 2.0;
            for p in &w.path {
                b.add(*p);
            }
            if !b.is_empty() {
                b = b.expand(half);
            }
        }
        for a in &self.axes {
            b.add(a.a);
            b.add(a.b);
        }
        for s in &self.spaces {
            for p in &s.polygon {
                b.add(*p);
            }
        }
        for l in &self.labels {
            b.add(l.at);
        }
        b
    }

    pub fn is_empty(&self) -> bool {
        self.axes.is_empty() && self.walls.is_empty() && self.spaces.is_empty() && self.labels.is_empty()
    }

    /// Touch the revision after an edit.
    pub fn touch(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// Check the parameters a build relies on, so a bad file can't make a degenerate drawing.
    pub fn validate(&self) -> Result<()> {
        if self.axes.len() + self.walls.len() + self.spaces.len() + self.labels.len() > MAX_OBJECTS {
            return Err(PlanError::Invalid(format!("more than {MAX_OBJECTS} objects")));
        }
        let finite = |p: &Vec2| p.is_finite();
        for a in &self.axes {
            if !finite(&a.a) || !finite(&a.b) {
                return Err(PlanError::Invalid(format!("axis {} has a non-finite point", a.id)));
            }
        }
        for w in &self.walls {
            if !(w.thickness >= MIN_WALL && w.thickness <= MAX_WALL) {
                return Err(PlanError::Invalid(format!("wall {} has a thickness of {} mm", w.id, w.thickness)));
            }
            if w.path.len() < 2 || !w.path.iter().all(finite) {
                return Err(PlanError::Invalid(format!("wall {} needs a finite path of two or more points", w.id)));
            }
            if w.length() < 1.0 {
                return Err(PlanError::Invalid(format!("wall {} is shorter than 1 mm", w.id)));
            }
            for o in &w.openings {
                if !(o.width >= MIN_OPENING && o.width <= MAX_OPENING && o.at.is_finite()) {
                    return Err(PlanError::Invalid(format!("opening {} has an invalid width or position", o.id)));
                }
            }
        }
        for s in &self.spaces {
            if s.polygon.len() < 3 || !s.polygon.iter().all(finite) {
                return Err(PlanError::Invalid(format!("space {} needs a finite polygon of three or more points", s.id)));
            }
        }
        Ok(())
    }

    /// The `.cfplan` document: `{schema, plan}`.
    pub fn to_document(&self) -> serde_json::Value {
        serde_json::json!({ "schema": SCHEMA, "plan": self })
    }

    /// Read a `.cfplan` document. A newer schema is refused rather than read wrongly.
    pub fn from_document(v: &serde_json::Value) -> Result<Self> {
        let schema = v.get("schema").and_then(serde_json::Value::as_u64).unwrap_or(0);
        if schema == 0 || schema > u64::from(SCHEMA) {
            return Err(PlanError::Invalid(format!("unsupported plan schema {schema} (this build reads {SCHEMA})")));
        }
        let plan = v.get("plan").ok_or_else(|| PlanError::Invalid("no `plan` in the file".into()))?;
        let mut p: Plan = serde_json::from_value(plan.clone()).map_err(|e| PlanError::Invalid(e.to_string()))?;
        p.validate()?;
        p.touch();
        Ok(p)
    }
}

/// The signed area of a polygon (counter-clockwise positive).
pub fn polygon_area(poly: &[Vec2]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut s = 0.0;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        s += a.x * b.y - b.x * a.y;
    }
    s / 2.0
}

/// The area centroid of a polygon, or the mean of its points when it has no area.
pub fn polygon_centroid(poly: &[Vec2]) -> Vec2 {
    let a = polygon_area(poly);
    if a.abs() < 1e-9 || poly.is_empty() {
        let n = poly.len().max(1) as f64;
        let s = poly.iter().fold(Vec2::ZERO, |acc, p| acc + *p);
        return s / n;
    }
    let n = poly.len();
    let mut c = Vec2::ZERO;
    for i in 0..n {
        let (p, q) = (poly[i], poly[(i + 1) % n]);
        let f = p.cross(q);
        c += (p + q) * f;
    }
    c / (6.0 * a)
}

/// Whether adding `id` would collide with an object already in `p`.
pub fn id_taken(p: &Plan, id: &str) -> bool {
    p.has_id(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_advance_past_deleted_objects() {
        let mut p = Plan::new("t");
        p.walls.push(Wall::straight("W2", Vec2::ZERO, Vec2::new(1000.0, 0.0), 200.0));
        p.walls.push(Wall::straight("W7", Vec2::ZERO, Vec2::new(0.0, 1000.0), 200.0));
        assert_eq!(p.next_id("W"), "W8");
        p.walls.retain(|w| w.id != "W7");
        assert_eq!(p.next_id("W"), "W9", "an id is never reused");
        assert_eq!(p.next_id("A"), "A1");
    }

    #[test]
    fn area_and_centroid_of_a_room() {
        let poly = [Vec2::new(0.0, 0.0), Vec2::new(4000.0, 0.0), Vec2::new(4000.0, 3000.0), Vec2::new(0.0, 3000.0)];
        assert!((polygon_area(&poly) - 12_000_000.0).abs() < 1e-6);
        assert!(polygon_centroid(&poly).near(Vec2::new(2000.0, 1500.0), 1e-6));
    }

    #[test]
    fn an_axis_carries_its_wall() {
        let mut p = Plan::new("t");
        p.axes.push(Axis { id: "A1".into(), a: Vec2::ZERO, b: Vec2::new(6000.0, 0.0), label: String::new(), bubble: true });
        let mut w = Wall::straight("W1", Vec2::ZERO, Vec2::new(6000.0, 0.0), 240.0);
        w.axis = Some("A1".into());
        p.walls.push(w);
        if let Some(a) = p.axis_mut("A1") {
            a.b = Vec2::new(8000.0, 0.0);
        }
        p.follow_axes();
        assert_eq!(p.walls.first().and_then(|w| w.path.get(1)), Some(&Vec2::new(8000.0, 0.0)));
    }

    #[test]
    fn a_reversed_axis_does_not_turn_its_wall_round() {
        let mut p = Plan::new("t");
        p.axes.push(Axis { id: "A1".into(), a: Vec2::new(100.0, 0.0), b: Vec2::new(200.0, 0.0), label: String::new(), bubble: true });
        p.walls.push(Wall::straight("W1", Vec2::new(100.0, 0.0), Vec2::new(200.0, 0.0), 200.0));
        p.walls[0].axis = Some("A1".into());
        // The axis is redrawn the other way, from a point nearer the wall's far end.
        if let Some(a) = p.axis_mut("A1") {
            *a = Axis { id: "A1".into(), a: Vec2::new(200.0, 0.0), b: Vec2::new(100.0, 0.0), label: String::new(), bubble: true };
        }
        p.follow_axes();
        assert_eq!(p.walls[0].path.first(), Some(&Vec2::new(100.0, 0.0)));
    }

    #[test]
    fn document_round_trip_keeps_unknown_fields() {
        let p = Plan::new("room");
        let doc = p.to_document();
        let back = Plan::from_document(&doc).unwrap();
        assert_eq!(back.name, "room");
        let mut newer = doc.clone();
        newer["plan"]["futureField"] = serde_json::json!({"a": 1});
        let back = Plan::from_document(&newer).unwrap();
        assert!(back.extra.contains_key("futureField"));
        let mut bad = doc;
        bad["schema"] = serde_json::json!(SCHEMA + 1);
        assert!(Plan::from_document(&bad).is_err());
    }

    #[test]
    fn validation_refuses_degenerate_walls() {
        let mut p = Plan::new("t");
        p.walls.push(Wall::straight("W1", Vec2::ZERO, Vec2::new(1000.0, 0.0), 0.0));
        assert!(p.validate().is_err());
        p.walls[0].thickness = 200.0;
        p.walls[0].path = vec![Vec2::ZERO];
        assert!(p.validate().is_err());
    }

    #[test]
    fn a_walls_point_at_a_distance_walks_its_bend() {
        let w = Wall { path: vec![Vec2::ZERO, Vec2::new(1000.0, 0.0), Vec2::new(1000.0, 1000.0)], ..Wall::straight("W1", Vec2::ZERO, Vec2::ZERO, 200.0) };
        assert_eq!(w.length(), 2000.0);
        assert!(w.at(1500.0).is_some_and(|p| p.near(Vec2::new(1000.0, 500.0), 1e-6)));
        assert!(w.at(2500.0).is_none());
    }
}
