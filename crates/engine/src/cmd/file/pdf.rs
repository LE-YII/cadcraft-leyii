//! PDF input for OPEN (metric first page) and IMPORT/PDFIMPORT (drawing units).
use super::hooks::pdf_reader;
use crate::cmd::bad;
use crate::{Result, Session};
use cadcraft_doc::Drawing;
use serde_json::{Value, json};

const MM_PER_POINT: f64 = 25.4 / 72.0;

pub(in crate::cmd) fn is_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
}

fn require_content(drawing: &Drawing, page: &str) -> std::result::Result<(), String> {
    if !drawing.model.is_empty() {
        return Ok(());
    }
    let mut message = format!("{page} has no editable vector content; scanned drawings need manual tracing");
    let notes = drawing.read_notes.join("; ");
    if !notes.is_empty() {
        message.push_str(". ");
        message.push_str(&notes);
    }
    Err(message)
}

/// Read a PDF's first page as a metric drawing when this host has installed a PDF reader.
pub(super) fn open_pdf(bytes: &[u8]) -> Option<std::result::Result<Drawing, String>> {
    if !is_pdf(bytes) {
        return None;
    }
    let read = pdf_reader()?;
    Some(read(bytes, &json!({ "unit": MM_PER_POINT })).and_then(|(drawing, _)| {
        require_content(&drawing, "PDF page 1")?;
        Ok(drawing)
    }))
}

pub(in crate::cmd) fn read_for_import(s: &Session, cmd: &str, p: &Value, bytes: &[u8]) -> Result<(Drawing, usize)> {
    let read = pdf_reader().ok_or_else(|| bad(cmd, "PDF import is not available in this build"))?;
    let unit = MM_PER_POINT * units_per_mm(s.doc()?);
    let mut options = serde_json::Map::new();
    options.insert("unit".into(), json!(unit));
    for key in ["page", "password", "text", "fills", "lineweights"] {
        if let Some(value) = p.get(key) {
            options.insert(key.into(), value.clone());
        }
    }
    let (source, pages) = read(bytes, &Value::Object(options)).map_err(|e| bad(cmd, e))?;
    require_content(&source, "the selected PDF page").map_err(|e| bad(cmd, e))?;
    Ok((source, pages))
}

/// Convert millimetres to the current drawing's `$INSUNITS`.
pub(in crate::cmd) fn units_per_mm(d: &Drawing) -> f64 {
    match d.header.i64("INSUNITS", 4) {
        1 => 1.0 / 25.4,
        2 => 1.0 / 304.8,
        3 => 1.0 / 1_609_344.0,
        5 => 0.1,
        6 => 0.001,
        7 => 1e-6,
        8 => 39_370.078_74,
        9 => 39.370_078_74,
        10 => 1.0 / 914.4,
        11 => 1e7,
        12 => 1e6,
        13 => 1e3,
        14 => 0.01,
        15 => 1e-4,
        16 => 1e-5,
        17 => 1e-12,
        18 => 1.0 / 1.495_978_707e14,
        19 => 1.0 / 9.460_730_472_580_8e18,
        20 => std::f64::consts::PI / (648_000.0 * 1.495_978_707e14),
        // US survey units: a survey foot is 1200/3937 m.
        21 => 3937.0 / 1_200_000.0,
        22 => 3937.0 / 100_000.0,
        23 => 3937.0 / 3_600_000.0,
        24 => 3937.0 / 6_336_000_000.0,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::{Drawing, units_per_mm};

    #[test]
    fn survey_units_convert_like_their_international_counterparts() {
        let per_mm = |insunits: i64| {
            let mut d = Drawing::new_metric();
            d.header.set_i64("INSUNITS", insunits);
            units_per_mm(&d)
        };
        // Survey feet, inches, yards and miles beside feet, inches, yards and miles.
        for (survey, international) in [(21, 2), (22, 1), (23, 10), (24, 3)] {
            let ratio = per_mm(survey) / per_mm(international);
            // The survey unit is two parts per million longer.
            assert!(ratio < 1.0 && ratio > 1.0 - 1e-5, "INSUNITS {survey}: {ratio}");
        }
    }
}
