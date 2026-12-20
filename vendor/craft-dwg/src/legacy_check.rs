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
fn references(a: &[ProxyObjectReference], b: &[ProxyObjectReference], before: &CadDocument, after: &CadDocument) -> bool {
    a == b
        && a.iter().all(|r| {
            let h = r.handle;
            h != Handle::NULL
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
fn dictionary_links(doc: &CadDocument, saved: &CadDocument, styles: &HashSet<Handle>) -> bool {
    for (h, o) in &doc.objects {
        let ObjectType::Dictionary(d) = o else { continue };
        let mut links = d
            .entries
            .iter()
            .filter(|(_, target)| styles.contains(target) || matches!(doc.objects.get(target), Some(ObjectType::ProxyObject(_))))
            .peekable();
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
    if proxy_count(doc) != proxy_count(saved) {
        return Err("DWG: incomplete legacy readback".into());
    }
    if !dictionary_links(doc, saved, styles) {
        return Err("DWG: legacy dictionary links changed on readback".into());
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
            same_class(p.class_id, q.class_id, true)
                && payload(&p.payload, &q.payload)
                && payload(&p.graphics, &q.graphics)
                && payload(&p.text_payload, &q.text_payload)
                && references(&p.object_ids, &q.object_ids, doc, saved)
        });
        if !valid {
            return Err(format!("DWG: legacy proxy entity {h} changed on readback"));
        }
    }
    for (h, o) in &doc.objects {
        let valid = match (o, saved.objects.get(h)) {
            (ObjectType::ProxyObject(p), Some(ObjectType::ProxyObject(q))) => {
                same_class(p.class_id, q.class_id, false)
                    && p.owner == q.owner
                    && payload(&p.payload, &q.payload)
                    && payload(&p.text_payload, &q.text_payload)
                    && references(&p.object_ids, &q.object_ids, doc, saved)
            }
            (ObjectType::ProxyObject(_), _) => false,
            (ObjectType::VisualStyle(p), Some(ObjectType::VisualStyle(q))) if styles.contains(h) => p == q && style_marker(saved, *h),
            _ => !styles.contains(h),
        };
        if !valid {
            return Err(format!("DWG: legacy object {h} changed on readback"));
        }
    }
    Ok(())
}
