//! Desktop open optimizations. Keep the untrusted DWG decoder in its usual worker.
use crate::{Drawing, IoError, ReadControl, Result};
use craft_dxf::Tag;
use std::path::Path;
use std::sync::{Arc, Mutex};

// Cache only a successful conversion, not the mutable drawing, file access or
// external references. A new open still reads the file and checks every byte.
struct Bridge {
    source: Arc<[u8]>,
    dxf: Box<[u8]>,
    notes: Vec<String>,
    records: Arc<[u8]>,
}

static LAST: Mutex<Option<Arc<Bridge>>> = Mutex::new(None);
const MAX_BYTES: usize = 48 << 20;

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
    if let Some(hit) = cached.filter(|entry| entry.source.as_ref() == bytes) {
        let mut d = crate::read_bridge(&hit.dxf, control)?;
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
    let (d, bridge) = crate::read_source_with(bytes, Path::new(name), control)?;
    if let Some(dxf) = bridge
        && !control.cancelled()
        && d.read_notes.len() <= 256
        && d.read_notes.iter().all(|n| n.len() <= 4096)
        && bytes.len().saturating_add(dxf.len()).saturating_add(d.foreign.dwg_records.len()) <= MAX_BYTES
    {
        let entry = Arc::new(Bridge {
            source: if d.foreign.dwg_source.is_empty() { bytes.into() } else { d.foreign.dwg_source.clone() },
            dxf: dxf.into_boxed_slice(),
            notes: d.read_notes.clone(),
            records: d.foreign.dwg_records.clone(),
        });
        if let Ok(mut cached) = LAST.lock() {
            *cached = Some(entry);
        }
    }
    Ok(d)
}

/// Parallelize complete, regular code/value pairs after file-wide decoding. Noncanonical
/// input falls back to the full parser (including codepage detection, EOF and
/// line-numbered errors). Bound the extra working set and total tags up front.
pub(super) fn parse_large(bytes: &[u8], control: &ReadControl) -> Option<Vec<Tag>> {
    if !(3 << 20..=48 << 20).contains(&bytes.len()) || craft_dxf::is_binary(bytes) {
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
            if !matches!(code_page()?, b"GB2312" | b"ANSI_936" | b"GBK") {
                return None;
            }
            decoded = craft_dxf::decode_code_page(bytes, "GBK")?;
            &decoded
        }
    };
    // Count complete pairs before allocating. Never let a chunk strip a BOM
    // in the middle of a file. Blank code lines and early EOF produce fewer
    // tags than counted; in those cases retry with the ordinary parser.
    let mut parts = Vec::new();
    let mut start = 0;
    let mut lines = 0;
    let mut total = 0;
    let mut threshold = text.len() / jobs;
    for (i, &byte) in text.as_bytes().iter().enumerate() {
        if byte == b'\r' && text.as_bytes().get(i + 1) != Some(&b'\n') {
            return None;
        }
        let end = i + 1;
        if byte != b'\n' && end < text.len() {
            continue;
        }
        lines += 1;
        if lines % 2 == 0 && (end >= threshold || end == text.len()) {
            let part = text.get(start..end)?;
            if control.cancelled() {
                return Some(Vec::new());
            }
            if part.starts_with('\u{feff}') {
                return None;
            }
            parts.push((part, lines / 2));
            total += lines / 2;
            start = end;
            lines = 0;
            threshold = text.len() * (parts.len() + 1) / jobs;
        }
    }
    if lines != 0 || total > craft_dxf::max_tags().min(3_000_000) || parts.len() < 2 {
        return None;
    }
    let mut tags = Vec::new();
    tags.try_reserve_exact(total).ok()?;
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for (part, count) in parts {
            let worker = std::thread::Builder::new().spawn_scoped(scope, move || craft_dxf::parse_ascii(part)).ok()?;
            workers.push((worker, count));
        }
        for (worker, count) in workers {
            let mut chunk = worker.join().ok()?.ok()?;
            if control.cancelled() {
                return Some(Vec::new());
            }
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
    fn irregular_pairs_and_early_eof_stay_with_the_serial_parser() {
        assert!(parse_parts(b"9\n$DWGCODEPAGE\n3\nDOS864\n1\n50%\n0\nEOF\n", 2, &ReadControl::new()).is_none());
        for data in
            ["0\nEOF\n0\nTEXT\n", "0\nTEXT\n\n1\ntext\n", "0\rTEXT\r1\rtext\r", "0\nTEXT\n1\n", "0\nTEXT\nx\ninvalid\n", "0\nTEXT\n\u{feff}1\ntext\n"]
        {
            assert!(parse_parts(data.as_bytes(), 2, &ReadControl::new()).is_none(), "{data:?}");
        }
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
