//! Planar dimensions. Display block ownership and linear point references are checked in links.rs.
use super::{CadDocument, EntityType, Geometry, HashSet, MAX_NAME, Model, TextBudget, valid_name};
use acadrust::{
    entities::dimension::{
        Dimension, DimensionAligned, DimensionAngular2Ln, DimensionAngular3Pt, DimensionArc, DimensionDiameter, DimensionLinear, DimensionOrdinate,
        DimensionRadius,
    },
    types::Vector3,
};
use serde::{Deserialize, Serialize};

pub const MAX_DIM_STYLES: usize = 16;
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct DimFormat {
    pub name: String,
    pub scale: f64,
    pub arrow: f64,
    pub height: f64,
    pub gap: f64,
    pub decimals: u8,
    pub offset: f64,
    pub extend: f64,
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum Measure {
    Angle { a: [f64; 2], b: [f64; 2], vertex: [f64; 2], arc: Option<[f64; 2]> },
    ArcLength { a: [f64; 2], b: [f64; 2], center: [f64; 2] },
    Ordinate { feature: [f64; 2], leader: [f64; 2], x: bool },
    Linear { a: [f64; 2], b: [f64; 2], rotation: Option<f64> },
    Radial { point: [f64; 2], diameter: bool },
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub display: Option<String>,
    /// Both extension origins snap to a single line, in start/end order.
    pub line: Option<u64>,
    pub measure: Measure,
    pub at: [f64; 2],
    pub mid: [f64; 2],
    pub moved: bool,
    pub rotation: f64,
    pub value: f64,
    pub style: String,
    pub text: String,
}
fn xy(v: Vector3) -> Option<[f64; 2]> {
    (v.z == 0.).then_some([v.x, v.y])
}
fn v([x, y]: [f64; 2]) -> Vector3 {
    Vector3::new(x, y, 0.)
}
impl Annotation {
    pub(super) fn valid(&self, text: &mut TextBudget) -> bool {
        let finite = |p: [f64; 2]| p.iter().all(|n| n.is_finite());
        finite(self.at)
            && finite(self.mid)
            && self.rotation.is_finite()
            && self.value.is_finite()
            && self.value > 0.
            && valid_name(&self.style)
            && (self.text.is_empty() || text.take(&self.text, false).is_some())
            && match self.measure {
                Measure::Angle { a, b, vertex, arc } => {
                    finite(a) && finite(b) && finite(vertex) && a != b && arc.map_or(a != vertex && b != vertex, |p| finite(p) && vertex != self.at)
                }
                Measure::ArcLength { a, b, center } => finite(a) && finite(b) && finite(center) && a != b && a != center && b != center,
                Measure::Ordinate { feature, leader, x } => {
                    finite(feature) && finite(leader) && feature != leader && {
                        let axis = usize::from(!x);
                        (feature[axis] - self.at[axis]).abs() == self.value
                    }
                }
                Measure::Linear { a, b, rotation } => finite(a) && finite(b) && a != b && rotation.is_none_or(f64::is_finite),
                Measure::Radial { point, .. } => finite(point) && point != self.at,
            }
    }
    pub(super) fn read(d: &Dimension, doc: &CadDocument, text: &mut TextBudget) -> Option<Self> {
        let b = d.base();
        if b.block_name.len() > MAX_NAME
            || b.style_name.len() > MAX_NAME
            || b.normal != Vector3::UNIT_Z
            || b.insertion_point != Vector3::ZERO
            || b.flip_arrow1
            || b.flip_arrow2
        {
            return None;
        }
        if !b.text.is_empty() {
            text.take(&b.text, false)?;
        }
        let (measure, at) = match d {
            Dimension::Angular2Ln(l) => (
                Measure::Angle { a: xy(l.first_point)?, b: xy(l.second_point)?, vertex: xy(l.angle_vertex)?, arc: Some(xy(l.dimension_arc)?) },
                l.definition_point,
            ),
            Dimension::Angular3Pt(l) => {
                (Measure::Angle { a: xy(l.first_point)?, b: xy(l.second_point)?, vertex: xy(l.angle_vertex)?, arc: None }, l.definition_point)
            }
            Dimension::Arc(l) if !l.is_partial && !l.has_leader && l.arc_start_parameter == 0. && l.arc_end_parameter == 0. => (
                Measure::ArcLength { a: xy(l.first_extension_point)?, b: xy(l.second_extension_point)?, center: xy(l.center_point)? },
                l.definition_point,
            ),
            Dimension::Ordinate(l) if b.horizontal_direction == 0. => {
                (Measure::Ordinate { feature: xy(l.feature_location)?, leader: xy(l.leader_endpoint)?, x: l.is_ordinate_type_x }, l.definition_point)
            }
            Dimension::Linear(l) if l.ext_line_rotation == 0. => {
                (Measure::Linear { a: xy(l.first_point)?, b: xy(l.second_point)?, rotation: Some(l.rotation) }, l.definition_point)
            }
            Dimension::Aligned(l) if l.ext_line_rotation == 0. => {
                (Measure::Linear { a: xy(l.first_point)?, b: xy(l.second_point)?, rotation: None }, l.definition_point)
            }
            Dimension::Radius(r) if r.leader_length == 0. => (Measure::Radial { point: xy(r.definition_point)?, diameter: false }, r.angle_vertex),
            Dimension::Diameter(r) if r.leader_length == 0. => (Measure::Radial { point: xy(r.angle_vertex)?, diameter: true }, r.definition_point),
            _ => return None,
        };
        Some(Self {
            display: (!b.block_name.is_empty()).then(|| b.block_name.clone()),
            line: super::links::read(doc, &b.common, &measure)?,
            measure,
            at: xy(at)?,
            mid: xy(b.text_middle_point)?,
            moved: b.text_user_positioned,
            rotation: b.text_rotation,
            value: b.actual_measurement,
            style: b.style_name.clone(),
            text: b.text.clone(),
        })
    }
    pub(super) fn native(&self) -> EntityType {
        let at = v(self.at);
        let mut d = match self.measure {
            Measure::Angle { a, b, vertex, arc: Some(p) } => Dimension::Angular2Ln(DimensionAngular2Ln {
                first_point: v(a),
                second_point: v(b),
                angle_vertex: v(vertex),
                dimension_arc: v(p),
                definition_point: at,
                ..Default::default()
            }),
            Measure::Angle { a, b, vertex, arc: None } => Dimension::Angular3Pt(DimensionAngular3Pt {
                first_point: v(a),
                second_point: v(b),
                angle_vertex: v(vertex),
                definition_point: at,
                ..Default::default()
            }),
            Measure::ArcLength { a, b, center } => Dimension::Arc(DimensionArc {
                first_extension_point: v(a),
                second_extension_point: v(b),
                center_point: v(center),
                definition_point: at,
                ..Default::default()
            }),
            Measure::Ordinate { feature, leader, x } => Dimension::Ordinate(DimensionOrdinate {
                feature_location: v(feature),
                leader_endpoint: v(leader),
                is_ordinate_type_x: x,
                definition_point: at,
                ..Default::default()
            }),
            Measure::Linear { a, b, rotation: Some(angle) } => {
                Dimension::Linear(DimensionLinear { definition_point: at, ..DimensionLinear::rotated(v(a), v(b), angle) })
            }
            Measure::Linear { a, b, rotation: None } => {
                Dimension::Aligned(DimensionAligned { definition_point: at, ..DimensionAligned::new(v(a), v(b)) })
            }
            Measure::Radial { point, diameter: false } => Dimension::Radius(DimensionRadius::new(at, v(point))),
            Measure::Radial { point, diameter: true } => Dimension::Diameter(DimensionDiameter::new(v(point), at)),
        };
        let b = d.base_mut();
        if let Some(name) = &self.display {
            b.block_name.clone_from(name);
        }
        b.text_middle_point = v(self.mid);
        b.text_user_positioned = self.moved;
        b.text_rotation = self.rotation;
        b.actual_measurement = self.value;
        b.text.clone_from(&self.text);
        b.style_name.clone_from(&self.style);
        EntityType::Dimension(Box::new(d))
    }
}
fn builtin(metric: bool) -> &'static str {
    if metric { "ISO-25" } else { "Standard" }
}
impl Model {
    pub fn valid_dimensions(&self) -> bool {
        if self.dim_formats.len() > MAX_DIM_STYLES || self.current_dim > self.dim_formats.len() {
            return false;
        }
        let mut names = HashSet::from(["STANDARD".to_owned(), "ISO-25".to_owned()]);
        self.dim_formats.iter().all(|s| {
            valid_name(&s.name)
                && names.insert(s.name.to_uppercase())
                && s.decimals <= 8
                && s.height > 0.
                && s.scale > 0.
                && [s.scale, s.height, s.arrow, s.gap, s.offset, s.extend].iter().all(|n| n.is_finite() && *n >= 0.)
        }) && self.spaces().flat_map(|(_, o)| o).all(|o| match &o.geometry {
            Geometry::Dimension(a) => {
                a.style == "Standard" || a.style == builtin(self.metric && !self.bare()) || self.dim_formats.iter().any(|s| s.name == a.style)
            }
            _ => true,
        })
    }
}
// Extra styles inherit the template's current style. Handle 0 is not a style;
// index zero here denotes the template default, not a null DWG reference.
pub(super) fn read(doc: &CadDocument, profile: super::Profile) -> Option<(Vec<DimFormat>, usize)> {
    let metric = doc.header.measurement == 1 && profile.standard();
    let base = doc.dim_styles.get(builtin(metric))?;
    let mut current = (base.handle == doc.header.current_dimstyle_handle).then_some(0);
    let mut formats = Vec::new();
    for s in doc.dim_styles.iter() {
        if s.name == "Standard" || s.name == builtin(metric) {
            continue;
        }
        if formats.len() >= MAX_DIM_STYLES || !valid_name(&s.name) || s.dimtxsty_handle != base.dimtxsty_handle {
            return None;
        }
        formats.push(DimFormat {
            name: s.name.clone(),
            scale: s.dimscale,
            arrow: s.dimasz,
            height: s.dimtxt,
            gap: s.dimgap,
            decimals: s.dimdec.try_into().ok()?,
            offset: s.dimexo,
            extend: s.dimexe,
        });
        if s.handle == doc.header.current_dimstyle_handle {
            current = Some(formats.len());
        }
    }
    Some((formats, current?))
}
pub(super) fn install(doc: &mut CadDocument, m: &Model) -> Option<()> {
    for (i, f) in m.dim_formats.iter().enumerate() {
        let mut s = doc.dim_styles.get(builtin(m.metric && !m.bare()))?.clone();
        s.handle = doc.allocate_handle();
        s.name.clone_from(&f.name);
        s.dimscale = f.scale;
        s.dimasz = f.arrow;
        s.dimtxt = f.height;
        s.dimgap = f.gap;
        s.dimdec = i16::from(f.decimals);
        s.dimexo = f.offset;
        s.dimexe = f.extend;
        if i + 1 == m.current_dim {
            let h = &mut doc.header;
            h.current_dimstyle_handle = s.handle;
            h.current_dimstyle_name.clone_from(&s.name);
            h.dim_scale = s.dimscale;
            h.dim_arrow_size = s.dimasz;
            h.dim_text_height = s.dimtxt;
            h.dim_line_gap = s.dimgap;
            h.dim_decimal_places = s.dimdec;
            h.dim_ext_line_offset = s.dimexo;
            h.dim_ext_line_extension = s.dimexe;
        }
        doc.dim_styles.add(s).ok()?;
    }
    Some(())
}
