//! The pinned DWG reader interprets pre-2007 STYLE typeface bytes as UTF-8,
//! then removes the original ACAD EED. Only revisit affected style records,
//! inside the worker, using the same section limits and handle map as the reader.
use acadrust::io::dwg::dwg_stream_readers::{
    handle_reader::read_handles,
    object_reader::{DwgObjectReader, common::OBJ_STYLE},
};
use acadrust::io::dxf::code_page::{decode_legacy_escapes_in, dwg_code_page_index, encode_legacy_string, encoding_from_dwg_code_page};
use acadrust::{CadDocument, DwgReadOptions, DwgReader, DxfVersion};
use std::io::Cursor;

fn face(data: &[u8], fallback: u16) -> Option<String> {
    let [0, n, a, b, rest @ ..] = data else { return None };
    let raw = rest.get(..usize::from(*n))?;
    let page = match (*a, *b) {
        (0, 0) => fallback,
        (0, p) | (p, 0) => u16::from(p),
        _ => return None,
    };
    if !matches!(page, 1..=42 | 44) {
        return None;
    }
    let encoding = encoding_from_dwg_code_page(page);
    let (text, errors) = encoding.decode_without_bom_handling(raw);
    if errors || encoding.encode(&text).0.as_ref() != raw {
        return None;
    }
    Some(decode_legacy_escapes_in(&text, encoding))
}

pub(super) fn restore(bytes: &[u8], doc: &mut CadDocument) -> Option<()> {
    if doc.version >= DxfVersion::AC1021 || !doc.text_styles.iter().any(|s| s.true_type_font.contains('\u{fffd}')) {
        return Some(());
    }
    let app = doc.app_ids.get("ACAD")?.handle.value();
    let mut reader = DwgReader::from_stream_with_options(Cursor::new(bytes), DwgReadOptions::failsafe());
    let info = reader.read_file_header().ok()?;
    let handles = read_handles(&reader.get_section_buffer("AcDb:Handles", &info).ok()?).ok()?;
    let data = reader.get_section_buffer("AcDb:AcDbObjects", &info).ok()?;
    let objects = DwgObjectReader::new(data, doc.version, handles).ok()?;
    let mut complete = true;
    for style in doc.text_styles.iter_mut().filter(|s| s.true_type_font.contains('\u{fffd}')) {
        let read = || {
            let handle = style.handle.value();
            let offset = usize::try_from(objects.offset_for(handle)?.checked_sub(info.objects_base_offset)?).ok()?;
            let (kind, mut record) = objects.read_record_at(offset).ok()?;
            if kind != OBJ_STYLE {
                return None;
            }
            let common = objects.read_common_data(&mut record, kind);
            if common.handle != handle {
                return None;
            }
            let (_, raw) = common.eed_raw.iter().find(|(h, _)| *h == app)?;
            face(raw, info.code_page)
        };
        if let Some(name) = read() {
            style.true_type_font = name;
        } else {
            complete = false;
        }
    }
    complete.then_some(())
}

// The specialized STYLE writer puts UTF-8 bytes through the legacy EED decoder.
// Route non-ASCII faces through the regular code-page-aware XDATA writer instead.
pub(super) fn prepare(doc: &mut CadDocument) -> Result<(), String> {
    use acadrust::xdata::{ExtendedDataRecord, XDataValue};
    if doc.version >= DxfVersion::AC1021 {
        return Ok(());
    }
    let encoding = encoding_from_dwg_code_page(dwg_code_page_index(&doc.header.code_page));
    let mut records = Vec::new();
    for style in doc.text_styles.iter_mut().filter(|s| !s.true_type_font.is_ascii()) {
        let name = style.true_type_font.trim();
        if name.len() > 1024 || encode_legacy_string(name, encoding).len() > 255 {
            return Err("DWG: legacy STYLE typeface exceeds 255 encoded bytes".into());
        }
        let mut record = ExtendedDataRecord::new("ACAD");
        record.add_value(XDataValue::String(name.into()));
        record.add_value(XDataValue::Integer32(style.true_type_font_flags));
        records.push((style.handle, record));
        style.true_type_font.clear();
    }
    for (handle, record) in records {
        doc.set_object_xdata_record(handle, record);
    }
    Ok(())
}
