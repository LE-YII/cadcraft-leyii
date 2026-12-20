//! Reference checks for native merges. Raw bytes alone are insufficient when
//! the same handle can point to a different class, owner or edited object.
use super::{CadDocument, EntityType, Handle, HashSet, LIMIT, LINKED, MISMATCH, ObjectType, Spaces};
use acadrust::entities::ExtendedEntityData;
use acadrust::io::dwg::dwg_stream_readers::object_reader::DwgObjectReader;
use acadrust::objects::XRecordValue;
use acadrust::tables::{Table, TableEntry};
use acadrust::xdata::{ExtendedData, XDataValue};

fn raw(doc: &CadDocument, h: Handle, bytes: &[u8], bits: i64, entity: bool, touched: &HashSet<Handle>) -> Result<(), String> {
    if bytes.len() > 32 << 20 || usize::try_from(bits).map_err(|_| LIMIT)? > bytes.len().saturating_mul(8) {
        return Err(LIMIT.into());
    }
    let reader = DwgObjectReader::new(Vec::new(), doc.version, Default::default()).map_err(|_| LINKED)?;
    let (class, mut stream) = reader.read_raw_record(bytes, bits).map_err(|_| LINKED)?;
    let id = if entity {
        reader.read_common_entity_data(&mut stream, class).common.handle
    } else {
        let info = reader.read_common_non_entity_data(&mut stream, class);
        if touched.contains(&Handle::new(info.owner_handle)) || info.reactors.iter().any(|h| touched.contains(&Handle::new(*h))) {
            return Err(LINKED.into());
        }
        info.common.handle
    };
    if id != h.value() {
        return Err(LINKED.into());
    }
    let mut count = 0;
    while stream.handle_remaining_bits() >= 8 {
        let left = stream.handle_remaining_bits();
        let (target, _) = stream.read_handle_reference(id);
        if touched.contains(&Handle::new(target)) || stream.handle_remaining_bits() >= left || count >= 100_000 {
            return Err(LINKED.into());
        }
        count += 1;
    }
    stream.check_error().map_err(|_| LINKED.into())
}

pub(super) fn guard(doc: &CadDocument, touched: &HashSet<Handle>) -> Result<(), String> {
    let hit = |h: &Handle| touched.contains(h);
    let xdata = |data: &ExtendedData| data.records().iter().flat_map(|r| &r.values).any(|v| matches!(v, XDataValue::Handle(h) if hit(h)));
    for e in doc.entities() {
        let c = e.common();
        if c.reactors.iter().any(hit) || xdata(&c.extended_data) || hit(&c.owner_handle) {
            return Err(LINKED.into());
        }
        match e {
            EntityType::Unknown(u) => raw(doc, c.handle, u.raw_dwg_data.as_deref().ok_or(LINKED)?, u.dwg_handle_bits, true, touched)?,
            EntityType::Extended(e) if matches!(&e.data,ExtendedEntityData::Proxy(p) if p.object_ids.iter().any(|r|hit(&r.handle))) => {
                return Err(LINKED.into());
            }
            _ => (),
        }
    }
    for (&h, o) in &doc.objects {
        if doc.object_xdata(h).is_some_and(xdata) || doc.object_owner(h).is_some_and(|h| hit(&h)) {
            return Err(LINKED.into());
        }
        let linked = match o {
            ObjectType::Unknown { raw_dwg_data, raw_dwg_handle_bits, .. } => {
                raw(doc, h, raw_dwg_data.as_deref().ok_or(LINKED)?, *raw_dwg_handle_bits, false, touched)?;
                false
            }
            ObjectType::ProxyObject(p) => p.object_ids.iter().any(|r| hit(&r.handle)) || p.reactors.iter().any(hit),
            ObjectType::Dictionary(d) => d.entries.iter().any(|(_, h)| hit(h)),
            ObjectType::XRecord(r) => {
                r.reactors.iter().any(hit)
                    || r.object_references.iter().any(|reference| hit(&reference.handle))
                    || r.entries.iter().any(|v| matches!(&v.value, XRecordValue::Handle(h) if hit(h)))
            }
            ObjectType::Group(g) => g.entities.iter().any(hit),
            _ => false,
        };
        if linked {
            return Err(LINKED.into());
        }
    }
    Ok(())
}

fn identities<T: TableEntry>(before: &Table<T>, after: &Table<T>) -> bool {
    before.handle() == after.handle() && before.iter().all(|t| after.get(t.name()).is_some_and(|u| u.handle() == t.handle()))
}

// Some source class tables overcount DICTIONARYVAR. Only accept a corrected
// count if the actual objects match by handle and value, and every other class
// field is unchanged. Never apply this exception to application-defined classes.
fn classes_match(doc: &CadDocument, saved: &CadDocument) -> bool {
    let variables = |d: &CadDocument| d.objects.values().filter(|o| matches!(o, ObjectType::DictionaryVariable(_))).count();
    let count = variables(doc);
    if count != variables(saved) {
        return false;
    }
    doc.classes.iter().all(|class| {
        let Some(back) = saved.classes.get_by_name(&class.dxf_name) else { return false };
        if back == class {
            return true;
        }
        if class.dxf_name != "DICTIONARYVAR" || class.is_an_entity || usize::try_from(back.instance_count) != Ok(count) {
            return false;
        }
        let mut expected = class.clone();
        expected.instance_count = back.instance_count;
        *back == expected
    })
}

pub(super) fn verify(doc: &CadDocument, saved: &CadDocument, after: &Spaces) -> Result<(), String> {
    let before = Spaces::index(doc)?;
    if before.members != after.members
        || before.layouts != after.layouts
        || !classes_match(doc, saved)
        || !identities(&doc.layers, &saved.layers)
        || !identities(&doc.line_types, &saved.line_types)
        || !identities(&doc.app_ids, &saved.app_ids)
        || !identities(&doc.block_records, &saved.block_records)
        || !identities(&doc.text_styles, &saved.text_styles)
        || !identities(&doc.dim_styles, &saved.dim_styles)
    {
        return Err(MISMATCH.into());
    }
    for block in doc.block_records.iter() {
        let back = saved.block_records.get(&block.name).ok_or(MISMATCH)?;
        if block.entity_handles != back.entity_handles || block.layout != back.layout {
            return Err(MISMATCH.into());
        }
    }
    for e in doc.entities() {
        let c = e.common();
        let back = saved.get_entity(c.handle).ok_or(MISMATCH)?;
        if std::mem::discriminant(e) != std::mem::discriminant(back)
            || super::geometry(e) != super::geometry(back)
            || c.layer != back.common().layer
            || c.extended_data != back.common().extended_data
            || c.xdictionary_handle != back.common().xdictionary_handle
            || c.reactors != back.common().reactors
        {
            return Err(MISMATCH.into());
        }
        if let EntityType::Unknown(u) = e
            && !matches!(back,EntityType::Unknown(v) if u==v)
        {
            return Err(MISMATCH.into());
        }
    }
    for (&h, o) in &doc.objects {
        let back = saved.objects.get(&h).ok_or(MISMATCH)?;
        if std::mem::discriminant(o) != std::mem::discriminant(back) || doc.object_xdata(h) != saved.object_xdata(h) {
            return Err(MISMATCH.into());
        }
        if matches!(o, ObjectType::Unknown { .. } | ObjectType::XRecord(_) | ObjectType::DictionaryVariable(_)) && o != back {
            return Err(MISMATCH.into());
        }
        if let (ObjectType::Dictionary(a), ObjectType::Dictionary(b)) = (o, back) {
            let links: HashSet<_> = b.entries.iter().collect();
            if a.owner != b.owner || !a.entries.iter().all(|entry| links.contains(entry)) {
                return Err(MISMATCH.into());
            }
        }
    }
    Ok(())
}
