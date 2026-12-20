//! Drawing units need not match the pattern library (MEASUREMENT). A bare
//! source has neither the CADCraft dictionary nor a configured
//! printer. It is never a standalone CREATE template.
use super::{CadDocument, Model, ObjectType, Vector2};
use acadrust::types::Vector3;
use serde::{Deserialize, Serialize};
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub dim_scale: f64,
    pub dim_decimals: i16,
    pub dim_above: i16,
    pub dim_inside: bool,
    pub point_mode: i16,
    pub point_size: f64,
    pub entity_scale: f64,
    pub linear: i16,
    pub angular: i16,
    pub angle_precision: i16,
    pub angle_base: f64,
    pub clockwise: bool,
    pub fill: bool,
    pub fillet: f64,
    pub units: i16,
    pub precision: i16,
    pub mirror_text: bool,
    pub insertion: [f64; 3],
    pub min: [f64; 2],
    pub max: [f64; 2],
}
impl Settings {
    pub(super) fn valid(&self) -> bool {
        (0..=24).contains(&self.units)
            && self.dim_scale.is_finite()
            && self.dim_scale >= 0.
            && (0..=8).contains(&self.dim_decimals)
            && (0..=4).contains(&self.dim_above)
            && (0..=100).contains(&self.point_mode)
            && self.point_mode % 32 <= 4
            && self.point_size.is_finite()
            && self.entity_scale.is_finite()
            && self.entity_scale > 0.
            && (0..=8).contains(&self.precision)
            && (1..=5).contains(&self.linear)
            && (0..=4).contains(&self.angular)
            && (0..=8).contains(&self.angle_precision)
            && self.angle_base.is_finite()
            && self.fillet.is_finite()
            && self.fillet >= 0.
            && self.insertion.iter().chain(&self.min).chain(&self.max).all(|n| n.is_finite())
            && self.min[0] <= self.max[0]
            && self.min[1] <= self.max[1]
    }
    pub(super) fn read(doc: &CadDocument) -> Self {
        let h = &doc.header;
        let p = h.model_space_insertion_base;
        Self {
            dim_scale: h.dim_scale,
            dim_decimals: h.dim_decimal_places,
            dim_above: h.dim_text_above,
            dim_inside: h.dim_text_inside_horizontal,
            point_mode: h.point_display_mode,
            point_size: h.point_display_size,
            entity_scale: h.current_entity_linetype_scale,
            linear: h.linear_unit_format,
            angular: h.angular_unit_format,
            angle_precision: h.angular_unit_precision,
            angle_base: h.angle_base,
            clockwise: h.angle_direction == 1,
            fill: h.fill_mode,
            fillet: h.fillet_radius,
            units: h.insertion_units,
            precision: h.linear_unit_precision,
            mirror_text: h.mirror_text,
            insertion: [p.x, p.y, p.z],
            min: [h.model_space_limits_min.x, h.model_space_limits_min.y],
            max: [h.model_space_limits_max.x, h.model_space_limits_max.y],
        }
    }
    pub(super) fn install(&self, doc: &mut CadDocument) {
        let h = &mut doc.header;
        h.dim_scale = self.dim_scale;
        h.dim_decimal_places = self.dim_decimals;
        h.dim_text_above = self.dim_above;
        h.dim_text_inside_horizontal = self.dim_inside;
        h.point_display_mode = self.point_mode;
        h.point_display_size = self.point_size;
        h.current_entity_linetype_scale = self.entity_scale;
        h.linear_unit_format = self.linear;
        h.angular_unit_format = self.angular;
        h.angular_unit_precision = self.angle_precision;
        h.angle_base = self.angle_base;
        h.angle_direction = i16::from(self.clockwise);
        h.fill_mode = self.fill;
        h.fillet_radius = self.fillet;
        h.insertion_units = self.units;
        h.linear_unit_precision = self.precision;
        h.mirror_text = self.mirror_text;
        let [x, y, z] = self.insertion;
        h.model_space_insertion_base = Vector3::new(x, y, z);
        h.model_space_limits_min = Vector2::new(self.min[0], self.min[1]);
        h.model_space_limits_max = Vector2::new(self.max[0], self.max[1]);
    }
}
/// Layout count alone cannot identify a template. A plain source uses the
/// Standard dimension family even with metric hatch units and many sheets.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Profile {
    Standard,
    Plain,
    Paper,
    DatabasePlain,
    DatabasePaper,
    DatabaseStandard,
}
impl Profile {
    pub fn database(self) -> bool {
        matches!(self, Self::DatabasePlain | Self::DatabasePaper | Self::DatabaseStandard)
    }
    pub fn standard(self) -> bool {
        matches!(self, Self::Standard | Self::DatabaseStandard)
    }
    pub fn unset(self) -> bool {
        matches!(self, Self::Plain | Self::DatabasePlain)
    }
    pub fn marker(self) -> &'static [u8] {
        match self {
            Self::Standard => super::SOURCE,
            Self::Plain => b"source-plain-v1",
            Self::Paper => b"source-paper-v1",
            Self::DatabasePlain => b"database-plain-v1",
            Self::DatabasePaper => b"database-paper-v1",
            Self::DatabaseStandard => b"database-standard-v1",
        }
    }
    pub fn from_marker(marker: &[u8]) -> Option<Self> {
        [Self::Standard, Self::Plain, Self::Paper, Self::DatabasePlain, Self::DatabasePaper, Self::DatabaseStandard]
            .into_iter()
            .find(|p| p.marker() == marker)
    }
}
impl Model {
    pub(super) fn bare(&self) -> bool {
        !self.profile.standard()
    }
}
pub(super) fn profile(doc: &CadDocument, database: bool) -> Option<Profile> {
    if super::template_matches(doc) {
        return Some(if database { Profile::DatabaseStandard } else { Profile::Standard });
    }
    if !database && (doc.drawing_variable("DIMASSOC").is_some() || doc.drawing_variable("HIDETEXT").is_some()) {
        return None;
    }
    let mut profile = None;
    let mut count = 0;
    let mut model = false;
    for obj in doc.objects.values() {
        let ObjectType::Layout(l) = obj else { continue };
        if !l.plot_printer_name.is_empty() || (l.name == "Model") != (l.block_record == doc.header.model_space_block_handle) {
            return None;
        }
        let empty = l.paper_size.is_empty() && l.paper_width == 0. && l.paper_height == 0.;
        if l.name == "Model" {
            if model || (!empty && !database) {
                return None;
            }
            model = true;
            continue;
        }
        count += 1;
        let kind = if empty { Profile::Plain } else { Profile::Paper };
        if count > super::MAX_SHEETS || profile.replace(kind).is_some_and(|p| p != kind) {
            return None;
        }
    }
    if !model || count != doc.block_records.iter().filter(|b| b.is_paper_space()).count() {
        return None;
    }
    match (database, profile?) {
        (true, Profile::Plain) => Some(Profile::DatabasePlain),
        (true, Profile::Paper) => Some(Profile::DatabasePaper),
        (_, p) => Some(p),
    }
}
