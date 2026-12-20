//! Local STYLE records. Font identifiers are data, never worker file paths.
use super::{Geometry, Model, valid_name};
use acadrust::{CadDocument, tables::TextStyle};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_STYLES: usize = 32;
pub const MAX_FONT: usize = 255;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub name: String,
    pub font: String,
    pub big_font: String,
    pub height: f64,
    pub width: f64,
    pub oblique: f64,
    pub backwards: bool,
    pub upside_down: bool,
    pub vertical: bool,
}

fn font_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_FONT
        && s.trim() == s
        && !matches!(s, "." | "..")
        && !s.chars().any(|c| c.is_control() || "<>/\\\":?*|".contains(c))
}

impl Style {
    pub fn valid(&self) -> bool {
        valid_name(&self.name)
            && font_name(&self.font)
            && (self.big_font.is_empty() || font_name(&self.big_font))
            && self.height.is_finite()
            && self.height >= 0.
            && self.width > 0.
            && self.width <= 100.
            && self.oblique.abs() <= 85_f64.to_radians()
    }
}

/// The codec can silently write a null pointer for an unknown style. Require
/// exact names as well as uniqueness under case folding, including in blocks.
impl Model {
    pub fn valid_styles(&self) -> bool {
        if self.styles.len() > MAX_STYLES || self.styles.first().is_none_or(|s| s.name != "Standard") || self.current_style >= self.styles.len() {
            return false;
        }
        let mut folded = HashSet::new();
        if !self.styles.iter().all(|s| s.valid() && folded.insert(s.name.to_uppercase())) {
            return false;
        }
        let names: HashSet<_> = self.styles.iter().map(|s| s.name.as_str()).collect();
        self.spaces().flat_map(|(_, objects)| objects).all(|o| match &o.geometry {
            Geometry::Text(t) => names.contains(t.style.as_str()),
            Geometry::MText(t) => names.contains(t.style.as_str()),
            Geometry::AttDef(a) => names.contains(a.text.style.as_str()),
            Geometry::Insert(r) => r.attributes.iter().all(|a| names.contains(a.text.style.as_str())),
            _ => true,
        })
    }
}

pub(super) fn read(doc: &CadDocument, database: bool) -> Option<(Vec<Style>, usize)> {
    let mut styles = Vec::new();
    let mut current = None;
    let mut handles = HashSet::new();
    for t in doc.text_styles.iter() {
        if styles.len() >= MAX_STYLES
            || !valid_name(&t.name)
            || t.handle.is_null()
            || !handles.insert(t.handle)
            || t.annotative
            || t.is_shape_file
            || t.xref_dependent
            // Some writers use the owning STYLE control here. Never
            // interpret a reference to a real block as local ownership.
            || (!t.xref_block_record_handle.is_null() && (!database || t.xref_block_record_handle!=doc.text_styles.handle()))
            || (!t.true_type_font.is_empty() && (!database || !font_name(&t.true_type_font)))
            || !font_name(&t.font_file)
            || (!t.big_font_file.is_empty() && !font_name(&t.big_font_file))
        {
            return None;
        }
        if t.handle == doc.header.current_text_style_handle {
            current = Some(styles.len());
        }
        styles.push(Style {
            name: t.name.clone(),
            font: t.font_file.clone(),
            big_font: t.big_font_file.clone(),
            height: t.height,
            width: t.width_factor,
            oblique: t.oblique_angle,
            backwards: t.flags.backward,
            upside_down: t.flags.upside_down,
            vertical: t.is_vertical,
        });
    }
    let mut active = current?;
    if database {
        let standard = styles.iter().position(|s| s.name == "Standard")?;
        styles.swap(0, standard);
        active = if active == 0 {
            standard
        } else if active == standard {
            0
        } else {
            active
        };
    }
    Some((styles, active))
}

pub(super) fn install(doc: &mut CadDocument, model: &Model) -> Option<()> {
    for (i, style) in model.styles.iter().enumerate() {
        // Reuse Standard's handle: DIMSTYLE and other template records reference it.
        if i != 0 {
            let mut item = TextStyle::new(&style.name);
            item.handle = doc.allocate_handle();
            doc.text_styles.add(item).ok()?;
        }
        let t = doc.text_styles.get_mut(&style.name)?;
        t.font_file.clone_from(&style.font);
        t.big_font_file.clone_from(&style.big_font);
        t.height = style.height;
        t.width_factor = style.width;
        t.oblique_angle = style.oblique;
        t.flags.backward = style.backwards;
        t.flags.upside_down = style.upside_down;
        t.is_vertical = style.vertical;
        if i == model.current_style {
            doc.header.current_text_style_handle = t.handle;
            doc.header.current_text_style_name.clone_from(&style.name);
        }
    }
    Some(())
}
