//! Native curves, never flattened into line segments.
use super::EntityType;
use acadrust::{
    entities::{Ellipse, Polyline3D, Spline},
    types::Vector3,
};
use serde::{Deserialize, Serialize};
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum Curve {
    Face { corners: [[f64; 3]; 4], hidden: u8 },
    Mesh { vertices: Vec<[f64; 3]>, faces: Vec<[i16; 4]> },
    Fit { points: Vec<[f64; 2]>, parameter: u8 },
    Ellipse { center: [f64; 3], major: [f64; 3], ratio: f64, start: f64, end: f64 },
    Spline { degree: u8, knots: Vec<f64>, control: Vec<[f64; 2]>, weights: Vec<f64>, closed: bool },
    Path { points: Vec<[f64; 3]>, closed: bool },
}
fn xyz(v: Vector3) -> [f64; 3] {
    [v.x, v.y, v.z]
}
fn vector([x, y, z]: [f64; 3]) -> Vector3 {
    Vector3::new(x, y, z)
}
impl Curve {
    pub(super) fn cost(&self) -> Option<usize> {
        match self {
            Self::Face { .. } | Self::Ellipse { .. } => Some(0),
            Self::Mesh { vertices, faces } => vertices.len().checked_add(faces.len())?.checked_add(1),
            // Include the control polygon and knots reconstructed by the editor.
            Self::Fit { points, .. } => points.len().checked_mul(3)?.checked_add(8),
            Self::Path { points, .. } => points.len().checked_add(1),
            Self::Spline { control, weights, knots, .. } => control.len().checked_add(weights.len())?.checked_add(knots.len()),
        }
    }
    pub(super) fn valid(&self, left: &mut usize) -> bool {
        let Some(n) = self.cost().and_then(|n| left.checked_sub(n)) else { return false };
        *left = n;
        match self {
            Self::Face { corners, hidden } => {
                *hidden <= 15
                    && corners.iter().flatten().all(|v| v.is_finite())
                    && corners[0] != corners[1]
                    && corners[1] != corners[2]
                    && corners[0] != corners[2]
            }
            Self::Mesh { vertices, faces } => {
                (3..=32767).contains(&vertices.len())
                    && (1..=32767).contains(&faces.len())
                    && vertices.iter().flatten().all(|n| n.is_finite())
                    && faces.iter().all(|f| {
                        let mut seen = [0u16; 4];
                        for (i, &index) in f.iter().enumerate() {
                            if i == 3 && index == 0 {
                                break;
                            }
                            let n = index.unsigned_abs();
                            if n == 0 || usize::from(n) > vertices.len() || seen[..i].contains(&n) {
                                return false;
                            }
                            seen[i] = n;
                        }
                        true
                    })
            }
            Self::Fit { points, parameter } => {
                (3..=1024).contains(&points.len())
                    && *parameter <= 2
                    && points.first() != points.last()
                    && points.iter().flatten().all(|n| n.is_finite())
                    && points.windows(2).all(|p| p[0] != p[1])
            }
            Self::Ellipse { center, major, ratio, start, end } => {
                center.iter().chain(major).all(|x| x.is_finite())
                    && major[2] == 0.
                    && (major[0] != 0. || major[1] != 0.)
                    && *ratio > 0.
                    && *ratio <= 1.
                    && start.is_finite()
                    && end.is_finite()
                    && start != end
            }
            Self::Path { points, .. } => {
                points.len() >= 2 && points.iter().flatten().all(|n| n.is_finite()) && points.windows(2).all(|w| w[0] != w[1])
            }
            Self::Spline { degree, control, knots, weights, closed } => {
                let p = usize::from(*degree);
                let n = control.len();
                (1..=10).contains(&p)
                    && n > p
                    && knots.len() == n + p + 1
                    && control.iter().flatten().chain(knots).all(|x| x.is_finite())
                    && knots.windows(2).all(|w| w[0] <= w[1])
                    && knots[p] < knots[n]
                    && knots.windows(p + 2).all(|w| w[0] < w[p + 1])
                    && (weights.is_empty() || weights.len() == n && weights.iter().all(|w| w.is_finite() && *w > 0.))
                    && (!closed || control.first() == control.last())
            }
        }
    }
    pub(super) fn native(&self) -> EntityType {
        match self {
            Self::Face { corners, hidden } => {
                let [a, b, c, d] = corners.map(vector);
                EntityType::Face3D(
                    acadrust::entities::Face3D::new(a, b, c, d).with_invisible_edges(acadrust::entities::InvisibleEdgeFlags::from_bits(*hidden)),
                )
            }
            Self::Mesh { vertices, faces } => {
                let mut m = acadrust::entities::polyface_mesh::PolyfaceMesh::new();
                for &[x, y, z] in vertices {
                    m.add_vertex_xyz(x, y, z);
                }
                for &[a, b, c, d] in faces {
                    if d == 0 {
                        m.add_triangle(a, b, c);
                    } else {
                        m.add_quad(a, b, c, d);
                    }
                }
                EntityType::PolyfaceMesh(m)
            }
            Self::Fit { points, parameter } => EntityType::Spline(Spline {
                degree: 3,
                knot_parameterization: i32::from(*parameter),
                fit_points: points.iter().map(|&[x, y]| Vector3::new(x, y, 0.)).collect(),
                ..Spline::new()
            }),
            Self::Ellipse { center, major, ratio, start, end } => EntityType::Ellipse(Ellipse {
                center: vector(*center),
                major_axis: vector(*major),
                minor_axis_ratio: *ratio,
                start_parameter: *start,
                end_parameter: *end,
                ..Ellipse::new()
            }),
            Self::Path { points, closed } => {
                let mut p = Polyline3D::from_points(points.iter().copied().map(vector).collect());
                p.flags.closed = *closed;
                EntityType::Polyline3D(p)
            }
            Self::Spline { degree, control, knots, weights, closed } => {
                let mut s = Spline {
                    degree: i32::from(*degree),
                    knots: knots.clone(),
                    weights: weights.clone(),
                    control_points: control.iter().map(|&[x, y]| Vector3::new(x, y, 0.)).collect(),
                    knot_parameterization: 15,
                    ..Spline::new()
                };
                s.flags.closed = *closed;
                s.flags.rational = !weights.is_empty();
                EntityType::Spline(s)
            }
        }
    }
    pub(super) fn read(e: &EntityType, left: &mut usize) -> Option<Self> {
        Some(match e {
            EntityType::Face3D(f) => {
                Self::Face { corners: [f.first_corner, f.second_corner, f.third_corner, f.fourth_corner].map(xyz), hidden: f.invisible_edges.bits() }
            }
            EntityType::Ellipse(a) if a.normal == Vector3::UNIT_Z => Self::Ellipse {
                center: xyz(a.center),
                major: xyz(a.major_axis),
                ratio: a.minor_axis_ratio,
                start: a.start_parameter,
                end: a.end_parameter,
            },
            EntityType::Polyline3D(p) if matches!(p.flags.to_bits(), 8 | 9) && p.smooth_type.to_value() == 0 => {
                *left = left.checked_sub(p.vertices.len())?.checked_sub(1)?;
                if p.vertices.iter().any(|v| v.layer != p.common.layer || v.flags != 32 || v.handle.is_null()) {
                    return None;
                }
                Self::Path { points: p.vertices.iter().map(|v| xyz(v.position)).collect(), closed: p.flags.closed }
            }
            EntityType::PolyfaceMesh(m) => {
                *left = left.checked_sub(m.vertices.len())?.checked_sub(m.faces.len())?.checked_sub(1)?;
                if m.flags.bits() != 64
                    || m.elevation != 0.
                    || m.normal != Vector3::UNIT_Z
                    || m.thickness != 0.
                    || m.faces.iter().any(|f| f.color.is_some())
                {
                    return None;
                }
                Self::Mesh {
                    vertices: m.vertices.iter().map(|p| xyz(p.location)).collect(),
                    faces: m.faces.iter().map(|f| [f.index1, f.index2, f.index3, f.index4]).collect(),
                }
            }
            EntityType::Spline(s) if s.dwg_scenario == Some(2) => {
                *left = left.checked_sub(s.fit_points.len().checked_mul(3)?.checked_add(8)?)?;
                if s.degree != 3
                    || !s.control_points.is_empty()
                    || !s.weights.is_empty()
                    || !s.knots.is_empty()
                    || s.fit_tolerance != 0.
                    || s.begin_tangent != Vector3::ZERO
                    || s.end_tangent != Vector3::ZERO
                    || s.fit_points.iter().any(|p| p.z != 0.)
                    || s.flags.closed
                    || s.flags.periodic
                    || s.flags.rational
                {
                    return None;
                }
                Self::Fit { points: s.fit_points.iter().map(|p| [p.x, p.y]).collect(), parameter: s.knot_parameterization.try_into().ok()? }
            }
            EntityType::Spline(s) => {
                *left = left.checked_sub(s.control_points.len())?.checked_sub(s.knots.len())?.checked_sub(s.weights.len())?;
                if s.dwg_scenario != Some(1)
                    || !s.fit_points.is_empty()
                    || s.flags.periodic
                    || s.flags.rational == s.weights.is_empty()
                    || s.control_points.iter().any(|p| p.z != 0.)
                {
                    return None;
                }
                Self::Spline {
                    degree: s.degree.try_into().ok()?,
                    control: s.control_points.iter().map(|p| [p.x, p.y]).collect(),
                    knots: s.knots.clone(),
                    weights: s.weights.clone(),
                    closed: s.flags.closed,
                }
            }
            _ => return None,
        })
    }
}
