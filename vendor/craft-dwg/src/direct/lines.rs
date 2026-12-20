//! Local linetypes and graphics properties. Use names across the
//! worker boundary; DWG table handles are assigned before writing entities.
use super::{MAX_NAME, Model, valid_name};
use acadrust::{
    CadDocument,
    tables::{LineType, LineTypeElement},
    types::{LineWeight, Transparency},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_PATTERNS: usize = 32;
pub const MAX_DASHES: usize = 64;
pub const MAX_CAPTION: usize = 255;
const BUILTINS: [&str; 3] = ["ByLayer", "ByBlock", "Continuous"];

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedText {
    pub index: usize,
    pub text: String,
    pub style: String,
    pub scale: f64,
    pub rotation: f64,
    pub absolute: bool,
    pub offset: [f64; 2],
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub labels: Vec<EmbeddedText>,
    pub name: String,
    pub description: String,
    pub dashes: Vec<f64>,
}

impl Pattern {
    pub(super) fn length(&self) -> f64 {
        self.dashes.iter().map(|n| n.abs()).sum()
    }

    fn valid(&self) -> bool {
        valid_name(&self.name)
            && self.description.len() <= MAX_CAPTION
            && !self.description.chars().any(char::is_control)
            && (1..=MAX_DASHES).contains(&self.dashes.len())
            && self.length().is_finite()
            && self.length() > 0.
    }
}

/// The writer silently maps non-standard hundredths of a millimetre to
/// Default. Reject them instead of changing an explicit weight.
pub(super) fn weight(value: i16) -> bool {
    let w = LineWeight::from_value(value);
    LineWeight::from_dwg_index(w.to_dwg_index()) == w
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Alpha {
    ByLayer,
    ByBlock,
    Percent(u8),
}

impl Alpha {
    pub(super) fn native(self) -> Option<Transparency> {
        match self {
            Self::ByLayer => Some(Transparency::ByLayer),
            Self::ByBlock => Some(Transparency::ByBlock),
            Self::Percent(p @ 0..=90) => Some(Transparency::Explicit(u8::try_from((u16::from(p) * 255).div_ceil(100)).ok()?)),
            _ => None,
        }
    }

    pub(super) fn read(t: Transparency) -> Option<Self> {
        let value = match t {
            Transparency::ByLayer => Self::ByLayer,
            Transparency::ByBlock => Self::ByBlock,
            Transparency::Explicit(a) => Self::Percent(u8::try_from((u16::from(a) * 100 + 127) / 255).ok()?),
        };
        (value.native()? == t).then_some(value)
    }
}

impl Model {
    pub fn valid_lines(&self) -> bool {
        if self.patterns.len() > MAX_PATTERNS {
            return false;
        }
        let mut folded: HashSet<_> = BUILTINS.map(str::to_uppercase).into_iter().collect();
        let mut names: HashSet<_> = BUILTINS.into_iter().collect();
        for p in &self.patterns {
            if !p.valid() || !folded.insert(p.name.to_uppercase()) {
                return false;
            }
            let mut used = HashSet::new();
            for label in &p.labels {
                if !self.profile.database()
                    || label.index >= p.dashes.len()
                    || !used.insert(label.index)
                    || label.text.is_empty()
                    || label.text.len() > MAX_CAPTION
                    || label.text.chars().any(char::is_control)
                    || !self.styles.iter().any(|t| t.name == label.style)
                    || !label.scale.is_finite()
                    || label.scale <= 0.
                    || !label.rotation.is_finite()
                    || !label.offset.iter().all(|n| n.is_finite())
                {
                    return false;
                }
            }
            names.insert(p.name.as_str());
        }
        names.contains(self.celtype.as_str())
            && self.layers.iter().all(|(_, _, l)| {
                l.description.len() <= super::MAX_DESCRIPTION
                    && !l.description.chars().any(char::is_control)
                    && !matches!(l.linetype.as_str(), "ByLayer" | "ByBlock")
                    && names.contains(l.linetype.as_str())
                    && weight(l.weight)
                    && l.transparency <= 90
            })
            && self
                .spaces()
                .flat_map(|(_, objects)| objects)
                .all(|o| names.contains(o.linetype.as_str()) && weight(o.weight) && o.scale.is_finite() && o.scale > 0. && o.alpha.native().is_some())
    }
}

pub(super) fn read(doc: &CadDocument, database: bool) -> Option<(Vec<Pattern>, String)> {
    let mut patterns = Vec::new();
    let mut current = None;
    let mut handles = HashSet::new();
    for t in doc.line_types.iter() {
        if handles.len() >= MAX_PATTERNS + 3 || t.name.len() > MAX_NAME || t.handle.is_null() || !handles.insert(t.handle) {
            return None;
        }
        if t.handle == doc.header.current_linetype_handle {
            current = Some(t.name.clone());
        }
        if BUILTINS.contains(&t.name.as_str()) {
            if !t.elements.is_empty() || t.pattern_length != 0. || t.xref_dependent || !t.xref_block_record_handle.is_null() {
                return None;
            }
            continue;
        }
        if t.elements.len() > MAX_DASHES
            || t.description.len() > MAX_CAPTION
            || t.alignment != 'A'
            || t.xref_dependent
            || !t.xref_block_record_handle.is_null()
        {
            return None;
        }
        let mut labels = Vec::new();
        for (index, e) in t.elements.iter().enumerate() {
            let Some(c) = &e.complex else { continue };
            let text = c.text()?;
            if !database || c.upright || c.source_flags & !3 != 0 || text.len() > MAX_CAPTION {
                return None;
            }
            let style = doc.text_styles.iter().take(super::MAX_STYLES).find(|s| s.handle == c.style_handle)?;
            if style.name.len() > MAX_NAME {
                return None;
            }
            labels.push(EmbeddedText {
                index,
                text: text.into(),
                style: style.name.clone(),
                scale: c.scale,
                rotation: c.rotation,
                absolute: c.absolute_rotation,
                offset: c.offset,
            });
        }
        let pattern =
            Pattern { labels, name: t.name.clone(), description: t.description.clone(), dashes: t.elements.iter().map(|e| e.length).collect() };
        if pattern.length() != t.pattern_length
            && (!database || !t.pattern_length.is_finite() || (pattern.length() - t.pattern_length).abs() > 1.0e-12_f64 * pattern.length())
        {
            return None;
        }
        patterns.push(pattern);
    }
    if handles.len() != patterns.len() + 3 {
        return None;
    }
    Some((patterns, current?))
}

pub(super) fn install(doc: &mut CadDocument, model: &Model) -> Option<()> {
    for p in &model.patterns {
        let mut t = LineType::new(&p.name);
        t.handle = doc.allocate_handle();
        t.description.clone_from(&p.description);
        t.elements = p.dashes.iter().map(|&length| LineTypeElement { length, complex: None }).collect();
        t.pattern_length = p.length();
        doc.line_types.add(t).ok()?;
    }
    doc.header.current_linetype_handle = doc.line_types.get(&model.celtype)?.handle;
    doc.header.current_linetype_name.clone_from(&model.celtype);
    Some(())
}
