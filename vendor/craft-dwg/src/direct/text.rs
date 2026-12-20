//! Plain lettering with a local STYLE reference. No text layout, rich formatting or
//! third-party document types cross the worker boundary.
use acadrust::entities::{DrawingDirection, EntityType, LineSpacingStyle, MText, Text, TextHorizontalAlignment, TextVerticalAlignment};
use acadrust::types::Vector3;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub style: String,
    pub insert: [f64; 3],
    pub height: f64,
    pub rotation: f64,
    pub value: String,
    pub width_factor: f64,
    pub oblique: f64,
    pub backwards: bool,
    pub upside_down: bool,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Paragraph {
    pub style: String,
    pub insert: [f64; 3],
    pub height: f64,
    pub rotation: f64,
    pub contents: String,
    pub width: f64,
    pub attach: u8,
    pub spacing: f64,
    pub exact: bool,
}

/// Count before copying strings on either side and again on untrusted frames.
/// The codec writes a signed 16-bit UTF-16 length. Stay well below that limit.
pub struct TextBudget(usize);

pub(super) const MAX_TEXT_BYTES: usize = 2 << 20;

impl Default for TextBudget {
    fn default() -> Self {
        Self(MAX_TEXT_BYTES)
    }
}

impl TextBudget {
    pub fn take(&mut self, value: &str, multiline: bool) -> Option<()> {
        let left = self.0.checked_sub(value.len())?;
        let limit = if multiline { 8192 } else { 255 };
        if value.is_empty()
            || value.len() > limit * 3
            || value.encode_utf16().count() > limit
            || value.chars().any(char::is_control)
            || value.contains("%<")
        {
            return None;
        }
        if multiline {
            let mut chars = value.chars();
            while let Some(c) = chars.next() {
                match c {
                    '{' | '}' => return None,
                    '\\' if !matches!(chars.next(), Some('P' | '\\' | '{' | '}')) => return None,
                    _ => {}
                }
            }
        }
        self.0 = left;
        Some(())
    }
}

/// DWG stores an X axis, not an angle. Select a stable principal angle before
/// CREATE so readback and subsequent encodes stay exact. Unstable inputs opt out.
pub fn paragraph_rotation(mut angle: f64) -> Option<f64> {
    if !angle.is_finite() {
        return None;
    }
    for _ in 0..5 {
        let next = angle.sin().atan2(angle.cos());
        if next == angle {
            return Some(angle);
        }
        angle = next;
    }
    None
}

fn placed(insert: [f64; 3], height: f64) -> bool {
    insert.iter().all(|v| v.is_finite()) && height.is_finite() && height > 0.
}

impl Label {
    pub(super) fn valid(&self, budget: &mut TextBudget) -> bool {
        self.valid_geometry() && budget.take(&self.value, false).is_some()
    }

    pub(super) fn generation(&self) -> i16 {
        (2 * i16::from(self.backwards)) | (4 * i16::from(self.upside_down))
    }

    pub(super) fn valid_geometry(&self) -> bool {
        placed(self.insert, self.height)
            && self.rotation.is_finite()
            && self.oblique.is_finite()
            && self.width_factor.is_finite()
            && self.width_factor > 0.
    }

    pub(super) fn native(&self) -> EntityType {
        let [x, y, z] = self.insert;
        EntityType::Text(Text {
            style: self.style.clone(),
            insertion_point: Vector3::new(x, y, z),
            height: self.height,
            rotation: self.rotation,
            value: self.value.clone(),
            width_factor: self.width_factor,
            oblique_angle: self.oblique,
            generation_flags: self.generation(),
            ..Default::default()
        })
    }

    pub(super) fn read(t: &Text, budget: &mut TextBudget) -> Option<Self> {
        if t.style.len() > super::MAX_NAME
            || t.horizontal_alignment != TextHorizontalAlignment::Left
            || t.vertical_alignment != TextVerticalAlignment::Baseline
            || t.alignment_point.is_some()
            || t.generation_flags & !6 != 0
            || t.normal != Vector3::UNIT_Z
            || t.thickness != 0.
        {
            return None;
        }
        budget.take(&t.value, false)?;
        let p = t.insertion_point;
        Some(Self {
            style: t.style.clone(),
            insert: [p.x, p.y, p.z],
            height: t.height,
            rotation: t.rotation,
            value: t.value.clone(),
            width_factor: t.width_factor,
            oblique: t.oblique_angle,
            backwards: t.generation_flags & 2 != 0,
            upside_down: t.generation_flags & 4 != 0,
        })
    }
}

impl Paragraph {
    pub(super) fn valid(&self, budget: &mut TextBudget) -> bool {
        placed(self.insert, self.height)
            && paragraph_rotation(self.rotation) == Some(self.rotation)
            && self.width.is_finite()
            && self.width >= 0.
            && (1..=9).contains(&self.attach)
            && (0.25..=4.).contains(&self.spacing)
            && budget.take(&self.contents, true).is_some()
    }

    pub(super) fn native(&self) -> EntityType {
        let [x, y, z] = self.insert;
        EntityType::MText(Box::new(MText {
            style: self.style.clone(),
            insertion_point: Vector3::new(x, y, z),
            height: self.height,
            rotation: self.rotation,
            value: self.contents.clone(),
            rectangle_width: self.width,
            attachment_point: i16::from(self.attach).into(),
            line_spacing_factor: self.spacing,
            line_spacing_style: if self.exact { LineSpacingStyle::Exactly } else { LineSpacingStyle::AtLeast },
            ..Default::default()
        }))
    }

    pub(super) fn read(t: &MText, budget: &mut TextBudget) -> Option<Self> {
        if t.style.len() > super::MAX_NAME
            || t.normal != Vector3::UNIT_Z
            || t.is_annotative
            || t.drawing_direction != DrawingDirection::LeftToRight
            || t.column_data.column_type != 0
            || t.background_fill_flags != 0
        {
            return None;
        }
        budget.take(&t.value, true)?;
        let p = t.insertion_point;
        Some(Self {
            style: t.style.clone(),
            insert: [p.x, p.y, p.z],
            height: t.height,
            rotation: t.rotation,
            contents: t.value.clone(),
            width: t.rectangle_width,
            attach: t.attachment_point as u8,
            spacing: t.line_spacing_factor,
            exact: t.line_spacing_style == LineSpacingStyle::Exactly,
        })
    }
}
