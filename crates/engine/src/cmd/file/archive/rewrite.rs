//! Rewrite only a decoded private copy; reject a candidate unless its saved references
//! and entity data survive a same-version readback.
use crate::cmd::file::{self, SaveAs, Version};
use crate::cmd::image;
use cadcraft_doc::{Drawing, EntityStore};
use std::{collections::BTreeMap, sync::Arc};

// DWG rebuilds the standard variable dictionary when the IMAGEDEF table moves.
// Allow a handle renumbering only for this closed set, checking every variable,
// its value and all local owner/pointer edges. Never normalize plug-in objects.
fn variables_match(a: &cadcraft_doc::foreign::Foreign, b: &cadcraft_doc::foreign::Foreign) -> bool {
    use cadcraft_doc::Handle;
    let ([(an, ah)], [(bn, bh)]) = (a.dictionary.as_slice(), b.dictionary.as_slice()) else { return false };
    if an != "AcDbVariableDictionary" || an != bn || a.objects.len() != b.objects.len() || a.objects.len() > 4096 {
        return false;
    }
    let pairs = || a.objects.iter().zip(&b.objects);
    let map = pairs().map(|(l, r)| (l.handle, r.handle)).collect::<BTreeMap<_, _>>();
    if map.get(ah) != Some(bh) || map.len() != a.objects.len() || map.values().collect::<std::collections::BTreeSet<_>>().len() != map.len() {
        return false;
    }
    pairs().all(|(l, r)| {
        let kind = if l.handle == *ah { "DICTIONARY" } else { "DICTIONARYVAR" };
        l.kind == kind
            && r.kind == kind
            && l.tags.len() == r.tags.len()
            && l.tags.iter().zip(&r.tags).all(|(x, y)| {
                if x.code != y.code {
                    return false;
                }
                if matches!(x.code, 5 | 330 | 350 | 360)
                    && let Some(h) = Handle::parse_hex(&x.value)
                    && let Some(new) = map.get(&h)
                {
                    return Handle::parse_hex(&y.value) == Some(*new);
                }
                x == y
            })
    })
}

fn same_store(a: &EntityStore, b: &EntityStore) -> bool {
    a.len() == b.len() && a.iter().all(|e| b.get(e.handle).is_some_and(|other| other == e))
}

fn same_entities(a: &Drawing, b: &Drawing) -> bool {
    same_store(&a.model, &b.model)
        && a.layouts.len() == b.layouts.len()
        && a.blocks.len() == b.blocks.len()
        && a.layouts.iter().zip(b.layouts.iter()).all(|(l, r)| l.name == r.name && same_store(&l.entities, &r.entities))
        && a.blocks.iter().all(|(key, l)| {
            b.blocks.get(key).is_some_and(|r| l.xref_path == r.xref_path && l.xref_overlay == r.xref_overlay && same_store(&l.entities, &r.entities))
        })
}

// `own_version` rounds unsupported releases to the nearest writer. An
// archive may change paths, but must never perform that conversion.
pub(super) fn version(d: &Drawing, path: &str, source: &[u8]) -> Option<Version> {
    if path.to_ascii_lowercase().ends_with(".dwg") {
        Version::ALL.into_iter().find(|v| source.starts_with(v.code().as_bytes()))
    } else {
        let code = d.header.get("ACADVER")?.as_str()?.trim();
        Version::ALL.into_iter().find(|v| v.code().eq_ignore_ascii_case(code))
    }
}

pub(super) fn copy(
    mut d: Drawing,
    path: &str,
    source: &[u8],
    links: &BTreeMap<String, String>,
    pictures: &BTreeMap<String, String>,
) -> Result<Vec<u8>, String> {
    if !d.read_notes.is_empty() {
        return Err("source has read warnings".into());
    }
    image::rename_files(&mut d, pictures);
    for block in d.blocks.values_mut() {
        if let Some(new) = block.xref_path.as_ref().and_then(|p| links.get(p)) {
            Arc::make_mut(block).xref_path = Some(new.clone());
        }
    }
    let dwg = path.to_ascii_lowercase().ends_with(".dwg");
    let version = version(&d, path, source).ok_or("unsupported source version")?;
    if !file::lost_writing(&d, path, version).is_empty() {
        return Err("unsupported records".into());
    }
    let opts = SaveAs { version: Some(version), binary: !dwg && craft_dxf::is_binary(source), portable_fonts: false };
    let bytes = file::write_as().ok_or("versioned writer unavailable")?(&d, path, &opts)?;
    if bytes.len() > file::MAX_DRAWING_BYTES {
        return Err("candidate too large".into());
    }
    let reopened = if dwg {
        file::checked_copy::reopen_verified(&d, path, &bytes, &opts).map_err(|e| e.to_string())?
    } else {
        let result = (file::io().ok_or("reader unavailable")?.read)(&bytes, path)?;
        if self::version(&result, path, &bytes) != Some(version) || craft_dxf::is_binary(&bytes) != opts.binary {
            return Err("DXF records changed".into());
        }
        result
    };
    // Don't publish a rewritten copy when opaque records, class data or extra
    // per-object metadata cannot be accounted for, even if the preview looks right.
    let a = &d.foreign;
    let b = &reopened.foreign;
    if ((a.objects != b.objects || a.dictionary != b.dictionary) && !(dwg && variables_match(a, b)))
        || a.classes != b.classes
        || a.data_store != b.data_store
        || a.entities != b.entities
        || a.records != b.records
    {
        return Err("opaque records changed".into());
    }
    if !reopened.read_notes.is_empty() || !same_entities(&d, &reopened) {
        return Err("entities or references changed".into());
    }
    Ok(bytes)
}
