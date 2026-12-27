//! Desktop-only OPEN. `linear` sends bounded geometry runs before the
//! optional proxy frame. Keep ownership, class, reactors and all pointers in
//! the ordinary bridge. Only opaque bytes and plain strings can be deferred.
use acadrust::{CadDocument, DxfVersion, objects::ObjectType, xdata::XDataValue};

const MAGIC: &[u8] = b"\x00DWG-X2";
const MAX_BODY: usize = 64 << 10;
const MAX_BYTES: usize = 128 << 20;
const MAX_OBJECTS: usize = 250_000;
const MAX_GROUPS: usize = 8_000_000;
const INVALID: &str = "DWG: invalid proxy text frame";

/// Like `direct::open`, but compatibility bytes must pass through `split_runs` then `split`.
pub fn open(bytes: &[u8]) -> Result<super::Opened, String> {
    super::opened(bytes, crate::worker::ReadMode::Desktop)
}

// Only take strings whose writer and reader spelling is identical. In
// particular, leave caret, newline and DXF Unicode escapes to the codec.
fn plain(s: &str) -> bool {
    s.len() <= 255 && !s.as_bytes().iter().any(|b| matches!(b, b'\r' | b'\n' | b'^' | b'\\' | 0))
}

mod linear;
pub use linear::{Item, Primitive, Run, split_runs};

pub(crate) fn extract(doc: &mut CadDocument) -> Vec<u8> {
    let mut out = linear::extract(doc);
    let text = proxy_text(doc);
    if out.is_empty() {
        return text;
    }
    out.extend(text);
    out
}

fn proxy_text(doc: &mut CadDocument) -> Vec<u8> {
    if doc.version < DxfVersion::AC1021 || doc.object_xdata.len() < 256 {
        return Vec::new();
    }
    let mut keys = Vec::new();
    for (&h, data) in &doc.object_xdata {
        if matches!(doc.objects.get(&h), Some(ObjectType::ProxyObject(p)) if p.handle == h && !p.from_dxf)
            && !h.is_null()
            && matches!(data.records(), [app] if !app.values.is_empty())
        {
            keys.push(h);
            if keys.len() > MAX_OBJECTS {
                return Vec::new();
            }
        }
    }
    if keys.len() < 256 {
        return Vec::new();
    }
    keys.sort_unstable_by_key(|h| h.value());
    let mut out = MAGIC.to_vec();
    out.extend(0u32.to_le_bytes());
    let mut groups = 0;
    // Record: handle, byte length, string count, two bit counts, packed
    // main and text streams (each byte aligned), then length-prefixed UTF-8
    // (first the application, then the 1000 strings, including empty ones).
    for h in keys {
        let Some(app) = doc.object_xdata.get(&h).and_then(|d| d.records().first()) else { continue };
        let n = 1 + app.values.len();
        if n > 16_384 || app.application_name.is_empty() || !plain(&app.application_name) {
            continue;
        }
        if groups + n > MAX_GROUPS || out.len() + 22 + n * 256 > MAX_BYTES {
            break;
        }
        let start = out.len();
        out.extend(h.value().to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend((n as u16).to_le_bytes());
        let body = out.len();
        out.extend([0; 8]);
        let mut push = |s: &str| {
            out.push(s.len() as u8);
            out.extend_from_slice(s.as_bytes());
        };
        push(&app.application_name);
        if !app.values.iter().all(|v| match v {
            XDataValue::String(s) if plain(s) => {
                push(s);
                true
            }
            _ => false,
        }) {
            out.truncate(start);
            continue;
        }
        // Strip the body only after the entire XDATA application was admitted.
        // The compatibility writer emits 162/161 with zero lengths, followed
        // by the original references and terminator. Older DXF headers differ.
        if doc.version >= DxfVersion::AC1024
            && let Some(ObjectType::ProxyObject(p)) = doc.objects.get_mut(&h)
            && p.dwg_version >= 27
        {
            let bits = p.payload.bit_count;
            let strings = p.text_payload.bit_count;
            let bytes = bits.div_ceil(8) as usize + strings.div_ceil(8) as usize;
            if (1..=MAX_BODY).contains(&bytes) && out.len() + bytes <= MAX_BYTES && groups + n + bytes.div_ceil(127) <= MAX_GROUPS {
                out[body..body + 4].copy_from_slice(&bits.to_le_bytes());
                out[body + 4..body + 8].copy_from_slice(&strings.to_le_bytes());
                out.extend(p.payload.data());
                out.extend(p.text_payload.data());
                // Move the small binary suffix before the strings in one pass.
                out[body + 8..].rotate_right(bytes);
                p.payload = Default::default();
                p.text_payload = Default::default();
                groups += bytes.div_ceil(127);
            }
        }
        let size = out.len() - start - 14;
        out[start + 8..start + 12].copy_from_slice(&(size as u32).to_le_bytes());
        groups += n;
        doc.object_xdata.remove(&h);
    }
    if groups == 0 {
        return Vec::new();
    }
    let len = out.len() - MAGIC.len() - 4;
    out[MAGIC.len()..][..4].copy_from_slice(&(len as u32).to_le_bytes());
    out
}

pub(crate) fn join(mut extra: Vec<u8>, dxf: Vec<u8>, limit: usize) -> Result<Vec<u8>, String> {
    if extra.is_empty() {
        return Ok(dxf);
    }
    if extra.len().saturating_add(dxf.len()) > limit || extra.try_reserve_exact(dxf.len()).is_err() {
        return Err("DWG: desktop bridge size limit reached".into());
    }
    extra.extend_from_slice(&dxf);
    Ok(extra)
}

pub fn framed(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC) || bytes.starts_with(linear::MAGIC)
}

/// Own just the side data, so the caller can release the larger DXF early.
pub fn split(bytes: &[u8]) -> Result<(&[u8], Vec<u8>), String> {
    let Some(rest) = bytes.strip_prefix(MAGIC) else { return Ok((bytes, Vec::new())) };
    let (size, rest) = rest.split_first_chunk::<4>().ok_or(INVALID)?;
    let n = u32::from_le_bytes(*size) as usize;
    if !(1..=MAX_BYTES).contains(&n) {
        return Err(INVALID.into());
    }
    let (text, dxf) = rest.split_at_checked(n).ok_or(INVALID)?;
    let mut copy = Vec::new();
    copy.try_reserve_exact(n).map_err(|_| INVALID)?;
    copy.extend_from_slice(text);
    Ok((dxf, copy))
}

pub struct ProxyText<'a> {
    pub handle: u64,
    pub groups: usize,
    pub bits: u32,
    pub string_bits: u32,
    pub body: &'a [u8],
    data: &'a [u8],
}

/// Validate outer lengths, strict ordering and the combined tag budget before
/// any strings are allocated. Individual fields are checked on consumption.
pub fn index(mut text: &[u8], room: usize) -> Option<Vec<ProxyText<'_>>> {
    if text.is_empty() || text.len() > MAX_BYTES {
        return None;
    }
    let mut remaining = room.min(MAX_GROUPS);
    let mut last = 0;
    let mut items = Vec::new();
    while !text.is_empty() {
        let (h, next) = text.split_first_chunk::<8>()?;
        let handle = u64::from_le_bytes(*h);
        let (len, next) = next.split_first_chunk::<4>()?;
        let (count, next) = next.split_first_chunk::<2>()?;
        let groups = usize::from(u16::from_le_bytes(*count));
        let (data, next) = next.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        if items.len() >= MAX_OBJECTS || handle <= last || !(2..=16_384).contains(&groups) || data.len() < groups {
            return None;
        }
        let (bits, data) = data.split_first_chunk::<4>()?;
        let (strings, data) = data.split_first_chunk::<4>()?;
        let (bits, string_bits) = (u32::from_le_bytes(*bits), u32::from_le_bytes(*strings));
        let len = bits.div_ceil(8) as usize + string_bits.div_ceil(8) as usize;
        if len > MAX_BODY {
            return None;
        }
        let (body, data) = data.split_at_checked(len)?;
        if data.len() < groups {
            return None;
        }
        remaining = remaining.checked_sub(groups + len.div_ceil(127))?;
        items.try_reserve(1).ok()?;
        items.push(ProxyText { handle, groups, bits, string_bits, body, data });
        last = handle;
        text = next;
    }
    Some(items)
}

impl ProxyText<'_> {
    pub fn visit(&self, mut add: impl FnMut(i32, &str)) -> Option<()> {
        let mut data = self.data;
        for i in 0..self.groups {
            let (&len, rest) = data.split_first()?;
            let (field, next) = rest.split_at_checked(usize::from(len))?;
            let s = std::str::from_utf8(field).ok()?;
            if !plain(s) || (i == 0 && s.is_empty()) {
                return None;
            }
            add(if i == 0 { 1001 } else { 1000 }, s);
            data = next;
        }
        data.is_empty().then_some(())
    }
}
