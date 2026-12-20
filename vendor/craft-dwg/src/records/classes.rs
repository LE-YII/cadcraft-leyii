//! DWG CLASS fields not represented by DXF. Never copy source class numbers:
//! both the bridge and the DWG writer can reorder the table.
use super::{CLASS_ERROR, Input, text};
use acadrust::CadDocument;
use acadrust::classes::{DxfClass, ProxyFlags};
use acadrust::entities::{EntityType, ExtendedEntityData};
use acadrust::objects::ObjectType;
use std::collections::{HashMap, HashSet};

const MAX_CLASSES: usize = i16::MAX as usize + 1 - 500;

fn fields(c: &DxfClass) -> [i32; 4] {
    [c.dwg_version, c.maintenance_version, c.unknown1, c.unknown2]
}

/// Called after proxy_transport::prepare: IDs now index the table starting at 500.
pub(super) fn captured(doc: &CadDocument) -> Option<Vec<&DxfClass>> {
    if doc.version.version_code() < 1018 {
        return Some(Vec::new());
    }
    let mut used = HashSet::new();
    // The pinned DXF writer converts native Unknown entities later, on its
    // own. Their type code still names the original DWG class number.
    let mut native = HashSet::new();
    for e in doc.entities() {
        if let EntityType::Unknown(u) = e
            && u.dwg_type_code >= 500
            && u.raw_dxf_codes.is_none()
        {
            native.insert(u.dwg_type_code);
        }
        if let EntityType::Extended(e) = e
            && let ExtendedEntityData::Proxy(p) = &e.data
        {
            used.insert((i16::try_from(p.class_id).ok()?, true));
        }
    }
    for o in doc.objects.values() {
        if let ObjectType::ProxyObject(p) = o {
            used.insert((i16::try_from(p.class_id).ok()?, false));
        }
    }
    let mut out = Vec::new();
    for (i, c) in doc.classes.iter().enumerate() {
        if used.is_empty() && native.is_empty() {
            break;
        }
        let id = i16::try_from(i.checked_add(500)?).ok()?;
        let proxy = used.remove(&(id, c.is_an_entity));
        let unknown = c.is_an_entity && native.remove(&c.class_number);
        // The raw-entity writer does not remap its DWG type code to a DXF
        // position. Do not attach that payload to another class.
        if unknown && id != c.class_number {
            return None;
        }
        if (proxy || unknown) && fields(c) != [0; 4] {
            out.push(c);
        }
    }
    (used.is_empty() && native.is_empty()).then_some(out)
}

pub(super) fn write(out: &mut Vec<u8>, classes: &[&DxfClass]) -> Option<()> {
    out.extend(u32::try_from(classes.len()).ok()?.to_le_bytes());
    for c in classes {
        for name in [&c.dxf_name, &c.cpp_class_name, &c.application_name] {
            text(out, name)?;
        }
        out.extend(u32::from(c.is_an_entity).to_le_bytes());
        out.extend(u32::from(c.proxy_flags.0).to_le_bytes());
        for n in fields(c) {
            out.extend(n.to_le_bytes());
        }
    }
    Some(())
}

pub(super) fn read(input: &mut Input<'_>) -> Option<Vec<DxfClass>> {
    let count = usize::try_from(input.number()?).ok()?;
    if count > MAX_CLASSES {
        return None;
    }
    let mut classes = Vec::new();
    let mut names = HashSet::new();
    for _ in 0..count {
        let mut c = DxfClass::new(input.text()?, input.text()?);
        if c.dxf_name.is_empty() || !names.insert(c.dxf_name.to_uppercase()) {
            return None;
        }
        c.application_name = input.text()?;
        c.is_an_entity = match input.number()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        c.proxy_flags = ProxyFlags(u16::try_from(input.number()?).ok()?);
        c.dwg_version = input.number()?.cast_signed();
        c.maintenance_version = input.number()?.cast_signed();
        c.unknown1 = input.number()?.cast_signed();
        c.unknown2 = input.number()?.cast_signed();
        classes.push(c);
    }
    Some(classes)
}

/// Do not attach opaque fields to a different class with the same name. The
/// codec's mutable lookup is case-insensitive and returns just one match.
pub(super) fn verify(doc: &CadDocument, classes: &[DxfClass], readback: bool) -> Result<(), String> {
    if classes.is_empty() {
        return Ok(());
    }
    let mut wanted: HashMap<_, _> = classes.iter().map(|c| (c.dxf_name.to_uppercase(), (c, false))).collect();
    for c in doc.classes.iter() {
        let Some((expected, seen)) = wanted.get_mut(&c.dxf_name.to_uppercase()) else { continue };
        if *seen
            || c.dxf_name != expected.dxf_name
            || c.cpp_class_name != expected.cpp_class_name
            || c.application_name != expected.application_name
            || c.is_an_entity != expected.is_an_entity
            || c.proxy_flags != expected.proxy_flags
            || (readback && fields(c) != fields(expected))
        {
            return Err(CLASS_ERROR.into());
        }
        *seen = true;
    }
    if wanted.values().any(|(_, seen)| !seen) {
        return Err(CLASS_ERROR.into());
    }
    Ok(())
}

pub(super) fn restore(doc: &mut CadDocument, classes: &[DxfClass]) -> Result<(), String> {
    verify(doc, classes, false)?;
    for c in classes {
        let dst = doc.classes.get_mut_by_name(&c.dxf_name).ok_or(CLASS_ERROR)?;
        [dst.dwg_version, dst.maintenance_version, dst.unknown1, dst.unknown2] = fields(c);
    }
    Ok(())
}
