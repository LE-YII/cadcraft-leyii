//! Native, per-drawing preservation outside DXF. This private worker format is
//! never persisted in the drawing. Lengths are little-endian byte counts; text
//! is UTF-8. No path is opened or resolved here.
use acadrust::classes::DxfClass;
use acadrust::document::{FileDependency, SummaryInfo};
use acadrust::{CadDocument, DwgReader, Handle, ReadStats};
use std::collections::HashSet;
use std::io::Cursor;

mod classes;
mod opaque;

pub(super) const MAX_BYTES: usize = 8 << 20;
// The pinned reader stops at 256 pairs without reporting whether more follow.
const PROPERTY_LIMIT: usize = 256;
const MAX_FILES: usize = 4096;
const CLASS_ERROR: &str = "DWG: could not preserve application class metadata";
const PREVIEW_ONLY: &[u8] = b"unverified-plugin-entity";
const PLUGIN_ERROR: &str = "DWG: could not verify plug-in entity data beyond its preview; DWG output is blocked";
const BLOCKED: &[u8] = b"incomplete";
const INCOMPLETE: &str = "DWG: native document or application records could not be preserved completely; DWG output is blocked";
const INVALID: &str = "DWG: invalid native document records";

/// Still allow viewing if the native snapshot isn't safe to save. Never
/// silently turn an incomplete snapshot into an empty, writable document.
pub(super) fn capture(doc: &CadDocument, stats: &ReadStats, dxf: &[u8], native: bool, notes: &mut Vec<String>) -> Vec<u8> {
    // Do not trust successful DXF generation: an unknown entity may have
    // degraded to just its preview. Keep viewing available, never allow a
    // worker error or incomplete scan to be interpreted as a clean snapshot.
    if !matches!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| opaque::complete(doc, dxf))), Ok(true)) {
        notes.push(PLUGIN_ERROR.into());
        return PREVIEW_ONLY.to_vec();
    }
    if !stats.diagnostics.iter().any(|d| d.code == "file-dependencies-decode-failed")
        && let Some(bytes) = pack(doc)
    {
        if !native {
            return bytes;
        }
        if stats.skipped_source_records == 0 {
            // The host already owns the original bytes; don't echo them across the pipe.
            return super::delta::NATIVE.to_vec();
        }
    }
    notes.push(INCOMPLETE.into());
    BLOCKED.to_vec()
}

fn text(out: &mut Vec<u8>, s: &str) -> Option<()> {
    if out.len().checked_add(4)?.checked_add(s.len())? > MAX_BYTES {
        return None;
    }
    out.extend(u32::try_from(s.len()).ok()?.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    Some(())
}

pub(super) fn pack(doc: &CadDocument) -> Option<Vec<u8>> {
    let s = &doc.summary_info;
    let classes = classes::captured(doc)?;
    let slots = if doc.version.version_code() == 1021 { super::legacy_check::null_slots(doc)? } else { Vec::new() };
    if doc.file_dependencies.is_empty() && *s == SummaryInfo::default() && classes.is_empty() && slots.is_empty() {
        return Some(Vec::new());
    }
    if s.custom_properties.len() >= PROPERTY_LIMIT || doc.file_dependencies.len() > MAX_FILES {
        return None;
    }
    let mut out = b"D2".to_vec();
    out.extend(doc.version.version_code().to_le_bytes());
    for value in [&s.title, &s.subject, &s.author, &s.keywords, &s.comments, &s.last_saved_by, &s.revision_number, &s.hyperlink_base] {
        text(&mut out, value)?;
    }
    out.extend(u32::try_from(s.custom_properties.len()).ok()?.to_le_bytes());
    for (key, value) in &s.custom_properties {
        text(&mut out, key)?;
        text(&mut out, value)?;
    }
    out.extend(u32::try_from(doc.file_dependencies.len()).ok()?.to_le_bytes());
    for file in &doc.file_dependencies {
        for value in [&file.feature, &file.file_name, &file.found_path] {
            text(&mut out, value)?;
        }
        for value in [&file.fingerprint_guid, &file.version_guid] {
            if let Some(s) = value {
                text(&mut out, s)?;
            } else {
                out.extend(u32::MAX.to_le_bytes());
            }
        }
        for n in [file.timestamp, file.file_size, u32::from(file.affects_graphics), file.reference_count] {
            out.extend(n.to_le_bytes());
        }
    }
    classes::write(&mut out, &classes)?;
    if !slots.is_empty() {
        if out.len().checked_add(slots.as_flattened().len())? > MAX_BYTES { return None; }
        out[1] = b'3';
        out.extend_from_slice(slots.as_flattened());
    }
    (out.len() <= MAX_BYTES).then_some(out)
}

struct Input<'a>(&'a [u8]);
impl Input<'_> {
    fn number(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.0.split_off(..4)?.try_into().ok()?))
    }
    fn optional(&mut self) -> Option<Option<String>> {
        let n = self.number()?;
        if n == u32::MAX {
            return Some(None);
        }
        let bytes = self.0.split_off(..usize::try_from(n).ok()?)?;
        Some(Some(std::str::from_utf8(bytes).ok()?.to_owned()))
    }
    fn text(&mut self) -> Option<String> {
        self.optional()?
    }
}

struct Snapshot<'a> {
    slots: &'a [u8],
    summary: SummaryInfo,
    files: Vec<FileDependency>,
    classes: Vec<DxfClass>,
}

fn unpack(bytes: &[u8]) -> Option<Snapshot<'_>> {
    let extended = bytes.starts_with(b"D3");
    let mut input = Input(bytes.strip_prefix(if extended { b"D3" } else { b"D2" })?);
    let source = u16::from_le_bytes(input.0.split_off(..2)?.try_into().ok()?);
    if !matches!(source, 1018 | 1021 | 1024 | 1027 | 1032) {
        return None;
    }
    let mut summary = SummaryInfo {
        title: input.text()?,
        subject: input.text()?,
        author: input.text()?,
        keywords: input.text()?,
        comments: input.text()?,
        last_saved_by: input.text()?,
        revision_number: input.text()?,
        hyperlink_base: input.text()?,
        custom_properties: Vec::new(),
    };
    let pairs = usize::try_from(input.number()?).ok()?;
    if pairs >= PROPERTY_LIMIT {
        return None;
    }
    for _ in 0..pairs {
        summary.custom_properties.push((input.text()?, input.text()?));
    }
    let count = usize::try_from(input.number()?).ok()?;
    if count > MAX_FILES {
        return None;
    }
    let mut files = Vec::new();
    for _ in 0..count {
        files.push(FileDependency {
            feature: input.text()?,
            file_name: input.text()?,
            found_path: input.text()?,
            fingerprint_guid: input.optional()?,
            version_guid: input.optional()?,
            timestamp: input.number()?,
            file_size: input.number()?,
            affects_graphics: match input.number()? {
                0 => false,
                1 => true,
                _ => return None,
            },
            reference_count: input.number()?,
        });
    }
    let classes = classes::read(&mut input)?;
    if extended != !input.0.is_empty() || input.0.len() % 17 != 0 || (extended && source != 1021) { return None; }
    Some(Snapshot { slots: input.0, summary, files, classes })
}

pub(super) fn restore(doc: &mut CadDocument, records: &[u8]) -> Result<(Vec<DxfClass>, bool), String> {
    if records.is_empty() {
        return Ok((Vec::new(), false));
    }
    if records == PREVIEW_ONLY {
        return Err(PLUGIN_ERROR.into());
    }
    if records == BLOCKED {
        return Err(INCOMPLETE.into());
    }
    if records.len() > MAX_BYTES {
        return Err(INVALID.into());
    }
    let snapshot = unpack(records).ok_or(INVALID)?;
    if doc.version.version_code() < 1018 && !snapshot.classes.is_empty() {
        return Err(CLASS_ERROR.into());
    }
    if doc.version.version_code() < 1018 {
        return Err("DWG: this version cannot retain document properties or file dependencies; use DWG 2004 or later".into());
    }
    doc.summary_info = snapshot.summary;
    doc.file_dependencies = snapshot.files;
    classes::restore(doc, &snapshot.classes)?;
    let known_nulls = !snapshot.slots.is_empty() && doc.version.version_code() == 1021;
    if known_nulls && super::legacy_check::null_slots(doc).ok_or(INVALID)?.as_flattened() != snapshot.slots {
        return Err("DWG: proxy null references differ from the original drawing".into());
    }
    Ok((snapshot.classes, known_nulls))
}

/// One strict readback for both the native records and any legacy checks.
pub(super) fn verify(
    doc: &CadDocument,
    bytes: &[u8],
    legacy: Option<&HashSet<Handle>>,
    check_records: bool,
    classes: &[DxfClass],
    compatible: bool,
    known_nulls: bool,
) -> Result<bool, String> {
    if bytes.len() > super::Limits::DEFAULT.max_dwg_bytes {
        return Err("DWG: candidate exceeds readback limit".into());
    }
    let result = DwgReader::from_stream(Cursor::new(bytes)).read_with_stats().map_err(|e| format!("DWG: candidate readback: {e}"))?;
    let saved = &result.document;
    if !result.stats.record_stream_read || result.stats.skipped_source_records != 0 || doc.version != saved.version {
        return Err("DWG: incomplete candidate readback".into());
    }
    if check_records && (doc.summary_info != saved.summary_info || doc.file_dependencies != saved.file_dependencies) {
        return Err("DWG: document properties or file dependencies changed on readback".into());
    }
    classes::verify(saved, classes, true)?;
    if let Some(styles) = legacy {
        return super::legacy_check::verify_copy(doc, saved, styles, compatible, known_nulls);
    }
    Ok(false)
}
