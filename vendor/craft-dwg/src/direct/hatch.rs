//! Closed polyline paths (including arc bulges) and placed pattern families.
use super::{EntityType, Handle, MAX_NAME, Paint, Vector2, valid_name};
use acadrust::{
    entities::hatch::{BoundaryEdge, BoundaryPath, GradientColorEntry, Hatch, HatchPatternLine, HatchPatternType, HatchStyleType, PolylineEdge},
    types::Vector3,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Family {
    pub angle: f64,
    pub base: [f64; 2],
    pub offset: [f64; 2],
    pub dashes: Vec<f64>,
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Shade {
    pub name: String,
    pub colors: [Paint; 2],
    pub centered: bool,
    pub angle: f64,
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum PatternKind {
    Predefined,
    User { double: bool },
    Custom,
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Fill {
    pub kind: PatternKind,
    pub shade: Option<Shade>,
    // One closed source per path, or none for the entire non-associative hatch.
    pub sources: Vec<u64>,
    pub pattern: String,
    pub angle: f64,
    pub scale: f64,
    pub elevation: f64,
    pub style: u8,
    pub paths: Vec<(bool, Vec<[f64; 3]>)>,
    pub lines: Vec<Family>,
}
impl Fill {
    pub(super) fn cost(&self) -> Option<usize> {
        let n = self.paths.iter().try_fold(self.paths.len().checked_add(self.sources.len())?, |n, (_, v)| n.checked_add(v.len()))?;
        self.lines.iter().try_fold(n.checked_add(self.lines.len())?, |n, l| n.checked_add(l.dashes.len()))
    }
    pub(super) fn valid(&self, left: &mut usize) -> bool {
        let Some(n) = self.cost().and_then(|n| left.checked_sub(n)) else { return false };
        *left = n;
        valid_name(&self.pattern)
            && self.angle.is_finite()
            && self.scale.is_finite()
            && self.scale > 1e-9
            && self.elevation.is_finite()
            && self.style <= 2
            && (self.sources.is_empty() || self.sources.len() == self.paths.len())
            && self.shade.as_ref().is_none_or(|g| {
                self.pattern == "SOLID"
                    && g.angle.is_finite()
                    && matches!(g.name.strip_prefix("INV").unwrap_or(&g.name), "LINEAR" | "CYLINDER" | "CURVED" | "SPHERICAL" | "HEMISPHERICAL")
                    && g.colors.iter().all(|c| matches!(c, Paint::Rgb(..) | Paint::Index(1..)))
            })
            && match self.kind {
                PatternKind::Predefined => self.pattern != "_USER",
                PatternKind::User { double } => self.pattern == "_USER" && self.lines.len() == 1 + usize::from(double),
                PatternKind::Custom => !matches!(self.pattern.as_str(), "SOLID" | "_USER"),
            }
            && if self.pattern == "SOLID" {
                self.lines.is_empty() && self.angle == 0. && self.scale == 1.
            } else {
                !self.lines.is_empty() && self.lines.len() <= 64
            }
            && self.paths.first().is_some_and(|p| p.0)
            && self.paths.iter().all(|(_, v)| {
                (v.len() >= 3 || v.len() == 2 && v[0][2] + v[1][2] != 0.)
                    && v.iter()
                        .zip(v.iter().cycle().skip(1))
                        .all(|(p, q)| p.iter().all(|x| x.is_finite()) && (p[0] != q[0] || p[1] != q[1]) && (p[2] == 0. || p[2].abs() > 1e-10))
            })
            && self.lines.iter().all(|l| {
                l.angle.is_finite()
                    && l.dashes.len() <= 64
                    && l.base.iter().chain(&l.offset).chain(&l.dashes).all(|n| n.is_finite())
                    && l.offset != [0.; 2]
            })
    }
    pub(super) fn native(&self) -> EntityType {
        let mut h = Hatch::new();
        h.is_solid = self.pattern == "SOLID";
        h.is_associative = !self.sources.is_empty();
        h.pattern_type = match self.kind {
            PatternKind::Predefined => HatchPatternType::Predefined,
            PatternKind::User { double } => {
                h.is_double = double;
                HatchPatternType::UserDefined
            }
            PatternKind::Custom => HatchPatternType::Custom,
        };
        if let Some(g) = &self.shade {
            let grad = &mut h.gradient_color;
            grad.enabled = true;
            grad.name.clone_from(&g.name);
            grad.shift = if g.centered { 0. } else { 1. };
            grad.angle = g.angle;
            grad.colors = g
                .colors
                .iter()
                .zip([0., 1.])
                .map(|(c, value)| GradientColorEntry { value, color: c.native(), color_name: None, book_name: None })
                .collect();
        }
        h.pattern.name.clone_from(&self.pattern);
        h.pattern_angle = self.angle;
        h.pattern_scale = self.scale;
        h.elevation = self.elevation;
        h.style = match self.style {
            1 => HatchStyleType::Outer,
            2 => HatchStyleType::Ignore,
            _ => HatchStyleType::Normal,
        };
        for (i, (outer, vertices)) in self.paths.iter().enumerate() {
            let mut path = BoundaryPath::new();
            path.flags.set_external(*outer);
            if let Some(&id) = self.sources.get(i) {
                path.add_boundary_handle(Handle::new(id));
            }
            path.add_edge(BoundaryEdge::Polyline(PolylineEdge {
                is_closed: true,
                vertices: vertices.iter().map(|&[x, y, b]| Vector3::new(x, y, b)).collect(),
            }));
            h.paths.push(path);
        }
        for line in &self.lines {
            h.pattern.add_line(HatchPatternLine {
                angle: line.angle,
                base_point: Vector2::new(line.base[0], line.base[1]),
                offset: Vector2::new(line.offset[0], line.offset[1]),
                dash_lengths: line.dashes.clone(),
            });
        }
        EntityType::Hatch(Box::new(h))
    }
    pub(super) fn read(h: &Hatch, left: &mut usize) -> Option<Self> {
        if h.is_mpolygon
            || (h.is_double && h.pattern_type != HatchPatternType::UserDefined)
            || !h.seed_points.is_empty()
            || h.pixel_size != 0.
            || h.normal != Vector3::new(0., 0., 1.)
            || h.pattern.name.len() > MAX_NAME
            || h.is_solid != (h.pattern.name == "SOLID")
        {
            return None;
        }
        *left = left.checked_sub(h.paths.len())?.checked_sub(h.pattern.lines.len())?;
        let g = &h.gradient_color;
        let shade = if g.enabled {
            let [a, b] = g.colors.as_slice() else { return None };
            if g.reserved != 0
                || g.is_single_color
                || g.color_tint != 0.
                || !matches!(g.shift, 0. | 1.)
                || a.value != 0.
                || b.value != 1.
                || g.name.len() > MAX_NAME
                || g.colors.iter().any(|e| e.color_name.is_some() || e.book_name.is_some())
            {
                return None;
            }
            Some(Shade { name: g.name.clone(), angle: g.angle, centered: g.shift == 0., colors: [Paint::read(a.color)?, Paint::read(b.color)?] })
        } else {
            None
        };
        let mut sources = Vec::new();
        let mut paths = Vec::new();
        for path in &h.paths {
            let [BoundaryEdge::Polyline(p)] = path.edges.as_slice() else { return None };
            if !matches!(path.flags.bits(), 2 | 3) || !p.is_closed || path.boundary_handles.len() != usize::from(h.is_associative) {
                return None;
            }
            if let Some(h) = path.boundary_handles.first() {
                *left = left.checked_sub(1)?;
                sources.push(h.value());
            }
            *left = left.checked_sub(p.vertices.len())?;
            paths.push((path.flags.is_external(), p.vertices.iter().map(|v| [v.x, v.y, v.z]).collect()));
        }
        let mut lines = Vec::new();
        for l in &h.pattern.lines {
            *left = left.checked_sub(l.dash_lengths.len())?;
            lines.push(Family {
                angle: l.angle,
                base: [l.base_point.x, l.base_point.y],
                offset: [l.offset.x, l.offset.y],
                dashes: l.dash_lengths.clone(),
            });
        }
        Some(Self {
            sources,
            shade,
            kind: match h.pattern_type {
                HatchPatternType::Predefined => PatternKind::Predefined,
                HatchPatternType::UserDefined => PatternKind::User { double: h.is_double },
                HatchPatternType::Custom => PatternKind::Custom,
            },
            pattern: h.pattern.name.clone(),
            angle: h.pattern_angle,
            scale: h.pattern_scale,
            elevation: h.elevation,
            style: h.style as u8,
            paths,
            lines,
        })
    }
}
