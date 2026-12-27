//! Desktop open optimizations. Keep the untrusted DWG decoder in its usual worker.
use crate::{Drawing, IoError, ReadControl, Result};
use craft_dxf::Tag;
use rayon::prelude::*;
use std::sync::{Arc, Mutex};

// Cache only a successful conversion, not the mutable drawing, file access or
// external references. A new open still reads the file and checks every byte.
struct Bridge {
    source: Arc<[u8]>,
    dxf: Rendition,
    notes: Vec<String>,
    records: Arc<[u8]>,
}

static LAST: Mutex<Option<Arc<Bridge>>> = Mutex::new(None);
const MAX_BYTES: usize = 48 << 20;

// A compact DWG may expand to hundreds of MiB. Keep a single bounded,
// in-memory rendition, not a second live Drawing or an on-disk copy.
const MAX_RENDITION: usize = 384 << 20;
const MAX_CACHE: usize = 128 << 20;
const CHUNK: usize = 2 << 20;

enum Rendition {
    Plain(Box<[u8]>),
    Deflated { len: usize, chunks: Vec<Box<[u8]>> },
}

impl Rendition {
    fn pack(bytes: &[u8], budget: usize, control: &ReadControl) -> Option<Self> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let room = AtomicUsize::new(budget);
        let chunks = bytes
            .par_chunks(CHUNK)
            .map(|part| {
                if control.cancelled() || room.load(Ordering::Relaxed) == 0 {
                    return None;
                }
                let data = miniz_oxide::deflate::compress_to_vec(part, 1);
                room.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |r| r.checked_sub(data.len())).ok()?;
                Some(data.into_boxed_slice())
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self::Deflated { len: bytes.len(), chunks })
    }

    fn size(&self) -> usize {
        match self {
            Self::Plain(data) => data.len(),
            Self::Deflated { chunks, .. } => chunks.iter().map(|c| c.len()).sum(),
        }
    }

    fn unpack(&self, control: &ReadControl) -> Option<std::borrow::Cow<'_, [u8]>> {
        match self {
            Self::Plain(data) => Some(std::borrow::Cow::Borrowed(data)),
            Self::Deflated { len, chunks } => {
                if *len > MAX_RENDITION || chunks.len() != len.div_ceil(CHUNK) {
                    return None;
                }
                let mut out = Vec::new();
                out.try_reserve_exact(*len).ok()?;
                out.resize(*len, 0);
                out.par_chunks_mut(CHUNK).zip(chunks).try_for_each(|(dest, data)| {
                    if control.cancelled() {
                        return None;
                    }
                    let n = miniz_oxide::inflate::decompress_slice_iter_to_slice(dest, std::iter::once(data.as_ref()), false, false).ok()?;
                    (n == dest.len()).then_some(())
                })?;
                Some(std::borrow::Cow::Owned(out))
            }
        }
    }
}

fn parse_for_cache(bytes: Vec<u8>, source_size: usize, control: &ReadControl) -> Result<(Drawing, Option<Rendition>)> {
    if bytes.len() <= MAX_BYTES.saturating_sub(source_size) {
        return Ok((crate::read_bridge(&bytes, control)?, Some(Rendition::Plain(bytes.into_boxed_slice()))));
    }
    // Overlap compression with parsing. Both consumers release their Arc as
    // soon as they finish with the bytes, before object materialization.
    static PACKING: Mutex<()> = Mutex::new(());
    if bytes.len() <= MAX_RENDITION
        && let Ok(_guard) = PACKING.try_lock()
    {
        let bytes = Arc::new(bytes);
        let other = bytes.clone();
        return std::thread::scope(|scope| {
            let task = std::thread::Builder::new().spawn_scoped(scope, move || Rendition::pack(&other, MAX_CACHE - source_size, control));
            let drawing = crate::read_bridge(Shared(bytes), control)?;
            let packed = task.ok().and_then(|task| task.join().ok()).flatten();
            Ok((drawing, packed))
        });
    }
    Ok((crate::read_bridge(bytes, control)?, None))
}

struct Shared(Arc<Vec<u8>>);
impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// The desktop's background reader. One bounded, memory-only DWG conversion is
/// reusable even after closing the tab. No lock is held during parsing or I/O.
pub fn read_desktop(bytes: &[u8], name: &str, control: &ReadControl) -> Result<Drawing> {
    if !craft_dwg::is_dwg(bytes) || bytes.len() > MAX_BYTES {
        return crate::read_controlled(bytes, name, control);
    }
    if control.cancelled() {
        return Err(IoError::Cancelled);
    }
    let cached = LAST.lock().ok().and_then(|c| c.clone());
    if let Some(hit) = cached.filter(|entry| entry.source.as_ref() == bytes)
        && let Some(data) = hit.dxf.unpack(control)
    {
        let mut d = crate::read_bridge(data, control)?;
        d.read_notes.clone_from(&hit.notes);
        if !hit.records.is_empty() {
            let foreign = Arc::make_mut(&mut d.foreign);
            foreign.dwg_records = hit.records.clone();
            if craft_dwg::delta::required(&hit.records) {
                foreign.dwg_source = hit.source.clone();
            }
        }
        return Ok(d);
    }
    if control.cancelled() {
        return Err(IoError::Cancelled);
    }
    let mut bridge = None;
    let d = crate::dwg::read_using(bytes, control, true, |dxf| {
        let (drawing, cached) = parse_for_cache(dxf, bytes.len(), control)?;
        bridge = cached;
        Ok((drawing, None))
    })?
    .drawing;
    if let Some(dxf) = bridge
        && !control.cancelled()
        && d.read_notes.len() <= 256
        && d.read_notes.iter().all(|n| n.len() <= 4096)
        && bytes.len().saturating_add(dxf.size()).saturating_add(d.foreign.dwg_records.len()) <= MAX_CACHE
    {
        let entry = Arc::new(Bridge {
            source: if d.foreign.dwg_source.is_empty() { bytes.into() } else { d.foreign.dwg_source.clone() },
            dxf,
            notes: d.read_notes.clone(),
            records: d.foreign.dwg_records.clone(),
        });
        if let Ok(mut cached) = LAST.lock() {
            *cached = Some(entry);
        }
    }
    Ok(d)
}

/// Only opaque binary chunks and non-pointer strings are deferred. The full graph has already decided
/// which objects survive. Require one retained proxy per record, in the
/// writer's handle order, or retry with the ordinary complete bridge.
#[cfg(not(all(target_os = "freebsd", target_arch = "aarch64")))]
pub(super) fn attach_proxy_text(d: &mut Drawing, text: &[u8], groups: usize, control: &ReadControl) -> Result<()> {
    let invalid = || IoError::Format("DWG: inconsistent proxy text frame".into());
    let index = craft_dwg::direct::desktop::index(text, craft_dxf::max_tags().saturating_sub(groups)).ok_or_else(invalid)?;
    let mut proxies = Arc::make_mut(&mut d.foreign).objects.iter_mut().filter(|o| o.kind == "ACAD_PROXY_OBJECT");
    let mut work = Vec::new();
    work.try_reserve_exact(index.len()).map_err(|_| invalid())?;
    for record in index {
        let obj = proxies.find(|o| o.handle.0 >= record.handle).ok_or_else(invalid)?;
        if obj.handle.0 != record.handle || obj.tags.iter().any(|t| t.code == 1001) {
            return Err(invalid());
        }
        work.push((obj, record));
    }
    work.into_par_iter().try_for_each(|(obj, record)| {
        if control.cancelled() {
            return Err(IoError::Cancelled);
        }
        obj.tags.try_reserve_exact(record.groups + record.body.len().div_ceil(127)).map_err(|_| invalid())?;
        if !record.body.is_empty() {
            restore_body(&mut obj.tags, &record).ok_or_else(invalid)?;
        }
        record.visit(|code, value| obj.tags.push(cadcraft_doc::RawTag { code, value: value.into() })).ok_or_else(invalid)
    })
}

/// Recreate the compatibility writer's 127-byte hex chunks, ahead of any
/// references. Neither the object graph nor class lookup depends on these.
#[cfg(not(all(target_os = "freebsd", target_arch = "aarch64")))]
fn restore_body(tags: &mut Vec<cadcraft_doc::RawTag>, record: &craft_dwg::direct::desktop::ProxyText<'_>) -> Option<()> {
    let at = tags.iter().position(|t| t.code == 162)?;
    if tags.iter().any(|t| t.code == 310) || tags.last()?.code != 94 {
        return None;
    }
    let [strings, data] = tags.get_mut(at..at + 2)? else { return None };
    if strings.value != "0" || data.code != 161 || data.value != "0" {
        return None;
    }
    strings.value = record.string_bits.to_string();
    data.value = record.bits.to_string();
    let chunks = record.body.chunks(127).map(|part| {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let mut value = String::with_capacity(part.len() * 2);
        for &b in part {
            value.push(char::from(HEX[usize::from(b >> 4)]));
            value.push(char::from(HEX[usize::from(b & 15)]));
        }
        cadcraft_doc::RawTag { code: 310, value }
    });
    tags.splice(at + 2..at + 2, chunks);
    Some(())
}

/// Parallelize complete, regular code/value pairs after file-wide decoding. Noncanonical
/// input falls back to the full parser (including codepage detection, EOF and
/// line-numbered errors). Bound the extra working set and total tags up front.
pub(super) fn parse_large(bytes: &[u8], from_dwg: bool, control: &ReadControl) -> Option<Vec<Tag>> {
    let limit = if from_dwg { MAX_RENDITION } else { MAX_BYTES };
    if !(3 << 20..=limit).contains(&bytes.len()) || craft_dxf::is_binary(bytes) {
        return None;
    }
    let jobs = std::thread::available_parallelism().ok()?.get().min(4);
    if jobs < 2 {
        return None;
    }
    // Opening a selection of drawings should not start a thread pool per tab.
    static PARSING: Mutex<()> = Mutex::new(());
    let _guard = PARSING.try_lock().ok()?;
    parse_parts(bytes, jobs, control)
}

fn parse_parts(bytes: &[u8], jobs: usize, control: &ReadControl) -> Option<Vec<Tag>> {
    // A GBK file may have stretches of valid UTF-8. Choose its encoding once,
    // never from a chunk. Leave other legacy encodings to the serial reader.
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let code_page = || {
        let mut fields = bytes.split(|&b| b == b'\n' || b == b'\r').map(<[u8]>::trim_ascii).filter(|l| !l.is_empty());
        let field = fields.find(|f| f.eq_ignore_ascii_case(b"$DWGCODEPAGE") || *f == b"ENDSEC")?;
        if field == b"ENDSEC" || fields.next()? != b"3" {
            return None;
        }
        fields.next()
    };
    let decoded;
    let text = match std::str::from_utf8(bytes) {
        Ok(s) => {
            // DOS864 is the one legacy code page that can change ASCII %.
            if s.contains('%') && s.is_ascii() && code_page().is_some_and(|p| p.eq_ignore_ascii_case(b"DOS864")) {
                return None;
            }
            s
        }
        Err(_) => {
            if bytes.len() > MAX_BYTES || !matches!(code_page()?, b"GB2312" | b"ANSI_936" | b"GBK") {
                return None;
            }
            decoded = craft_dxf::decode_code_page(bytes, "GBK")?;
            &decoded
        }
    };
    // Count complete pairs before allocating. Never let a chunk strip a BOM
    // in the middle of a file. Blank code lines and early EOF produce fewer
    // tags than counted; in those cases retry with the ordinary parser.
    // Bound the scratch space per worker even for expanded DWG renditions.
    const BATCH: usize = 65_536;
    let limit = craft_dxf::max_tags().min(if bytes.len() > MAX_BYTES { 20_000_000 } else { 3_000_000 });
    let mut parts = Vec::new();
    let mut total = 0;
    // Count fixed byte ranges independently. A range may end inside a UTF-8
    // character, a CRLF or a code/value pair. Only cut at an even-numbered
    // newline, carrying the unfinished suffix into the next batch.
    let width = (text.len() / jobs).clamp(1, 512 << 10);
    let data = text.as_bytes();
    let counts = data
        .par_chunks(width)
        .enumerate()
        .map(|(i, part)| {
            if control.cancelled() {
                return None;
            }
            let mut lines = 0usize;
            let mut bad = false;
            for pair in part.windows(2) {
                lines += usize::from(pair[0] == b'\n');
                bad |= (pair[0] == b'\r') & (pair[1] != b'\n');
            }
            let end = i * width + part.len();
            if bad || (part.last() == Some(&b'\r') && data.get(end) != Some(&b'\n')) {
                return None;
            }
            Some(lines + usize::from(part.last() == Some(&b'\n')))
        })
        .collect::<Option<Vec<_>>>();
    if control.cancelled() {
        return Some(Vec::new());
    }
    let mut start = 0;
    let mut pending = 0;
    for (i, count) in counts?.into_iter().enumerate() {
        let end = ((i + 1) * width).min(data.len());
        let last = end == data.len();
        pending += count + usize::from(last && !data.ends_with(b"\n"));
        if pending < 2 {
            continue;
        }
        let cut = if last {
            if pending % 2 != 0 {
                return None;
            }
            end
        } else {
            let range = data.get(start..end)?;
            start
                + range
                    .iter()
                    .rposition(|&b| b == b'\n')
                    .and_then(|pos| if pending % 2 == 0 { Some(pos) } else { range.get(..pos)?.iter().rposition(|&b| b == b'\n') })?
                + 1
        };
        let pairs = pending / 2;
        let part = text.get(start..cut)?;
        if pairs > BATCH || part.starts_with('\u{feff}') || part.len() > 8 << 20 || total + pairs > limit {
            return None;
        }
        parts.push((part, pairs));
        total += pairs;
        pending %= 2;
        start = cut;
    }
    if start != data.len() || parts.len() < 2 {
        return None;
    }
    let mut tags = Vec::new();
    tags.try_reserve_exact(total).ok()?;
    std::thread::scope(|scope| {
        let jobs = jobs.min(parts.len());
        let mut receivers = Vec::new();
        for lane in 0..jobs {
            let work = parts.iter().skip(lane).step_by(jobs);
            // Rendezvous bounds each lane to one batch. Dropping receivers on
            // cancellation or malformed input unblocks every sender before join.
            let (tx, rx) = std::sync::mpsc::sync_channel(0);
            std::thread::Builder::new()
                .spawn_scoped(scope, move || {
                    for &(part, _) in work {
                        if control.cancelled() || tx.send(craft_dxf::parse_ascii(part)).is_err() {
                            break;
                        }
                    }
                })
                .ok()?;
            receivers.push(rx);
        }
        for (&(_, count), rx) in parts.iter().zip(receivers.iter().cycle()) {
            if control.cancelled() {
                return Some(Vec::new());
            }
            let mut chunk = rx.recv().ok()?.ok()?;
            if chunk.len() != count
                || (tags.len() + count < total && chunk.last().is_some_and(|t| t.code == 0 && t.str_ref().is_some_and(|s| s.trim_end() == "EOF")))
            {
                return None;
            }
            tags.append(&mut chunk);
        }
        Some(tags)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_tags_match_serial_including_legacy_text_and_unknown_fields() {
        let gbk = b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n  9\r\n$DWGCODEPAGE\r\n  3\r\nGB2312\r\n  0\r\nENDSEC\r\n  0\r\nTEXT\r\n  1\r\n\xd6\xd0\xce\xc4\r\n  0\r\nEOF\r\n";
        let utf8 = "\u{feff}0\nTEXT\n5\nABC\n1\n中文\\U+00B0\n999\nX\n40\nbad\n1\n\n0\nEOF";
        for bytes in [gbk.as_slice(), utf8.as_bytes()] {
            let expected = craft_dxf::parse(bytes).unwrap();
            for jobs in 2..=4 {
                assert_eq!(parse_parts(bytes, jobs, &ReadControl::new()).unwrap(), expected);
            }
        }
    }

    #[test]
    fn byte_ranges_can_end_inside_unicode_crlf_and_unfinished_pairs() {
        let control = ReadControl::new();
        let width = 512 << 10;
        for suffix in ["\r\n", "中\r\n", "\r\n  8\r\n图层\r\n"] {
            let mut text = String::from("0\r\nLINE\r\n  8\r\n");
            text.push_str(&"a".repeat(width - text.len() - 1));
            text.push_str(suffix);
            text.push_str(&"0\r\nPOINT\r\n 10\r\n1.5\r\n".repeat(32_000));
            text.push_str("0\r\nEOF");
            assert_eq!(parse_parts(text.as_bytes(), 2, &control).unwrap(), craft_dxf::parse(text.as_bytes()).unwrap());
            if suffix.starts_with('\r') {
                text.replace_range(width..width + 1, "x");
                assert!(parse_parts(text.as_bytes(), 2, &control).is_none());
            }
        }
    }

    #[test]
    fn irregular_pairs_and_early_eof_stay_with_the_serial_parser() {
        assert!(parse_parts(b"9\n$DWGCODEPAGE\n3\nDOS864\n1\n50%\n0\nEOF\n", 2, &ReadControl::new()).is_none());
        for data in
            ["0\nEOF\n0\nTEXT\n", "0\nTEXT\n\n1\ntext\n", "0\rTEXT\r1\rtext\r", "0\nTEXT\n1\n", "0\nTEXT\nx\ninvalid\n", "0\nTEXT\n\u{feff}1\ntext\n"]
        {
            assert!(parse_parts(data.as_bytes(), 2, &ReadControl::new()).is_none(), "{data:?}");
        }
    }

    #[test]
    fn many_batches_keep_order_and_stop_all_lanes_on_invalid_input() {
        let mut text = String::new();
        for n in 0..400_000 {
            use std::fmt::Write;
            writeln!(text, "90\r\n{n}\r").unwrap();
        }
        text.push_str("0\r\nEOF\r\n");
        let control = ReadControl::new();
        let parsed = parse_parts(text.as_bytes(), 3, &control).unwrap();
        assert_eq!(parsed, craft_dxf::parse(text.as_bytes()).unwrap());
        // A lane failing while its neighbours still have batches to send must
        // release their rendezvous, and the serial parser must get the error.
        text.replace_range(0..2, "xx");
        assert!(parse_parts(text.as_bytes(), 3, &control).is_none());
        control.cancel();
        assert_eq!(parse_parts(text.as_bytes(), 3, &control), Some(Vec::new()));
    }

    #[test]
    fn compressed_rendition_is_exact_bounded_and_cancellable() {
        let mut bytes = vec![42; CHUNK * 2 + 9];
        bytes[CHUNK - 1] = 1;
        bytes[CHUNK] = 2;
        bytes[CHUNK * 2] = 3;
        let ctrl = ReadControl::new();
        let cached = Rendition::pack(&bytes, MAX_CACHE, &ctrl).unwrap();
        assert_eq!(cached.unpack(&ctrl).unwrap().as_ref(), bytes);
        assert!(Rendition::pack(&bytes, cached.size() - 1, &ctrl).is_none());
        ctrl.cancel();
        assert!(cached.unpack(&ctrl).is_none());
        assert!(Rendition::pack(&bytes, MAX_CACHE, &ctrl).is_none());
    }

    #[test]
    fn reopening_reparses_the_bridge_and_respects_cancellation() {
        crate::dwg_worker::allow_in_process();
        let d = crate::read(b"0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n10\n21\n10\n0\nENDSEC\n0\nEOF\n", "a.dxf").unwrap();
        let bytes = crate::write(&d, "a.dwg").unwrap();
        let ctrl = ReadControl::new();
        let mut first = read_desktop(&bytes, "a.dwg", &ctrl).unwrap();
        // Metadata and length alone are not sufficient for cache reuse.
        let mut changed = bytes.clone();
        changed[6..].fill(0);
        assert!(read_desktop(&changed, "a.dwg", &ReadControl::new()).is_err());
        let count = first.entity_count();
        assert!(count > 0);
        first.model = Default::default();
        let again = read_desktop(&bytes, "a.dwg", &ctrl).unwrap();
        assert_eq!(again.entity_count(), count);
        assert_eq!(again.read_notes, first.read_notes);
        ctrl.cancel();
        assert!(matches!(read_desktop(&bytes, "a.dwg", &ctrl), Err(IoError::Cancelled)));
    }
}
