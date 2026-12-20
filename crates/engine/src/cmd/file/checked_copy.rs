//! SAVEAS checkedDwgCopy: verify a candidate before publishing it under a new name.
//! This checks opaque records and style identities, not third-party editing semantics.
use std::path::Path;

use super::{SaveAs, Version, io};
use crate::Result;
use crate::cmd::bad;
use cadcraft_doc::{Drawing, EntityKind, Handle, RawTag, foreign::ForeignKey};

pub(super) fn check_target(path: &str, opts: &SaveAs) -> Result<()> {
    if cfg!(target_arch = "wasm32")
        || !matches!(opts.version, Some(Version::R2013 | Version::R2018))
        || Path::new(path).extension().is_none_or(|ext| !ext.eq_ignore_ascii_case("dwg"))
    {
        return Err(bad("saveas", "checkedDwgCopy requires a new .dwg path and an explicit 2013 or 2018 version on desktop"));
    }
    #[cfg(not(target_arch = "wasm32"))]
    match std::fs::symlink_metadata(path) {
        Ok(_) => return Err(bad("saveas", "choose a new file name for the checked DWG copy")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(bad("saveas", e.to_string())),
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    // A normal rename could replace a file created during verification. Link the
    // flushed temporary file under a new name only, or fail without overwriting.
    crate::atomic_write::write_making_folders_with(path, bytes, |tmp, dest| {
        if dest != path {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "choose a new DWG file, not a link"));
        }
        std::fs::hard_link(tmp, dest)?;
        // The copy has been delivered even if cleanup of the staging name fails.
        let _ = std::fs::remove_file(tmp);
        Ok(())
    })
    .map_err(|e| bad("saveas", format!("{}: {e}", path.display())))
}

// Rewritten tables, blocks and dictionaries receive new handles. Compare their
// roles, not their numbers. For other targets require a live, stable identity.
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Target<'a> {
    Role(&'a ForeignKey),
    NamedObject(&'a str),
    Handle(Handle),
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Link {
    Owner,
    Pointer(i32),
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Placement<'a> {
    Object,
    Model,
    Layout(&'a str),
    Block(&'a str),
}

// Retain multiplicity without assuming record order, 310 chunk boundaries or
// class numbers. Bound both the payload and reference inventory per drawing.
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Record<'a> {
    Proxy { placement: Placement<'a>, class: &'a str, bits: u64, string_bits: u64, data: Vec<u8>, links: Vec<(Link, Target<'a>)> },
    Style { name: &'a str, kind: i64 },
}

fn inventory(d: &Drawing) -> Result<Vec<Record<'_>>> {
    let stores = || {
        std::iter::once((Placement::Model, &d.model))
            .chain(d.layouts.iter().map(|l| (Placement::Layout(&l.name), &l.entities)))
            .chain(d.blocks.values().map(|b| (Placement::Block(&b.name), &b.entities)))
    };
    let entities = stores().flat_map(|(p, s)| s.iter().map(move |e| (p, e))).filter_map(|(p, e)| match &e.kind {
        EntityKind::Unknown(u) if u.dxf_type.trim().eq_ignore_ascii_case("ACAD_PROXY_ENTITY") => Some((p, u.tags.as_slice())),
        _ => None,
    });
    let objects =
        d.foreign.objects.iter().filter(|o| o.kind.trim().eq_ignore_ascii_case("ACAD_PROXY_OBJECT")).map(|o| (Placement::Object, o.tags.as_slice()));
    let limit = || bad("saveas", "too many records or too much proxy data to verify the DWG copy");
    let mut remaining = 64usize << 20;
    let mut records = Vec::new();
    let mut unresolved = std::collections::HashSet::new();
    let mut link_budget = 100_000usize;
    let invalid_link = || bad("saveas", "could not verify the proxy owner or reference target");
    for (placement, tags) in objects.chain(entities) {
        if records.len() >= 100_000 {
            return Err(limit());
        }
        let invalid = || bad("saveas", "could not verify the proxy class or payload");
        let class = d.foreign.proxy_class(tags).filter(|c| !c.trim().is_empty()).ok_or_else(invalid)?;
        let marker = if placement == Placement::Object { "AcDbProxyObject" } else { "AcDbProxyEntity" };
        let own = subclass(tags, marker).ok_or_else(invalid)?;
        // Entity ownership is the containing store, not a stale 330 from before
        // a move. For objects, distinguish the header owner from payload pointers.
        let mut links = Vec::new();
        let header = tags.iter().take_while(|t| t.code != 100).filter(|t| placement == Placement::Object && t.code == 330);
        let pointers = own.iter().filter(|t| matches!(t.code, 330..=369)).map(|t| (Link::Pointer(t.code), t));
        for (kind, t) in header.map(|t| (Link::Owner, t)).chain(pointers) {
            link_budget = link_budget.checked_sub(1).ok_or_else(limit)?;
            let h = Handle::parse_hex(&t.value).ok_or_else(invalid_link)?;
            let target = if let Some(role) = d.foreign.targets.get(&h).or_else(|| d.foreign.handles.get(&h)) {
                Target::Role(role)
            } else {
                if h.0 != 0 {
                    unresolved.insert(h);
                }
                Target::Handle(h)
            };
            links.push((kind, target));
        }
        let bits = own.iter().find(|t| matches!(t.code, 93 | 161)).and_then(|t| t.value.trim().parse().ok()).ok_or_else(invalid)?;
        // 2007 and later can encode a separate string stream (96 becomes 162).
        let string_bits =
            own.iter().find(|t| matches!(t.code, 96 | 162)).map(|t| t.value.trim().parse::<u64>()).transpose().map_err(|_| invalid())?.unwrap_or(0);
        let mut data = Vec::new();
        for chunk in own.iter().filter(|t| t.code == 310) {
            let hex = chunk.value.trim();
            remaining = remaining.checked_sub(hex.len()).ok_or_else(limit)?;
            if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid());
            }
            data.extend(hex.bytes().map(|b| b.to_ascii_uppercase()));
        }
        if bits > (data.len() as u64).saturating_mul(4) {
            return Err(invalid());
        }
        records.push(Record::Proxy { placement, class, bits, string_bits, data, links });
    }
    if !unresolved.is_empty() {
        // A proxy can point at another plugin's dictionary entry. Its handle
        // may also be reassigned. Index only the targets used by this inventory.
        let mut names = std::collections::HashMap::new();
        for (name, h) in &d.foreign.dictionary {
            if unresolved.contains(h) && names.insert(*h, name.as_str()).is_some() {
                return Err(invalid_link());
            }
        }
        for h in d.foreign.objects.iter().map(|o| o.handle).chain(stores().flat_map(|(_, s)| s.iter().map(|e| e.handle))) {
            unresolved.remove(&h);
        }
        if !unresolved.is_empty() {
            return Err(invalid_link());
        }
        for record in &mut records {
            let Record::Proxy { links, .. } = record else { continue };
            for (_, target) in links {
                if let Target::Handle(h) = target
                    && let Some(name) = names.get(h)
                {
                    *target = Target::NamedObject(name);
                }
            }
        }
    }
    for style in d.foreign.objects.iter().filter(|o| o.kind.trim().eq_ignore_ascii_case("VISUALSTYLE")) {
        if records.len() >= 100_000 {
            return Err(limit());
        }
        let invalid = || bad("saveas", "could not verify the visual style name or type");
        let own = subclass(&style.tags, "AcDbVisualStyle").ok_or_else(invalid)?;
        let name = own.iter().find(|t| t.code == 2).map(|t| t.value.as_str()).ok_or_else(invalid)?;
        // Modern property lists reuse group 70, so only the first is the type.
        let kind = own.iter().find(|t| t.code == 70).and_then(|t| t.value.trim().parse().ok()).ok_or_else(invalid)?;
        records.push(Record::Style { name, kind });
    }
    records.sort_unstable();
    Ok(records)
}

fn subclass<'a>(tags: &'a [RawTag], marker: &str) -> Option<&'a [RawTag]> {
    let i = tags.iter().position(|t| t.code == 100 && t.value.trim().eq_ignore_ascii_case(marker))?;
    let rest = tags.get(i + 1..)?;
    let end = rest.iter().position(|t| t.code == 100 || t.code >= 1000).unwrap_or(rest.len());
    rest.get(..end)
}

pub(super) fn verify(d: &Drawing, path: &str, bytes: &[u8], opts: &SaveAs) -> Result<()> {
    if !opts.version.is_some_and(|v| bytes.starts_with(v.code().as_bytes())) {
        return Err(bad("saveas", "the DWG writer did not return the requested version"));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if bytes.len() > super::MAX_DRAWING_BYTES {
        return Err(bad("saveas", "DWG copy is too large to reopen"));
    }
    let expected = inventory(d)?;
    let reader = io().ok_or_else(|| bad("saveas", "no reader for DWG verification"))?.read;
    let reopened = reader(bytes, path).map_err(|e| bad("saveas", format!("cannot reopen the candidate DWG: {e}")))?;
    if !reopened.read_notes.is_empty() {
        return Err(bad("saveas", "reading the candidate DWG produced warnings"));
    }
    if expected != inventory(&reopened)? {
        return Err(bad("saveas", "proxy data, references or visual style names/types changed on DWG readback; no copy was saved"));
    }
    Ok(())
}
