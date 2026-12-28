//! DWG routing. Only the compatibility branch touches DXF; the public DXF reader and writer
//! do not interpret native model frames, merge markers or source bytes.
use crate::{
    Drawing, IoError, ReadControl, Result, SourceRead, Version, cadcraft_dwg_message, dwg_delta, dwg_error, dxf_read, dxf_write, save_version,
};
use cadcraft_doc::{Entity, EntityKind, read_control::ReadStage};
use craft_dwg::delta::Shape;

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod direct;

pub(super) fn shape(e: &Entity) -> Option<Shape> {
    let xyz = |p: cadcraft_geom::Vec3| [p.x, p.y, p.z];
    match &e.kind {
        EntityKind::Line(l) => Some(Shape::Line(xyz(l.a), xyz(l.b))),
        EntityKind::Circle(c) => Some(Shape::Circle(xyz(c.center), c.radius)),
        EntityKind::Arc(a) => Some(Shape::Arc(xyz(a.center), a.radius, a.start, a.end)),
        EntityKind::Point(p) if p.angle == 0.0 => Some(Shape::Point(xyz(p.p))),
        _ => None,
    }
}

pub(super) fn read(bytes: &[u8], control: &ReadControl, bridge_limit: usize) -> Result<SourceRead> {
    read_using(bytes, control, false, |dxf| {
        if bridge_limit != 0 && dxf.len() <= bridge_limit {
            Ok((read_bridge(&dxf, control)?, Some(dxf)))
        } else {
            Ok((read_bridge(dxf, control)?, None))
        }
    })
}

/// The audit retains original DXF bytes; desktop opens can cache a compressed
/// rendition. Neither changes admission or the native records attached below.
pub(super) fn read_using(
    bytes: &[u8],
    control: &ReadControl,
    desktop: bool,
    parse: impl FnOnce(Vec<u8>) -> Result<(Drawing, Option<Vec<u8>>)>,
) -> Result<SourceRead> {
    control.stage(ReadStage::ConvertingDwg);
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    let decoded = if desktop { craft_dwg::direct::desktop::open(bytes) } else { craft_dwg::direct::open(bytes) };
    #[cfg(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))]
    let decoded = craft_dwg::decode_with_records(bytes, craft_dwg::Limits::DEFAULT);
    #[cfg(test)]
    if crate::CANCEL_IN_DECODE.with(std::cell::Cell::get) {
        control.cancel();
    }
    // A cancel that came while the DWG was converted wins over the conversion's own failure.
    if control.cancelled() {
        return Err(IoError::Cancelled);
    }
    let decoded = decoded.map_err(dwg_error)?;
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    let (decoded, reason) = match decoded {
        craft_dwg::direct::Opened::Native(ref model) | craft_dwg::direct::Opened::Source { ref model, .. } if !direct::supported(model) => {
            (craft_dwg::decode_with_records(bytes, craft_dwg::Limits::DEFAULT).map_err(dwg_error)?, "host-projection")
        }
        craft_dwg::direct::Opened::Native(model) => {
            return Ok(SourceRead { drawing: direct::drawing(model, control)?, bridge: None, dwg_admission: Some("standalone-exact") });
        }
        craft_dwg::direct::Opened::Source { model, exact } => {
            let marker = model.profile.marker();
            let mut d = direct::drawing(model, control)?;
            let code = craft_dwg::version(bytes).ok_or_else(|| IoError::Format("DWG: invalid source version".into()))?;
            d.header.set_str("ACADVER", &code);
            if !exact {
                d.read_notes.push(craft_dwg::direct::UNVERIFIED.into());
            }
            let foreign = std::sync::Arc::make_mut(&mut d.foreign);
            foreign.dwg_records = marker.into();
            foreign.dwg_source = bytes.into();
            return Ok(SourceRead { drawing: d, bridge: None, dwg_admission: Some(if exact { "source-exact" } else { "source-view-only" }) });
        }
        craft_dwg::direct::Opened::Compatibility(view) => {
            let reason = view.fallback.map_or("not-probed", craft_dwg::Fallback::code);
            (view, reason)
        }
    };
    #[cfg(all(target_os = "freebsd", target_arch = "aarch64"))]
    let reason = "not-probed";
    let craft_dwg::Conversion { bytes: dxf, notes, records, .. } = decoded;
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    let framed = craft_dwg::direct::desktop::framed(&dxf);
    #[cfg(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))]
    let framed = false;
    let (mut d, bridge) = match parse(dxf) {
        // Never publish a partial projection (e.g. if ownership filtering removed a proxy).
        Err(_) if desktop && framed && !control.cancelled() => return read(bytes, control, 0),
        result => result?,
    };
    if !records.is_empty() {
        let foreign = std::sync::Arc::make_mut(&mut d.foreign);
        if craft_dwg::delta::required(&records) {
            foreign.dwg_source = bytes.into();
        }
        foreign.dwg_records = records.into();
    }
    d.read_notes = notes.into_iter().map(|note| cadcraft_dwg_message(&note)).collect();
    Ok(SourceRead {
        drawing: d,
        bridge,
        #[cfg(not(target_arch = "wasm32"))]
        dwg_admission: Some(reason),
    })
}

pub(super) fn read_bridge(dxf: impl AsRef<[u8]>, control: &ReadControl) -> Result<Drawing> {
    let mut d = dxf_read::read_with_origin(dxf, true, control).map_err(|e| match e {
        IoError::Cancelled => IoError::Cancelled,
        e => IoError::Format(format!("{e} (in the DXF converted from this DWG)")),
    })?;
    if d.foreign.complete_class_table {
        std::sync::Arc::make_mut(&mut d.foreign).dwg_class_table = true;
    }
    if control.cancelled() { Err(IoError::Cancelled) } else { Ok(d) }
}

fn default_dwg(d: &Drawing) -> Version {
    if d.foreign.dwg_source.is_empty() { save_version(d).max(Version::R2004) } else { save_version(d) }
}

/// Explicit corpus opt-in only. Exercise a real edit through CREATE/REVISE,
/// never MERGE or a compatibility writer. No candidate is delivered to disk.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
pub(super) fn probe_edit(d: &Drawing, original: &[u8]) -> &'static str {
    let mut edited = d.clone();
    let scale = if d.header.f64("LTSCALE", 1.) == 1. { 2. } else { 1. };
    edited.header.set_f64("LTSCALE", scale);
    let version = default_dwg(d);
    let Ok(Some(bytes)) = native_bytes(&edited, version) else { return "native-write-failed" };
    if bytes == original || bytes.get(..6) != original.get(..6) {
        return "unchanged-or-version-mismatch";
    }
    let Ok(back) = read(&bytes, &ReadControl::default(), usize::MAX) else { return "native-reopen-failed" };
    if back.bridge.is_some() || !matches!(back.dwg_admission, Some("standalone-exact" | "source-exact")) {
        return "native-reopen-not-exact";
    }
    if !d.foreign.dwg_source.is_empty() {
        std::sync::Arc::make_mut(&mut edited.foreign).dwg_source = bytes.into();
    }
    if edited != back.drawing {
        return "edit-mismatch";
    }
    "ltscale-verified"
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn native_bytes(d: &Drawing, version: Version) -> Result<Option<Vec<u8>>> {
    if craft_dwg::direct::Profile::from_marker(&d.foreign.dwg_records).is_some() {
        return direct::revise(d, version).map(Some);
    }
    if version == Version::R2018
        && let Some(model) = direct::model(d)
    {
        return craft_dwg::direct::write(&model).map_err(dwg_error);
    }
    Ok(None)
}

pub(super) fn write(d: &Drawing, version: Option<Version>) -> Result<(Vec<u8>, craft_dwg::Unwritten)> {
    let version = version.unwrap_or_else(|| default_dwg(d));
    #[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
    if let Some(bytes) = native_bytes(d, version)? {
        return Ok((bytes, Default::default()));
    }
    // Native preservation takes precedence. Never reconstruct an opaque source from a simple view.
    if !d.foreign.dwg_source.is_empty() || craft_dwg::delta::required(&d.foreign.dwg_records) {
        return dwg_delta::write(d, version).map(|bytes| (bytes, Default::default()));
    }
    // The compatibility encoder restores verified native records outside the bridge DXF.
    bridge_write(d, version, &d.foreign.dwg_records)
}

fn bridge_write(d: &Drawing, version: Version, records: &[u8]) -> Result<(Vec<u8>, craft_dwg::Unwritten)> {
    encode_bridge(d, version, records, dxf_write::dwg_bridge(d, version))
}

fn encode_bridge(
    d: &Drawing,
    version: Version,
    records: &[u8],
    (bridge, omitted): (String, craft_dwg::Unwritten),
) -> Result<(Vec<u8>, craft_dwg::Unwritten)> {
    let (bytes, mut unwritten) =
        craft_dwg::encode_with_records(bridge.as_bytes(), version.code(), d.foreign.version.as_deref(), records).map_err(dwg_error)?;
    for (kind, omitted) in omitted {
        let count = unwritten.entry(kind).or_default();
        *count = count.saturating_add(omitted);
    }
    Ok((bytes, unwritten))
}

/// Losses and substitutions specific to an explicit compatibility export.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Compatibility {
    pub native_merge_skipped: bool,
    pub proxy_fallback: Option<String>,
    pub dictionary_links_changed: bool,
    pub unresolved_classes: std::collections::BTreeMap<String, usize>,
    pub picture_blocks: usize,
    pub proxies_without_picture: usize,
}

/// Encode a separate, potentially lossy copy. Never use for in-place saves.
pub fn compatible_dwg(d: &Drawing, version: Version) -> Result<(Vec<u8>, craft_dwg::Unwritten, Compatibility)> {
    encode_copy(d, version, false)
}

/// Explicit graphics-only export, never the default SAVEAS route.
pub fn picture_dwg(d: &Drawing, version: Version) -> Result<(Vec<u8>, craft_dwg::Unwritten, Compatibility)> {
    encode_copy(d, version, true)
}

fn encode_copy(d: &Drawing, version: Version, pictures: bool) -> Result<(Vec<u8>, craft_dwg::Unwritten, Compatibility)> {
    use std::{collections::HashMap, sync::Arc};
    let mut report = Compatibility::default();
    let f = &d.foreign;
    let merge = craft_dwg::delta::required(&f.dwg_records);
    if f.version.as_deref().is_none_or(|v| v == version.code())
        || (merge && (f.dwg_source.is_empty() || !f.dwg_source.starts_with(f.version.as_deref().unwrap_or_default().as_bytes())))
        || (!merge && !f.dwg_source.is_empty())
    {
        return write(d, Some(version)).map(|(b, n)| (b, n, report));
    }
    // Keep source metadata shared. Only the encoder's native merge marker is omitted.
    let mut copy = d.clone();
    report.native_merge_skipped = merge;
    let mut replacements = HashMap::new();
    let mut budget = 1_000_000usize;
    let mut has_proxy = false;
    let mut names: std::collections::HashSet<_> = d.blocks.keys().filter(|_| pictures).map(|n| n.to_ascii_uppercase()).collect();
    for e in crate::dxf_raw::all_entities(d) {
        let EntityKind::Unknown(u) = &e.kind else { continue };
        if !u.dxf_type.eq_ignore_ascii_case("ACAD_PROXY_ENTITY") {
            continue;
        }
        has_proxy = true;
        if u.graphics.is_empty() {
            report.proxies_without_picture += 1;
            let class = f.proxy_class(&u.tags).unwrap_or("<unknown>");
            *report.unresolved_classes.entry(class.chars().take(128).collect()).or_default() += 1;
            continue;
        }
        if !pictures {
            continue;
        }
        budget = budget.checked_sub(u.graphics.len()).ok_or_else(|| IoError::Format("DWG: proxy picture limit exceeded".into()))?;
        let name = format!("CADCRAFT_PROXY_{}", e.handle.hex());
        if !names.insert(name.clone()) || replacements.insert(e.handle, name.clone()).is_some() {
            return Err(IoError::Format("DWG: ambiguous proxy block name or handle".into()));
        }
        // Both base and insertion are zero: picture coordinates are already in the parent space.
        let mut block = cadcraft_doc::Block::new(&name);
        for g in &u.graphics {
            let mut child = g.clone();
            child.handle = copy.new_handle();
            block.entities.push(child);
        }
        copy.blocks.insert(name, Arc::new(block));
    }
    report.picture_blocks = replacements.len();
    if !replacements.is_empty() {
        let mut replace = |store: &mut cadcraft_doc::EntityStore| {
            store.modify_each(
                |e| replacements.remove(&e.handle),
                |e, block| {
                    e.kind = EntityKind::Insert(cadcraft_doc::Insert { block, ..Default::default() });
                },
            );
        };
        replace(&mut copy.model);
        for layout in &mut copy.layouts {
            replace(&mut layout.entities);
        }
        for block in copy.blocks.values_mut() {
            replace(&mut Arc::make_mut(block).entities);
        }
    }
    if version == Version::R2007 && (has_proxy || f.objects.iter().any(|o| o.kind.eq_ignore_ascii_case("ACAD_PROXY_OBJECT"))) {
        let records = if merge { &[][..] } else { f.dwg_records.as_ref() };
        match encode_bridge(&copy, version, records, dxf_write::proxy_bridge(&copy, version, true)) {
            Ok((b, mut n)) => {
                report.dictionary_links_changed = n.remove("PROXY_DICTIONARY_LINKS_CHANGED").is_some();
                return Ok((b, n, report));
            }
            Err(e) => report.proxy_fallback = Some(e.to_string()),
        }
    }
    // Ordinary snapshots still go through record restoration and validation, including
    // incomplete/preview-only markers which must continue to reject the export.
    let (bytes, omitted) = if merge { bridge_write(&copy, version, &[])? } else { write(&copy, Some(version))? };
    Ok((bytes, omitted, report))
}
