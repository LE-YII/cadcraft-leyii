//! Single-line ATTDEFs are ordinary owned entities. ATTRIBs instead belong to
//! one INSERT, are already in its owner's coordinates, and end with SEQEND.
use super::{Geometry, Label, Model, Object, Reference, TextBudget};
use acadrust::entities::{AttributeDefinition, AttributeEntity, AttributeFlags, EntityType, HorizontalAlignment, VerticalAlignment};
use acadrust::types::Vector3;
use acadrust::{CadDocument, Handle};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const MAX_ATTRIBUTES: usize = 64;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Attribute {
    pub tag: String,
    pub prompt: String,
    pub text: Label,
    pub invisible: bool,
    pub constant: bool,
    pub verify: bool,
    pub preset: bool,
    pub locked: bool,
}

impl TextBudget {
    /// A tag is mandatory; prompts, defaults and instance values may be empty.
    pub fn attribute(&mut self, tag: &str, prompt: &str, value: &str) -> Option<()> {
        self.take(tag, false)?;
        if tag.chars().any(char::is_whitespace) {
            return None;
        }
        for s in [prompt, value] {
            if !s.is_empty() {
                self.take(s, false)?;
            }
        }
        Some(())
    }
}

impl Attribute {
    pub(super) fn valid(&self, budget: &mut TextBudget) -> bool {
        self.text.valid_geometry() && budget.attribute(&self.tag, &self.prompt, &self.text.value).is_some()
    }

    pub(super) fn bytes(&self) -> usize {
        self.tag.len() + self.prompt.len() + self.text.value.len()
    }

    fn flags(&self) -> AttributeFlags {
        AttributeFlags { invisible: self.invisible, constant: self.constant, verify: self.verify, preset: self.preset, ..Default::default() }
    }

    pub(super) fn definition(&self) -> EntityType {
        let t = &self.text;
        let [x, y, z] = t.insert;
        let mut a = AttributeDefinition::new(self.tag.clone(), self.prompt.clone(), t.value.clone());
        a.text_style.clone_from(&t.style);
        a.insertion_point = Vector3::new(x, y, z);
        a.height = t.height;
        a.rotation = t.rotation;
        a.width_factor = t.width_factor;
        a.oblique_angle = t.oblique;
        a.text_generation_flags = t.generation();
        a.flags = self.flags();
        a.lock_position = self.locked;
        EntityType::AttributeDefinition(a)
    }

    fn instance(&self) -> AttributeEntity {
        let t = &self.text;
        let [x, y, z] = t.insert;
        let mut a = AttributeEntity::new(self.tag.clone(), t.value.clone());
        a.text_style.clone_from(&t.style);
        a.insertion_point = Vector3::new(x, y, z);
        a.height = t.height;
        a.rotation = t.rotation;
        a.width_factor = t.width_factor;
        a.oblique_angle = t.oblique;
        a.text_generation_flags = t.generation();
        a.flags = self.flags();
        a.lock_position = self.locked;
        a
    }

    pub(super) fn read_definition(a: &AttributeDefinition, budget: &mut TextBudget) -> Option<Self> {
        if a.is_multiline
            || a.embedded_mtext.is_some()
            || a.text_style.len() > super::MAX_NAME
            || a.normal != Vector3::UNIT_Z
            || a.horizontal_alignment != HorizontalAlignment::Left
            || a.vertical_alignment != VerticalAlignment::Baseline
            || a.thickness != 0.
            || a.field_length != 0
            || a.text_generation_flags & !6 != 0
            || a.flags.annotative
            || a.flags.locked_position
        {
            return None;
        }
        budget.attribute(&a.tag, &a.prompt, &a.default_value)?;
        let p = a.insertion_point;
        Some(Self {
            tag: a.tag.clone(),
            prompt: a.prompt.clone(),
            invisible: a.flags.invisible,
            constant: a.flags.constant,
            verify: a.flags.verify,
            preset: a.flags.preset,
            locked: a.lock_position,
            text: Label {
                style: a.text_style.clone(),
                insert: [p.x, p.y, p.z],
                height: a.height,
                rotation: a.rotation,
                width_factor: a.width_factor,
                oblique: a.oblique_angle,
                backwards: a.text_generation_flags & 2 != 0,
                upside_down: a.text_generation_flags & 4 != 0,
                value: a.default_value.clone(),
            },
        })
    }

    pub(super) fn read_instance(a: &AttributeEntity, budget: &mut TextBudget) -> Option<Self> {
        if a.is_multiline
            || a.embedded_mtext.is_some()
            || a.text_style.len() > super::MAX_NAME
            || a.normal != Vector3::UNIT_Z
            || a.horizontal_alignment != HorizontalAlignment::Left
            || a.vertical_alignment != VerticalAlignment::Baseline
            || a.thickness != 0.
            || a.field_length != 0
            || a.text_generation_flags & !6 != 0
            || a.flags.annotative
            || a.flags.locked_position
        {
            return None;
        }
        budget.attribute(&a.tag, "", &a.value)?;
        let p = a.insertion_point;
        Some(Self {
            tag: a.tag.clone(),
            prompt: String::new(),
            invisible: a.flags.invisible,
            constant: a.flags.constant,
            verify: a.flags.verify,
            preset: a.flags.preset,
            locked: a.lock_position,
            text: Label {
                style: a.text_style.clone(),
                insert: [p.x, p.y, p.z],
                height: a.height,
                rotation: a.rotation,
                width_factor: a.width_factor,
                oblique: a.oblique_angle,
                backwards: a.text_generation_flags & 2 != 0,
                upside_down: a.text_generation_flags & 4 != 0,
                value: a.value.clone(),
            },
        })
    }
}

/// Match by definition order, excluding constants. Never guess which of two
/// duplicate tags was intended or synthesize missing values on a stale INSERT.
fn visit(model: &Model, mut f: impl FnMut(&Object, &Reference, &[&Object]) -> Option<()>) -> Option<()> {
    let mut schemas = HashMap::new();
    for block in &model.blocks {
        let mut tags = HashSet::new();
        let mut defs = Vec::new();
        for o in &block.objects {
            let Geometry::AttDef(a) = &o.geometry else { continue };
            if tags.len() >= MAX_ATTRIBUTES || !tags.insert(a.tag.to_ascii_uppercase()) {
                return None;
            }
            if !a.constant {
                defs.push(o);
            }
        }
        schemas.insert(block.name.as_str(), defs);
    }
    for o in model.spaces().flat_map(|(_, objects)| objects) {
        let Geometry::Insert(r) = &o.geometry else { continue };
        let defs = schemas.get(r.name.as_str())?;
        if defs.len() != r.attributes.len() {
            return None;
        }
        // Retained sources may order instances differently, but every tag
        // must still resolve once to the same nonconstant definition.
        let reordered;
        let defs: &[&Object] = if model.profile.database() {
            let mut used = HashSet::new();
            reordered = r
                .attributes
                .iter()
                .map(|a| {
                    if !used.insert(a.tag.as_str()) {
                        return None;
                    }
                    defs.iter().copied().find(|def| matches!(&def.geometry, Geometry::AttDef(d) if a.tag==d.tag))
                })
                .collect::<Option<Vec<_>>>()?;
            &reordered
        } else {
            defs
        };
        for (def, a) in defs.iter().zip(&r.attributes) {
            let Geometry::AttDef(d) = &def.geometry else { return None };
            if a.tag != d.tag || a.constant || !a.prompt.is_empty() || a.verify || a.preset {
                return None;
            }
        }
        if !defs.is_empty() {
            f(o, r, defs)?;
        }
    }
    Some(())
}

pub(super) fn valid(model: &Model) -> bool {
    let mut last = model.spaces().flat_map(|(_, objects)| objects).map(|o| o.handle).max().unwrap_or(0);
    // Account for implicit VERTEX and SEQEND records allocated by the codec.
    for o in model.spaces().flat_map(|(_, objects)| objects) {
        if matches!(&o.geometry,Geometry::Dimension(a) if a.line.is_some()) {
            let Some(end) = last.checked_add(2) else { return false };
            last = end;
        }
        if let Geometry::Curve(c @ (super::Curve::Path { .. } | super::Curve::Mesh { .. })) = &o.geometry {
            let Some(end) = c.cost().and_then(|n| last.checked_add(n as u64)) else { return false };
            last = end;
        }
    }
    visit(model, |_, _, defs| {
        last = last.checked_add(defs.len() as u64 + 1)?;
        Some(())
    })
    .is_some()
        && last <= u64::from(u32::MAX)
}

// Like the editor, inherit the definition's colour and substitute the
// reference's layer only for an inherited layer zero.
fn layer<'a>(model: &'a Model, owner: &Object, def: &Object) -> Option<&'a str> {
    let index = if def.layer == 0 { owner.layer } else { def.layer };
    Some(&model.layers.get(index)?.0)
}

/// Allocate children after every editable entity, including those in blocks.
/// The editor has no persistent handles for these structural records.
pub(super) fn attach(doc: &mut CadDocument, model: &Model) -> Option<()> {
    visit(model, |o, r, defs| {
        let owner = Handle::new(o.handle);
        let mut children = Vec::new();
        for (a, def) in r.attributes.iter().zip(defs) {
            let mut child = a.instance();
            child.common.handle = doc.allocate_handle();
            child.common.owner_handle = owner;
            child.common.layer = layer(model, o, def)?.into();
            def.apply_properties(&mut child.common)?;
            child.attdef_handle = Handle::new(def.handle);
            children.push(child);
        }
        let end = doc.allocate_handle();
        let EntityType::Insert(i) = doc.get_entity_mut(owner)? else { return None };
        i.attributes = children;
        i.seqend_handle = Some(end);
        Some(())
    })
}

pub(super) fn links(doc: &CadDocument, model: &Model) -> Option<()> {
    let mut last = model.spaces().flat_map(|(_, objects)| objects).map(|o| o.handle).max().unwrap_or(0);
    visit(model, |o, _, defs| {
        let owner = Handle::new(o.handle);
        let EntityType::Insert(i) = doc.get_entity(owner)? else { return None };
        for (a, def) in i.attributes.iter().zip(defs) {
            last = last.checked_add(1)?;
            if a.common.owner_handle != owner
                || (!model.profile.database() && a.common.handle.value() != last)
                || (!a.attdef_handle.is_null() && a.attdef_handle.value() != def.handle)
                || a.common.layer != layer(model, o, def)?
                || a.common.color != def.color.native()
                || (if a.common.linetype.is_empty() { "ByLayer" } else { &a.common.linetype }) != def.linetype
                || a.common.line_weight.value() != def.weight
                || a.common.linetype_scale != def.scale
                || a.common.invisible == def.visible
                || a.common.transparency != def.alpha.native()?
            {
                return None;
            }
        }
        last = last.checked_add(1)?;
        (model.profile.database() || i.seqend_handle?.value() == last).then_some(())
    })
}
