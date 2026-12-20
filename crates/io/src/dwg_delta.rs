//! Compute the complete change set against the immutable opening DWG. There is
//! no journal to lose on undo, failed SAVEAS or a second save in the same tab.
use crate::{Drawing, IoError, Result, Version, dwg_error};
use cadcraft_doc::{Common, Entity, EntityStore};
use craft_dwg::delta::{self, Edit, Owner};
use std::sync::Arc;

fn unsupported() -> IoError {
    dwg_error(delta::UNSUPPORTED.into())
}

#[derive(Default)]
struct Changes {
    edits: Vec<Edit>,
    names: usize,
}

impl Changes {
    fn push(&mut self, owner: &Owner, old: Option<&Entity>, new: Option<&Entity>) -> Result<()> {
        let e = old.or(new).ok_or_else(unsupported)?;
        let layer = &e.common.layer;
        let name = match owner {
            Owner::Model => "",
            Owner::Block(n) | Owner::Layout(n) => n,
        };
        self.names = self.names.saturating_add(name.len()).saturating_add(layer.len());
        if self.edits.len() >= delta::MAX_EDITS || self.names > delta::MAX_DELTA || name.len().max(layer.len()) > delta::MAX_NAME {
            return Err(dwg_error(delta::LIMIT.into()));
        }
        // New graphics inherit the native layer. Existing ones keep their
        // entire native common header; changing its properties is not a move.
        if old.is_none() && e.common != (Common { layer: layer.clone(), ..Default::default() })
            || new.is_some_and(|n| n.common != e.common)
            || e.common.extrusion != cadcraft_geom::Vec3::Z
            || !e.common.xdata.is_empty()
        {
            return Err(unsupported());
        }
        self.edits.push(Edit {
            handle: e.handle.0,
            owner: owner.clone(),
            layer: layer.clone(),
            before: old.map(|e| crate::dwg::shape(e).ok_or_else(unsupported)).transpose()?,
            after: new.map(|e| crate::dwg::shape(e).ok_or_else(unsupported)).transpose()?,
        });
        Ok(())
    }

    fn store(&mut self, owner: Owner, base: &mut EntityStore, edited: &EntityStore) -> Result<()> {
        if base == edited {
            return Ok(());
        }
        // Retained entities must appear in the same order and additions at
        // the end. Never treat draw-order changes as geometry-only edits.
        let mut current = edited.iter();
        for old in base.iter() {
            if !edited.contains(old.handle) {
                self.push(&owner, Some(old), None)?;
                continue;
            }
            let new = current.next().filter(|e| e.handle == old.handle).ok_or_else(unsupported)?;
            if new != old {
                self.push(&owner, Some(old), Some(new))?;
            }
        }
        for new in current {
            self.push(&owner, None, Some(new))?;
        }
        *base = edited.clone();
        Ok(())
    }
}

fn changes(mut base: Drawing, d: &Drawing) -> Result<Vec<Edit>> {
    if base.foreign.classes != d.foreign.classes {
        return Err(dwg_error("DWG: could not preserve application class metadata".into()));
    }
    let mut changes = Changes::default();
    changes.store(Owner::Model, &mut base.model, &d.model)?;
    for layout in &mut base.layouts {
        let current = d.layouts.by_name(&layout.name).ok_or_else(unsupported)?;
        changes.store(Owner::Layout(layout.name.clone()), &mut layout.entities, &current.entities)?;
    }
    for (name, block) in &mut base.blocks {
        let current = d.blocks.get(name).ok_or_else(unsupported)?;
        if block.entities != current.entities {
            if block.xref_path.is_some() || cadcraft_doc::foreign::xref_dependent(name) {
                return Err(unsupported());
            }
            changes.store(Owner::Block(name.clone()), &mut Arc::make_mut(block).entities, &current.entities)?;
        }
    }
    // Only allocation bookkeeping and non-persistent session state may
    // differ outside the covered stores. New persisted fields fail closed.
    base.handseed = d.handseed;
    base.passed_over.clone_from(&d.passed_over);
    base.hidden_objects.clone_from(&d.hidden_objects);
    base.ucs_previous.clone_from(&d.ucs_previous);
    base.rasters.clone_from(&d.rasters);
    base.read_notes.clone_from(&d.read_notes);
    if &base != d {
        return Err(unsupported());
    }
    Ok(changes.edits)
}

pub(super) fn write(d: &Drawing, version: Version) -> Result<Vec<u8>> {
    let source = &d.foreign.dwg_source;
    if !delta::required(&d.foreign.dwg_records) || source.is_empty() {
        return Err(unsupported());
    }
    if !source.starts_with(version.code().as_bytes()) {
        return Err(dwg_error(delta::VERSION.into()));
    }
    // Recreate the opening view in the isolated reader instead of pinning a
    // second complete Drawing (or trusting an external path) for the tab lifetime.
    let view = craft_dwg::decode_with_records(source, craft_dwg::Limits::DEFAULT).map_err(dwg_error)?;
    if !delta::required(&view.records) {
        return Err(unsupported());
    }
    let mut base = crate::read_bridge(&view.bytes, &Default::default())?;
    if let Some(xrefs) = &d.foreign.dwg_xrefs {
        xrefs.replay(&mut base);
    }
    let foreign = Arc::make_mut(&mut base.foreign);
    foreign.dwg_xrefs.clone_from(&d.foreign.dwg_xrefs);
    foreign.dwg_source = source.clone();
    foreign.dwg_records = view.records.into();
    drop(view.bytes);
    let edits = changes(base, d)?;
    if edits.is_empty() {
        return Ok(source.to_vec());
    }
    delta::encode(source, version.code(), &edits).map_err(dwg_error)
}
