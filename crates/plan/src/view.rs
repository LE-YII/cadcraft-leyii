//! The annotated picture an agent reasons over.
//!
//! A plan is easier to correct when the picture says *which* object is which. [`render_png`]
//! draws the plan as the build would, on a light background, with a measuring grid and the id of
//! every wall and opening beside it, and with room names and areas where they are already known.
//! The agent reads ids off the image, sends `plan.edit` commands by id, and looks again.
//!
//! The grid is labelled in metres along two edges, so the agent can judge distances from the
//! image without measuring pixel positions.

use cadcraft_doc::color::{Color, Rgb};
use cadcraft_doc::{Common, Drawing, EntityKind, Line, Space, Text};
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::raster::{RasterOptions, View, render_png};
use cadcraft_render::{Options, build};

use crate::build::{self, BuildOptions, Generated, LAYER_ANNO, LAYER_AXIS, LAYER_DOOR, LAYER_SPACE, LAYER_WALL, LAYER_WINDOW};
use crate::model::{Plan, polygon_centroid};

/// How the picture is made.
#[derive(Clone, Debug)]
pub struct ViewOptions {
    /// Image size in pixels.
    pub width: u32,
    pub height: u32,
    /// Draw the metre grid and its labels.
    pub grid: bool,
    /// Write each wall's and opening's id beside it.
    pub labels: bool,
    /// Draw the axes and their bubbles.
    pub axes: bool,
    /// Room names and areas.
    pub spaces: bool,
    /// A pixel margin around the plan.
    pub margin: f64,
}

impl Default for ViewOptions {
    fn default() -> Self {
        ViewOptions { width: 1600, height: 1200, grid: true, labels: true, axes: true, spaces: true, margin: 0.02 }
    }
}

/// The image and what it covers.
#[derive(Clone, Debug)]
pub struct Rendered {
    pub png: Vec<u8>,
    /// The plan area the picture shows, in millimetres.
    pub bounds: Bounds2,
    /// The size of the picture.
    pub width: u32,
    pub height: u32,
    /// How many ids the picture labels.
    pub labels_written: usize,
}

/// Render the plan for an agent to look at.
pub fn render(plan: &Plan, opts: &ViewOptions) -> Result<Rendered, String> {
    let mut bounds = plan.bounds();
    if bounds.is_empty() {
        return Err("the plan is empty: nothing to show".into());
    }
    // Room for the bubbles and the grid labels.
    bounds = bounds.expand(bounds.width().max(bounds.height()).max(1000.0) * 0.06 + 400.0);
    let mut d = sheet();
    add_geometry(&mut d, plan, opts);
    let text_h = (bounds.width().max(bounds.height()) / 64.0).max(60.0);
    let mut labels_written = 0usize;
    if opts.labels {
        labels_written += add_ids(&mut d, plan, text_h);
    }
    if opts.grid {
        labels_written += add_grid(&mut d, &bounds, text_h);
    }

    let list = build(&d, &Space::Model, &Options::default());
    let view = View::fit(&bounds, opts.width, opts.height, opts.margin);
    let png = render_png(
        &list,
        &view,
        &RasterOptions { background: Rgb(255, 255, 255), hairline: 1.2, px_per_mm: 0.0, antialias: true },
    )
    .ok_or_else(|| "the picture could not be rendered".to_string())?;
    Ok(Rendered { png, bounds, width: opts.width, height: opts.height, labels_written })
}

/// Ink that reads on white paper (the canvas's bright colours do not).
const INK_WALL: Rgb = Rgb(20, 60, 160);
const INK_OPENING: Rgb = Rgb(150, 20, 90);
const INK_SPACE: Rgb = Rgb(20, 110, 60);
const INK_GRID: Rgb = Rgb(140, 140, 140);

/// A metric drawing with the plan's layers styled for a light background.
fn sheet() -> Drawing {
    let mut d = Drawing::new_metric();
    for layer in [LAYER_AXIS, LAYER_WALL, LAYER_DOOR, LAYER_WINDOW, LAYER_SPACE, LAYER_ANNO] {
        d.ensure_layer(layer);
    }
    d.linetypes.push(cadcraft_doc::Linetype::simple("CENTER", "Center ____ _ ____", &[1.2, -0.25, 0.25, -0.25]));
    let styles = [
        (LAYER_AXIS, Rgb(200, 40, 40), Some("CENTER")),
        (LAYER_WALL, Rgb(30, 30, 30), None),
        (LAYER_DOOR, Rgb(200, 150, 20), None),
        (LAYER_WINDOW, Rgb(40, 140, 190), None),
        (LAYER_SPACE, Rgb(60, 160, 90), None),
        (LAYER_ANNO, INK_GRID, None),
    ];
    for (name, rgb, lt) in styles {
        if let Some(l) = d.layer_mut(name) {
            l.color = Color::True(rgb);
            if let Some(lt) = lt {
                l.linetype = lt.to_string();
            }
        }
    }
    d
}

/// The plan's walls, openings, axes and room outlines.
fn add_geometry(d: &mut Drawing, plan: &Plan, opts: &ViewOptions) {
    let bo = BuildOptions {
        axes: opts.axes,
        walls: true,
        openings: true,
        spaces: opts.spaces,
        // The picture writes its own room labels below, in ink that reads on white paper; the
        // build's own text would sit on top of them.
        space_text: false,
        labels: false,
        bubbles: opts.axes,
    };
    let mut generated: Vec<Generated> = Vec::new();
    build::build(plan, &bo, &mut generated);
    for g in &generated {
        let mut common = Common { layer: g.layer.into(), ..Common::default() };
        if g.layer == LAYER_AXIS {
            common.linetype = "CENTER".into();
        }
        let _ = d.add(&Space::Model, common, g.kind.clone());
    }
}

/// A single-line text on the annotation layer.
fn note(d: &mut Drawing, at: Vec2, height: f64, value: String, ink: Rgb, halign: cadcraft_doc::HAlign, valign: cadcraft_doc::VAlign) {
    let _ = d.add(
        &Space::Model,
        Common { layer: LAYER_ANNO.into(), color: Color::True(ink), ..Common::default() },
        EntityKind::Text(Text {
            insert: at.to3(0.0),
            align_pt: None,
            height,
            value,
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign,
            valign,
        }),
    );
}

/// Every wall's and opening's id, and every room's name and area.
fn add_ids(d: &mut Drawing, plan: &Plan, text_h: f64) -> usize {
    use cadcraft_doc::{HAlign, VAlign};
    let mut written = 0usize;
    for w in &plan.walls {
        let Some((a, b)) = w.segments().next() else { continue };
        // Off the middle, so a wall's label and an opening's label on the same wall do not land
        // on top of each other.
        let n = (b - a).normalized().perp();
        let at = a.lerp(b, 0.3) + n * (w.thickness / 2.0 + text_h * 0.9);
        note(d, at, text_h, format!("{} t{}", w.id, w.thickness.round() as i64), INK_WALL, HAlign::Center, VAlign::Middle);
        written += 1;
        for o in &w.openings {
            if let Some(p) = w.at(o.at) {
                let at = p - n * (w.thickness / 2.0 + text_h * 0.8);
                note(d, at, text_h * 0.8, format!("{} {}", o.id, o.width.round() as i64), INK_OPENING, HAlign::Center, VAlign::Middle);
                written += 1;
            }
        }
    }
    for s in &plan.spaces {
        let centre = room_centre(plan, s);
        for (value, dy) in [
            (format!("{} {}", s.id, s.display_name()), text_h * 1.4),
            (format!("{:.2} m²", s.area() / 1_000_000.0), -text_h * 0.2),
        ] {
            note(d, centre + Vec2::new(0.0, dy), text_h, value, INK_SPACE, HAlign::Center, VAlign::Middle);
            written += 1;
        }
    }
    written
}

/// The metre grid, and its labels along the left edge and the bottom.
fn add_grid(d: &mut Drawing, bounds: &Bounds2, text_h: f64) -> usize {
    use cadcraft_doc::HAlign;
    let step = grid_step(bounds);
    let x0 = (bounds.min.x / step).floor() * step;
    let y0 = (bounds.min.y / step).floor() * step;
    let ink = Common { layer: LAYER_ANNO.into(), color: Color::True(INK_GRID), ..Common::default() };
    let mut x = x0;
    while x <= bounds.max.x {
        let _ = d.add(&Space::Model, ink.clone(), line(Vec2::new(x, bounds.min.y), Vec2::new(x, bounds.max.y)));
        x += step;
    }
    let mut y = y0;
    while y <= bounds.max.y {
        let _ = d.add(&Space::Model, ink.clone(), line(Vec2::new(bounds.min.x, y), Vec2::new(bounds.max.x, y)));
        y += step;
    }
    let label = |v: f64| if step >= 1000.0 { format!("{}m", (v / 1000.0).round() as i64) } else { format!("{v}") };
    let mut written = 0usize;
    let mut x = x0;
    while x <= bounds.max.x {
        note(d, Vec2::new(x, bounds.min.y + text_h * 0.4), text_h * 0.6, label(x), INK_GRID, HAlign::Center, cadcraft_doc::VAlign::Bottom);
        written += 1;
        x += step;
    }
    let mut y = y0;
    while y <= bounds.max.y {
        note(d, Vec2::new(bounds.min.x + text_h * 0.5, y), text_h * 0.6, label(y), INK_GRID, HAlign::Right, cadcraft_doc::VAlign::Middle);
        written += 1;
        y += step;
    }
    written
}

/// A grid step that leaves 6..20 lines across the plan's longer side.
fn grid_step(b: &Bounds2) -> f64 {
    let span = b.width().max(b.height()).max(1.0);
    let raw = span / 10.0;
    let pow = 10f64.powf(raw.log10().floor());
    let nice = [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * pow).find(|s| span / s <= 20.0).unwrap_or(pow * 10.0);
    // Work in the drawing's own units: metres when it is big, millimetres when it is small.
    if nice >= 500.0 { (nice / 500.0).round() * 500.0 } else { nice.max(50.0) }
}

fn line(a: Vec2, b: Vec2) -> EntityKind {
    EntityKind::Line(Line { a: a.to3(0.0), b: b.to3(0.0) })
}

/// A point in the room well away from its walls: where a room's name goes without touching a
/// wall or another label. A centroid can sit on a partition (an L-shaped room, a room split by a
/// wall drawn through its middle), so the point is searched for instead.
pub fn room_centre(plan: &Plan, s: &crate::model::Space) -> Vec2 {
    let b = cadcraft_geom::Bounds2::from_points(s.polygon.iter().copied());
    if b.is_empty() {
        return polygon_centroid(&s.polygon);
    }
    let mut best = (polygon_centroid(&s.polygon), f64::NEG_INFINITY);
    const STEPS: usize = 24;
    for iy in 0..=STEPS {
        for ix in 0..=STEPS {
            let x = b.min.x + b.width() * ix as f64 / STEPS as f64;
            let y = b.min.y + b.height() * iy as f64 / STEPS as f64;
            let p = Vec2::new(x, y);
            if !cadcraft_geom::point_in_polygon(&s.polygon, p) {
                continue;
            }
            let mut clearance = f64::INFINITY;
            for w in &plan.walls {
                for (a, c) in w.segments() {
                    clearance = clearance.min(distance_to_segment(p, a, c) - w.thickness / 2.0);
                }
            }
            if clearance > best.1 {
                best = (p, clearance);
            }
        }
    }
    best.0
}

fn distance_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let l2 = d.len2();
    if l2 <= 1e-12 {
        return p.dist(a);
    }
    let t = ((p - a).dot(d) / l2).clamp(0.0, 1.0);
    p.dist(a + d * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Wall;

    fn l_plan() -> Plan {
        let mut p = Plan::new("t");
        p.walls.push(Wall::straight("W1", Vec2::ZERO, Vec2::new(6000.0, 0.0), 200.0));
        p.walls.push(Wall::straight("W2", Vec2::new(6000.0, 0.0), Vec2::new(6000.0, 4000.0), 200.0));
        p
    }

    #[test]
    fn a_picture_comes_back_with_the_plan_fitted_inside() {
        let r = render(&l_plan(), &ViewOptions { width: 800, height: 600, ..Default::default() }).expect("render");
        assert!(r.png.starts_with(&[0x89, b'P', b'N', b'G']), "a PNG");
        assert!(r.bounds.contains(Vec2::ZERO) && r.bounds.contains(Vec2::new(6000.0, 4000.0)));
        assert!(r.labels_written >= 2, "{}", r.labels_written);
    }

    #[test]
    fn an_empty_plan_is_refused() {
        assert!(render(&Plan::new("t"), &ViewOptions::default()).is_err());
    }

    #[test]
    fn the_grid_step_stays_readable() {
        let b = Bounds2::new(Vec2::ZERO, Vec2::new(12_000.0, 8_000.0));
        let step = grid_step(&b);
        let lines = 12_000.0 / step;
        assert!((6.0..=20.0).contains(&lines), "step {step} gives {lines} lines");
    }

    #[test]
    fn a_larger_picture_is_larger() {
        let small = render(&l_plan(), &ViewOptions { width: 400, height: 300, ..Default::default() }).expect("render");
        let big = render(&l_plan(), &ViewOptions { width: 1200, height: 900, ..Default::default() }).expect("render");
        assert!(big.png.len() > small.png.len());
    }
}
