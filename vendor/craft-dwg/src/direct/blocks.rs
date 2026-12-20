//! Named block records and ordinary references. Definitions are flat, never
//! recursively embedded in the transport. Names are exact, in editor order.
use super::{Attribute, Geometry, INVALID, MAX_ATTRIBUTES, MAX_ITEMS, MAX_NAME, Model, Object, TextBudget, valid_name};
use acadrust::entities::{EntityType, Insert};
use acadrust::tables::BlockRecord;
use acadrust::types::Vector3;
use acadrust::{CadDocument, Handle};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

// Each definition also needs three structural handles below the entity range.
pub const MAX_BLOCKS: usize = 16;
pub const MAX_DESCRIPTION: usize = 1024;
const MAX_DEPTH: usize = 8;
const MAX_INSERTS: usize = 4096;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Definition {
    pub name: String,
    pub base: [f64; 3],
    pub description: String,
    pub units: u8,
    pub explodable: bool,
    pub uniform: bool,
    pub objects: Vec<Object>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub name: String,
    pub insert: [f64; 3],
    pub scale: [f64; 3],
    pub rotation: f64,
    pub attributes: Vec<Attribute>,
    pub grid: [u16; 2],
    pub spacing: [f64; 2],
}

impl Reference {
    fn copies(&self) -> Option<usize> {
        let [cols, rows] = self.grid;
        let count = usize::from(cols).checked_mul(usize::from(rows))?;
        ((1..=MAX_INSERTS).contains(&count)
            && (count == 1 || self.attributes.is_empty())
            && self.spacing.iter().zip(self.grid).all(|(&s, n)| s.is_finite() && (s * f64::from(n)).is_finite() && (n > 1 || s == 0.)))
        .then_some(count)
    }
    pub(super) fn valid(&self, remaining: &mut usize, text: &mut TextBudget) -> bool {
        if self.attributes.len() > MAX_ATTRIBUTES || self.attributes.len() > *remaining {
            return false;
        }
        *remaining -= self.attributes.len();
        self.attributes.iter().all(|a| a.valid(text))
            && (valid_name(&self.name) || user_block(&self.name))
            && self.copies().is_some()
            && self.insert.iter().all(|n| n.is_finite())
            && self.rotation.is_finite()
            && self.scale.iter().all(|n| n.is_finite() && n.abs() >= 1e-12 && n.abs() <= 1e12)
    }

    pub(super) fn native(&self) -> EntityType {
        let [x, y, z] = self.insert;
        let [sx, sy, sz] = self.scale;
        let mut i = Insert::new(&self.name, Vector3::new(x, y, z)).with_scale(sx, sy, sz).with_rotation(self.rotation);
        [i.column_count, i.row_count] = self.grid;
        [i.column_spacing, i.row_spacing] = self.spacing;
        EntityType::Insert(i)
    }

    pub(super) fn read(i: &Insert, remaining: &mut usize, text: &mut TextBudget) -> Option<Self> {
        if i.block_name.len() > MAX_NAME
            || (i.is_minsert() && !i.is_array())
            || i.attributes.len() > MAX_ATTRIBUTES
            || i.view_rep_handle.is_some()
            || i.seqend_handle.is_some() == i.attributes.is_empty()
            || i.normal != Vector3::UNIT_Z
        {
            return None;
        }
        *remaining = remaining.checked_sub(i.attributes.len())?;
        let attributes = i.attributes.iter().map(|a| Attribute::read_instance(a, text)).collect::<Option<_>>()?;
        let p = i.insert_point;
        Some(Self {
            attributes,
            grid: [i.column_count, i.row_count],
            spacing: [i.column_spacing, i.row_spacing],
            name: i.block_name.clone(),
            insert: [p.x, p.y, p.z],
            scale: [i.x_scale(), i.y_scale(), i.z_scale()],
            rotation: i.rotation,
        })
    }
}

/// Only static anonymous records. Dynamic evaluation graphs are never edited.
fn user_block(name: &str) -> bool {
    name.len() <= MAX_NAME && name.strip_prefix("*U").is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
}
pub fn anonymous_name(name: &str) -> bool {
    display_name(name) || user_block(name)
}
/// Numeric *D records belong exclusively to dimensions.
pub fn display_name(name: &str) -> bool {
    name.len() <= MAX_NAME && name.strip_prefix("*D").is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
}
// BLOCK_HEADER stores bare *D. The reader derives its suffix from the
// BLOCK_CONTROL ordinal after the additional paper spaces. Place displays
// before ordinary definitions, in numeric order (not *D1,*D10,*D2).
impl Model {
    pub(super) fn control_order(&self) -> Vec<&Definition> {
        let mut blocks: Vec<_> = self.blocks.iter().collect();
        blocks.sort_by_key(|b| if display_name(&b.name) { b.name.len() } else { usize::MAX });
        blocks
    }

    /// Only rename verified one-to-one display references, never INSERTs or
    /// ordinary blocks. This changes the transport copy, not the live drawing.
    pub fn number_displays(&mut self) -> Option<()> {
        if !self.valid_links() {
            return None;
        }
        let mut names = HashMap::new();
        let offset = self.sheets.len().checked_sub(1)?;
        for (i, b) in self.control_order().into_iter().take_while(|b| display_name(&b.name)).enumerate() {
            names.insert(b.name.clone(), format!("*D{}", offset.checked_add(i)?));
        }
        if names.is_empty() {
            return Some(());
        }
        for b in &mut self.blocks {
            if let Some(name) = names.get(&b.name) {
                b.name.clone_from(name);
            }
        }
        for o in self
            .objects
            .iter_mut()
            .chain(self.sheets.iter_mut().flat_map(|s| &mut s.objects))
            .chain(self.blocks.iter_mut().flat_map(|b| &mut b.objects))
        {
            if let Geometry::Dimension(a) = &mut o.geometry
                && let Some(name) = &mut a.display
            {
                *name = names.get(name)?.clone();
            }
        }
        self.blocks.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Some(())
    }
}
impl Definition {
    pub(super) fn add(&self, doc: &mut CadDocument) -> Result<(), String> {
        let [x, y, z] = self.base;
        let mut b = BlockRecord::new(&self.name);
        b.flags.anonymous = display_name(&self.name);
        b.handle = doc.allocate_handle();
        b.block_entity_handle = doc.allocate_handle();
        b.block_end_handle = doc.allocate_handle();
        b.base_point = Vector3::new(x, y, z);
        b.description.clone_from(&self.description);
        b.units = i16::from(self.units);
        b.explodable = self.explodable;
        b.scale_uniformly = self.uniform;
        doc.block_records.add(b).map_err(|_| INVALID.to_owned())?;
        Ok(())
    }

    pub(super) fn read(b: &BlockRecord, objects: Vec<Object>) -> Option<Self> {
        if b.is_layout()
            || b.is_anonymous() != anonymous_name(&b.name)
            || b.flags.anonymous != anonymous_name(&b.name)
            || b.flags.is_external
            || b.flags.is_xref_unloaded
            || b.flags.is_xref
            || b.flags.is_xref_overlay
            || b.flags.has_attributes != objects.iter().any(|o| matches!(o.geometry, Geometry::AttDef(_)))
            || !b.xref_path.is_empty()
            || b.name.len() > MAX_NAME
            || b.description.len() > MAX_DESCRIPTION
        {
            return None;
        }
        let p = b.base_point;
        Some(Self {
            name: b.name.clone(),
            base: [p.x, p.y, p.z],
            description: b.description.clone(),
            units: u8::try_from(b.units).ok()?,
            explodable: b.explodable,
            uniform: b.scale_uniformly,
            objects,
        })
    }
}

fn references(objects: &[Object]) -> impl Iterator<Item = (u64, &Reference)> {
    objects.iter().filter_map(|o| match &o.geometry {
        Geometry::Insert(r) => Some((o.handle, r)),
        _ => None,
    })
}

// Count expanded work bottom-up without walking an exponential tree. Include
// unused definitions so a later INSERT cannot activate a cycle or oversized DAG.
#[derive(Clone, Copy)]
struct Cost {
    items: usize,
    text_bytes: usize,
}

fn cost(objects: &[Object], known: &HashMap<&str, Cost>) -> Option<Cost> {
    let mut total = Cost { items: objects.len(), text_bytes: 0 };
    for o in objects {
        let (items, bytes) = match &o.geometry {
            Geometry::Insert(r) => {
                let child = known.get(r.name.as_str())?;
                let copies = r.copies()?;
                let items = child.items.checked_add(1)?.checked_mul(copies)?.checked_sub(1)?.checked_add(r.attributes.len())?;
                let bytes = r.attributes.iter().try_fold(child.text_bytes.checked_mul(copies)?, |n, a| n.checked_add(a.bytes()))?;
                (items, bytes)
            }
            Geometry::Curve(c) => (c.cost()?, 0),
            Geometry::Dimension(a) => {
                let child = if let Some(name) = &a.display { *known.get(name.as_str())? } else { Cost { items: 0, text_bytes: 0 } };
                (child.items.checked_add(if a.line.is_some() { 2 } else { 0 })?, child.text_bytes.checked_add(a.text.len())?)
            }
            Geometry::Hatch(h) => (h.cost()?, 0),
            Geometry::Polyline { vertices, .. } => (vertices.len(), 0),
            Geometry::AttDef(a) => (0, a.bytes()),
            Geometry::Text(t) => (0, t.value.len()),
            Geometry::MText(t) => (0, t.contents.len()),
            _ => continue,
        };
        total.items = total.items.checked_add(items)?;
        total.text_bytes = total.text_bytes.checked_add(bytes)?;
        if total.items > MAX_ITEMS || total.text_bytes > super::text::MAX_TEXT_BYTES {
            return None;
        }
    }
    Some(total)
}

pub(super) fn valid(model: &Model) -> bool {
    let mut names = HashSet::new();
    if !model.blocks.windows(2).all(|w| w[0].name < w[1].name)
        || !model.blocks.iter().all(|b| {
            (valid_name(&b.name) || display_name(&b.name) || (model.profile.database() && user_block(&b.name)))
                && names.insert(b.name.to_uppercase())
                && b.base.iter().all(|n| n.is_finite())
                && b.description.len() <= MAX_DESCRIPTION
                && !b.description.chars().any(char::is_control)
                && b.units <= 24
        })
    {
        return false;
    }
    if model.spaces().flat_map(|(_, objects)| references(objects)).take(MAX_INSERTS + 1).count() > MAX_INSERTS {
        return false;
    }
    let mut known = HashMap::new();
    for _ in 0..MAX_DEPTH {
        if known.len() == model.blocks.len() {
            break;
        }
        let mut next = known.clone();
        for b in &model.blocks {
            if !known.contains_key(b.name.as_str())
                && let Some(n) = cost(&b.objects, &known)
            {
                next.insert(b.name.as_str(), n);
            }
        }
        if next.len() == known.len() {
            return false;
        }
        known = next;
    }
    let mut remaining = Cost { items: MAX_ITEMS, text_bytes: super::text::MAX_TEXT_BYTES };
    known.len() == model.blocks.len()
        && std::iter::once(&model.objects).chain(model.sheets.iter().map(|s| &s.objects)).all(|objects| {
            let Some(c) = cost(objects, &known) else { return false };
            if c.items > remaining.items || c.text_bytes > remaining.text_bytes {
                return false;
            }
            remaining.items -= c.items;
            remaining.text_bytes -= c.text_bytes;
            true
        })
}

/// The writer emits a reverse reference list on every block record. Verify
/// the links as well as the forward INSERT names on strict readback.
pub(super) fn links(doc: &CadDocument, model: &Model) -> Option<()> {
    let mut users: HashMap<&str, Vec<Handle>> = HashMap::new();
    for (_, objects) in model.spaces() {
        for (h, r) in references(objects) {
            users.entry(&r.name).or_default().push(Handle::new(h));
        }
    }
    let mut structural = HashSet::new();
    for b in &model.blocks {
        let record = doc.block_records.get(&b.name)?;
        for h in [record.handle, record.block_entity_handle, record.block_end_handle] {
            if h.is_null() || (!model.profile.database() && h.value() >= 0x100) || !structural.insert(h) {
                return None;
            }
        }
        let expected = users.entry(&b.name).or_default();
        expected.sort_unstable();
        if expected.len() != record.insert_handles.len() {
            return None;
        }
        let mut actual = record.insert_handles.clone();
        if model.profile.database() {
            actual.sort_unstable();
        }
        if *expected != actual {
            return None;
        }
    }
    Some(())
}
