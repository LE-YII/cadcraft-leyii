//! A native Unknown entity can leave the pinned DXF writer as just its
//! graphics when decoding its private streams fails (e.g. dangling pointers).
//! Compare the actual bridge output with the original record, not a second
//! conversion. Do not infer loss from an empty body or from graphics alone.
use acadrust::entities::{EntityType, UnknownEntity};
use acadrust::io::dwg::dwg_reference_type::DwgReferenceType;
use acadrust::io::dwg::dwg_stream_readers::{merged_reader::DwgMergedReader, object_reader::DwgObjectReader};
use acadrust::{CadDocument, Handle};
use craft_dxf::Tag;
use std::collections::HashSet;

const MAX_ENTITIES: usize = 1_000_000;
const MAX_RECORD_BYTES: usize = 32 << 20;

fn handle(tag: &Tag) -> Option<Handle> {
    u64::from_str_radix(tag.str_ref()?.trim(), 16).ok().map(Handle::new)
}

fn opaque(e: &EntityType) -> Option<&UnknownEntity> {
    match e {
        EntityType::Unknown(u) if u.dwg_type_code >= 500 && u.raw_dxf_codes.is_none() => Some(u),
        _ => None,
    }
}

/// Only check entities for which the library itself constructs a new proxy.
/// Existing proxies may legitimately have no source version or private data.
pub(super) fn complete(doc: &CadDocument, dxf: &[u8]) -> bool {
    let mut pending = HashSet::new();
    for u in doc.entities().filter_map(opaque) {
        if pending.len() >= MAX_ENTITIES || !pending.insert(u.common.handle) {
            return false;
        }
    }
    if pending.is_empty() {
        return true;
    }
    let mut proxy = false;
    let mut current = None;
    let mut ok = true;
    let parsed = craft_dxf::visit_with_limit(dxf, dxf.len(), |tag| {
        if !ok {
            return;
        }
        if tag.code == 0 {
            ok = current.is_none();
            proxy = tag.str_ref() == Some("ACAD_PROXY_ENTITY");
        } else if proxy && tag.code == 5 {
            proxy = false;
            let Some(h) = handle(&tag) else { return };
            let Some(u) = doc.get_entity(h).and_then(opaque) else { return };
            // Duplicate matches are ambiguous, not evidence of preservation.
            ok = pending.remove(&h);
            if ok {
                current = Record::open(u);
                ok = current.is_some();
            }
        } else if let Some(record) = &mut current {
            match record.accept(&tag) {
                Some(true) => current = None,
                Some(false) => (),
                None => ok = false,
            }
        }
    });
    parsed.is_ok() && ok && current.is_none() && pending.is_empty()
}

// One bounded native record at a time; no second drawing or list of DXF tags.
struct Record {
    stream: DwgMergedReader,
    handle: u64,
    class: i16,
    version: i32,
    phase: Phase,
}

#[derive(Clone, Copy)]
enum Phase {
    Common,
    ProxyId,
    Class,
    Version,
    Graphics,
    MainSize,
    Data,
}

impl Record {
    fn open(u: &UnknownEntity) -> Option<Self> {
        let data = u.raw_dwg_data.as_deref()?;
        if data.len() > MAX_RECORD_BYTES || usize::try_from(u.dwg_handle_bits).ok()? > data.len().checked_mul(8)? {
            return None;
        }
        let version = u.dwg_source_version.or_else(|| u.common.raw_record.as_ref().map(|r| r.version))?;
        let reader = DwgObjectReader::new(Vec::new(), version, Default::default()).ok()?;
        let (class, mut stream) = reader.read_raw_record(data, u.dwg_handle_bits).ok()?;
        let common = reader.read_common_entity_data(&mut stream, class);
        stream.check_error().ok()?;
        let handle = common.common.handle;
        if class != u.dwg_type_code || handle != u.common.handle.value() {
            return None;
        }
        Some(Self { stream, handle, class, version: crate::native::proxy_dwg_version(version)?, phase: Phase::Common })
    }

    // Group 310 before 93/161 is the preview, not the application data.
    // Each private stream is independently byte-padded in the bridge.
    fn chunk(&mut self, tag: &Tag) -> Option<()> {
        let hex = tag.str_ref()?.trim();
        if hex.len() > 254 || !hex.len().is_multiple_of(2) || !hex.is_ascii() {
            return None;
        }
        for pair in hex.as_bytes().chunks_exact(2) {
            let actual = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
            let main = self.stream.main_remaining_bits();
            let expected = if main >= 8 {
                self.stream.read_byte()
            } else {
                let n = if main > 0 { main } else { self.stream.text_remaining_bits().min(8) };
                if n <= 0 {
                    return None;
                }
                let mut byte = 0;
                for bit in 0..n {
                    let set = if main > 0 { self.stream.read_bit() } else { self.stream.read_text_bit() };
                    byte |= u8::from(set) << (7 - bit);
                }
                byte
            };
            if actual != expected {
                return None;
            }
        }
        Some(())
    }

    fn reference(&mut self, tag: &Tag) -> Option<()> {
        if self.stream.handle_remaining_bits() < 8 {
            return None;
        }
        let (target, kind) = self.stream.read_handle_reference(self.handle);
        let code = match kind {
            DwgReferenceType::SoftPointer | DwgReferenceType::Undefined => 330,
            DwgReferenceType::HardPointer => 340,
            DwgReferenceType::SoftOwnership => 350,
            DwgReferenceType::HardOwnership => 360,
        };
        (code == tag.code && handle(tag)?.value() == target).then_some(())
    }

    /// Some(true) finishes a verified record; None rejects incomplete conversion.
    fn accept(&mut self, tag: &Tag) -> Option<bool> {
        use Phase::{Class, Common, Data, Graphics, MainSize, ProxyId, Version};
        self.phase = match (self.phase, tag.code) {
            (Common, 100) if tag.str_ref() == Some("AcDbProxyEntity") => ProxyId,
            (Common, _) => Common,
            (ProxyId, 90) if tag.checked_i64()? == 498 => Class,
            (Class, 91) if tag.checked_i64()? == i64::from(self.class) => Version,
            // A successful decode assigns the source DWG format even for a
            // genuinely empty private body. The graphics-only fallback does not.
            (Version, 71 | 95) if tag.checked_i64()? & 0xffff == i64::from(self.version) => Graphics,
            (Graphics, 97 | 70 | 92 | 160 | 310) => Graphics,
            (Graphics, 96 | 162) if tag.checked_i64()? == self.stream.text_remaining_bits() => MainSize,
            (Graphics | MainSize, 93 | 161)
                if tag.checked_i64()? == self.stream.main_remaining_bits()
                    && (matches!(self.phase, MainSize) || self.stream.text_remaining_bits() == 0) =>
            {
                Data
            }
            (Data, 310) => {
                self.chunk(tag)?;
                Data
            }
            (Data, 330 | 340 | 350 | 360) => {
                self.reference(tag)?;
                Data
            }
            (Data, 94) => {
                self.stream.check_error().ok()?;
                return (tag.checked_i64()? == 0
                    && self.stream.main_remaining_bits() == 0
                    && self.stream.text_remaining_bits() == 0
                    && self.stream.handle_remaining_bits() < 8)
                    .then_some(true);
            }
            _ => return None,
        };
        Some(false)
    }
}
