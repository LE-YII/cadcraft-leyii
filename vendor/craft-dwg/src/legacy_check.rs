//! CADCraft: verify legacy output inside the existing isolated encoder before returning bytes.
use std::collections::{HashMap, HashSet};

use acadrust::classes::DxfClass;
use acadrust::entities::{EntityType, ExtendedEntityData, ProxyEntityData};
use acadrust::objects::{ObjectType, ProxyObjectReference, ProxyPayload};
use acadrust::{CadDocument, Handle};

fn proxy(e: &EntityType) -> Option<&ProxyEntityData> {
    if let EntityType::Extended(e) = e
        && let ExtendedEntityData::Proxy(p) = &e.data
    {
        return Some(p);
    }
    None
}

pub(super) fn proxy_count(doc: &CadDocument) -> usize {
    doc.entities().filter_map(proxy).count().saturating_add(doc.objects.values().filter(|o| matches!(o, ObjectType::ProxyObject(_))).count())
}

/// Positions of null proxy references in the original DWG, before any DXF
/// remapping. Compare by owner, reference count, slot and pointer kind.
pub(super) fn null_slots(doc: &CadDocument) -> Option<Vec<[u8; 17]>> {
    let mut slots = Vec::new();
    let mut add = |h: Handle, refs: &[ProxyObjectReference]| {
        for (i, r) in refs.iter().enumerate().filter(|(_, r)| r.handle == Handle::NULL) {
            if slots.len() >= super::records::MAX_BYTES / 17 {
                return None;
            }
            let mut slot = [0; 17];
            slot[..8].copy_from_slice(&h.value().to_le_bytes());
            slot[8..12].copy_from_slice(&u32::try_from(refs.len()).ok()?.to_le_bytes());
            slot[12..16].copy_from_slice(&u32::try_from(i).ok()?.to_le_bytes());
            slot[16] = r.kind as u8;
            slots.push(slot);
        }
        Some(())
    };
    for e in doc.entities() {
        if let Some(p) = proxy(e) {
            add(e.common().handle, &p.object_ids)?;
        }
    }
    for (&h, o) in &doc.objects {
        if let ObjectType::ProxyObject(p) = o {
            add(h, &p.object_ids)?;
        }
    }
    slots.sort_unstable();
    Some(slots)
}

fn classes(doc: &CadDocument) -> Result<HashMap<i32, &DxfClass>, String> {
    let mut result = HashMap::new();
    for class in doc.classes.iter() {
        if result.insert(i32::from(class.class_number), class).is_some() {
            return Err("DWG: ambiguous legacy class number".into());
        }
    }
    Ok(result)
}

fn payload(a: &ProxyPayload, b: &ProxyPayload) -> bool {
    // data() allocates by the declared bit count. Never let a forged length
    // turn this extra comparison into an unbounded allocation.
    a.bit_count == b.bit_count && a.bit_count.div_ceil(8) <= 32 << 20 && a.data() == b.data()
}

// A pointer that became null during DXF handle remapping is not proof of a successful save.
fn references(a: &[ProxyObjectReference], b: &[ProxyObjectReference], before: &CadDocument, after: &CadDocument, compatible: bool) -> bool {
    a == b
        && a.iter().all(|r| {
            let h = r.handle;
            (compatible || h != Handle::NULL)
                && (before.get_entity(h).is_none() || after.get_entity(h).is_some())
                && (!before.objects.contains_key(&h) || after.objects.contains_key(&h))
        })
}

fn style_marker(doc: &CadDocument, handle: Handle) -> bool {
    use acadrust::xdata::XDataValue;
    let Some(acad) = doc.object_xdata(handle).and_then(|x| x.get_record("ACAD")) else { return false };
    let label = |v: &XDataValue| matches!(v, XDataValue::String(s) if s == "AcDbSavedByObjectVersion");
    let mut values = acad.values.iter();
    values.any(label) && matches!(values.next(), Some(XDataValue::Integer16(0)))
}

// Index a dictionary once rather than looking up every proxy by a linear scan.
fn dictionary_links(doc: &CadDocument, saved: &CadDocument, styles: &HashSet<Handle>, compatible: bool) -> bool {
    // Walk parent links once, including nested dictionaries and cycles.
    let mut parents: HashMap<Handle, Vec<Handle>> = HashMap::new();
    let mut protected = styles.clone();
    let mut extensions = Vec::new();
    for (h, o) in &doc.objects {
        match o {
            ObjectType::Dictionary(d) => {
                for (_, target) in &d.entries {
                    parents.entry(*target).or_default().push(*h);
                }
            }
            ObjectType::ProxyObject(p) => {
                protected.insert(*h);
                extensions.extend(p.xdictionary_handle);
            }
            _ => {}
        }
    }
    for e in doc.entities().filter(|e| proxy(e).is_some()) {
        protected.insert(e.common().handle);
        extensions.extend(e.common().xdictionary_handle);
    }
    let mut seen = HashSet::new();
    while let Some(h) = extensions.pop() {
        if !seen.insert(h) {
            continue;
        }
        protected.insert(h);
        let (Some(a), Some(b)) = (doc.objects.get(&h), saved.objects.get(&h)) else { return false };
        if std::mem::discriminant(a) != std::mem::discriminant(b) {
            return false;
        }
        match (a, b) {
            (ObjectType::Dictionary(d), ObjectType::Dictionary(back)) => {
                // DXF 360 keys are overrides only on a soft-owner dictionary. DWG
                // stores global hard ownership without repeating every key. The
                // entry names and target handles are still checked below.
                if d.owner != back.owner
                    || d.hard_owner != back.hard_owner
                    || (!d.hard_owner && d.hard_owner_entries != back.hard_owner_entries)
                    || (!compatible && d.entries.len() != back.entries.len())
                {
                    return false;
                }
                extensions.extend(d.entries.iter().map(|(_, target)| *target));
            }
            (ObjectType::XRecord(x), ObjectType::XRecord(back)) => {
                // The DXF bridge has no native DWG byte cache. Compare decoded
                // content only when both sides consumed the entire record.
                // An imported DXF record has no DWG byte cache to compare.
                // Native snapshots still require exact equality on same-version saves.
                let same_content = (compatible || (x.raw_dwg_data.is_none() && x.raw_data.is_empty() && !x.preserve_object_reference_stream))
                    && x.entries_complete
                    && back.entries_complete
                    && x.handle == back.handle
                    && x.owner == back.owner
                    && x.reactors == back.reactors
                    && x.xdictionary_handle == back.xdictionary_handle
                    && x.name == back.name
                    && x.cloning_flags == back.cloning_flags
                    && x.entries == back.entries
                    && x.object_references == back.object_references;
                if !same_content && x != back {
                    return false;
                }
                extensions.extend(x.xdictionary_handle);
            }
            _ => {}
        }
    }
    let mut pending: Vec<_> = protected.iter().copied().collect();
    while let Some(h) = pending.pop() {
        for parent in parents.get(&h).into_iter().flatten() {
            if protected.insert(*parent) {
                pending.push(*parent);
            }
        }
    }
    for (h, o) in &doc.objects {
        let ObjectType::Dictionary(d) = o else { continue };
        let mut links = d.entries.iter().filter(|(_, target)| protected.contains(target)).peekable();
        if links.peek().is_none() {
            continue;
        }
        let Some(ObjectType::Dictionary(back)) = saved.objects.get(h) else { return false };
        let entries: HashSet<_> = back.entries.iter().collect();
        if !links.all(|link| entries.contains(link)) {
            return false;
        }
    }
    true
}

pub(super) fn verify(doc: &CadDocument, saved: &CadDocument, styles: &HashSet<Handle>) -> Result<(), String> {
    verify_copy(doc, saved, styles, false, false).map(|_| ())
}

/// Identical null slots require an explicit compatibility copy or source evidence.
/// Return whether dictionary dependencies changed so the caller reports that loss.
pub(super) fn verify_copy(doc: &CadDocument, saved: &CadDocument, styles: &HashSet<Handle>, compatible: bool, known_nulls: bool) -> Result<bool, String> {
    if proxy_count(doc) != proxy_count(saved) {
        return Err("DWG: incomplete legacy readback".into());
    }
    let (before, after) = (classes(doc)?, classes(saved)?);
    let same_class = |a, b, entity| {
        let (Some(a), Some(b)) = (before.get(&a), after.get(&b)) else { return false };
        a.is_an_entity == entity
            && b.is_an_entity == entity
            && a.dxf_name == b.dxf_name
            && a.cpp_class_name == b.cpp_class_name
            && a.application_name == b.application_name
            && a.proxy_flags == b.proxy_flags
    };
    for e in doc.entities() {
        let Some(p) = proxy(e) else { continue };
        let h = e.common().handle;
        let valid = saved.get_entity(h).and_then(proxy).is_some_and(|q| {
            saved.get_entity(h).is_some_and(|back| {
                back.common().xdictionary_handle == e.common().xdictionary_handle && back.common().reactors == e.common().reactors
            }) && same_class(p.class_id, q.class_id, true)
                && payload(&p.payload, &q.payload)
                && payload(&p.graphics, &q.graphics)
                && payload(&p.text_payload, &q.text_payload)
                && references(&p.object_ids, &q.object_ids, doc, saved, compatible || known_nulls)
        });
        if !valid {
            return Err(format!("DWG: legacy proxy entity {h} changed on readback"));
        }
    }
    let changed = !dictionary_links(doc, saved, styles, compatible);
    if changed && !compatible {
        return Err("DWG: legacy dictionary links changed on readback".into());
    }
    for (h, o) in &doc.objects {
        let valid = match (o, saved.objects.get(h)) {
            (ObjectType::ProxyObject(p), Some(ObjectType::ProxyObject(q))) => {
                same_class(p.class_id, q.class_id, false)
                    && p.owner == q.owner
                    && p.xdictionary_handle == q.xdictionary_handle
                    && p.reactors == q.reactors
                    && payload(&p.payload, &q.payload)
                    && payload(&p.text_payload, &q.text_payload)
                    && references(&p.object_ids, &q.object_ids, doc, saved, compatible || known_nulls)
            }
            (ObjectType::ProxyObject(_), _) => false,
            (ObjectType::VisualStyle(p), Some(ObjectType::VisualStyle(q))) if styles.contains(h) => p == q && style_marker(saved, *h),
            _ => !styles.contains(h),
        };
        if !valid {
            return Err(format!("DWG: legacy object {h} changed on readback"));
        }
    }
    Ok(changed)
}
