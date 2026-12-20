//! A native view can be complete for editing without accounting for every
//! byte of its container. Keep the original until the *save* proof succeeds.
use super::{CadDocument, Cursor, DwgReader, DxfVersion, Fallback, INVALID, MISMATCH, MODEL, Model, delta, encode, extract, parse};

pub const SOURCE: &[u8] = b"source-model-v1";
pub(super) const VIEW: &[u8] = b"source-view-v1";
const VERSION: &str = "DWG: source-backed editing requires the original DWG version";
pub const UNVERIFIED: &str = "DWG: cannot verify reconstruction of the original DWG; edited output is blocked";

pub(super) fn version(bytes: &[u8]) -> Option<DxfVersion> {
    if bytes.len() > delta::MAX_DELTA {
        return None;
    }
    match bytes.get(..6)? {
        b"AC1032" => Some(DxfVersion::AC1032),
        b"AC1027" => Some(DxfVersion::AC1027),
        b"AC1024" => Some(DxfVersion::AC1024),
        _ => None,
    }
}

pub(super) fn strict(bytes: &[u8]) -> Result<CadDocument, String> {
    let expected = version(bytes).ok_or(INVALID)?;
    let read = DwgReader::from_stream(Cursor::new(bytes)).read_with_stats().map_err(|_| MISMATCH)?;
    if !read.stats.record_stream_read
        || read.stats.skipped_source_records != 0
        || !read.stats.diagnostics.is_empty()
        || read.document.version != expected
    {
        return Err(MISMATCH.into());
    }
    Ok(read.document)
}

/// Compare the complete decoded database (including all tables, relationships,
/// layouts and unprojected entity properties), not just the projected model.
/// The more permissive result never grants a standalone CREATE on save.
pub(super) fn admit(doc: &CadDocument, model: &Model, source: &[u8]) -> Result<&'static [u8], Fallback> {
    let records = crate::records::pack(doc).ok_or(Fallback::Records)?;
    let standalone = !model.bare() && !super::sheets::needs_source(doc, model) && doc.version == DxfVersion::AC1032 && records.is_empty();
    let rebuilt = encode(model, (!standalone).then_some(doc)).map_err(|_| Fallback::Rebuild)?;
    if standalone && rebuilt == source {
        return Ok(MODEL);
    }
    let reference = strict(&rebuilt).map_err(|_| Fallback::Verify)?;
    (reference == *doc).then_some(if rebuilt == source { SOURCE } else { VIEW }).ok_or(Fallback::Mismatch)
}

pub fn revise(source: &[u8], code: &str, model: &Model) -> Result<Vec<u8>, String> {
    if version(source).is_none_or(|v| v.as_str() != code) {
        return Err(VERSION.into());
    }
    if !model.valid() {
        return Err(INVALID.into());
    }
    let bytes = crate::worker::revise(source, code, &delta::frame(model)?)?;
    if version(&bytes).is_none_or(|v| v.as_str() != code) {
        return Err(MISMATCH.into());
    }
    Ok(bytes)
}

pub(crate) fn update(source: &[u8], code: &str, frame: &[u8]) -> Result<Vec<u8>, String> {
    let edited = parse(frame)?;
    std::panic::catch_unwind(|| {
        let original = strict(source)?;
        if original.version.as_str() != code {
            return Err(VERSION.into());
        }
        let (before, route) = super::admission(&original, source).map_err(|_| UNVERIFIED)?;
        if route == MODEL
            || before.profile != edited.profile
            || ((before.bare() || before.profile.database()) && before.sheets.len() != edited.sheets.len())
        {
            return Err(UNVERIFIED.into());
        }
        if before == edited {
            return Ok(source.to_vec());
        }
        // Even data not exposed by the decoder (e.g. trailing sections) must
        // be accounted for before accepting an edit. No partial DXF retry.
        if route != SOURCE {
            return Err(UNVERIFIED.into());
        }
        if before.profile.database() {
            return super::database::revise(original, &before, &edited);
        }
        let bytes = encode(&edited, Some(&original))?;
        let saved = strict(&bytes)?;
        if saved.version != original.version
            || saved.summary_info != original.summary_info
            || saved.file_dependencies != original.file_dependencies
            || extract(&saved).as_ref() != Ok(&edited)
        {
            return Err(MISMATCH.into());
        }
        Ok(bytes)
    })
    .map_err(|_| MISMATCH)?
}
