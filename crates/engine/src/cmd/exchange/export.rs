//! EXPORT encodes the current view of the drawing without committing a save.
use crate::cmd::file::{ImageBackground, ImageOptions};
use crate::cmd::{bad, file, str_param};
use crate::{Result, Session};
use serde_json::{Value, json};

/// Formats EXPORT writes (the io layer picks the writer from the extension).
pub const EXPORT_FORMATS: &[&str] = &["dxf", "dwg", "svg", "png", "pdf"];

pub(super) fn run_export(s: &mut Session, p: &Value) -> Result<Value> {
    let hooks = file::io().ok_or_else(|| bad("export", "file formats are not available in this build"))?;
    let path = str_param(p, "path");
    let format = match str_param(p, "format") {
        Some(f) => f.trim().trim_start_matches('.').to_ascii_lowercase(),
        None => path.map(file::extension).unwrap_or_default(),
    };
    if !EXPORT_FORMATS.contains(&format.as_str()) {
        return Err(bad("export", "`format` must be dxf, dwg, svg, png or pdf (or give a `path` with one of those extensions)"));
    }
    let output_name = format!("export.{format}");
    // DXF and DWG take SAVEAS's version and binary options; the drawing keeps its own version and
    // name (an export is not a save).
    let opts = file::save_options("export", p)?;
    let drawing_format = matches!(format.as_str(), "dxf" | "dwg");
    if opts.version.is_some() && !drawing_format {
        return Err(bad("export", "`version` applies to DXF and DWG files only"));
    }
    if opts.binary && format != "dxf" {
        return Err(bad("export", "`binary` applies to DXF files only"));
    }
    let asked_background = p.get("background").filter(|v| !v.is_null());
    let background = match asked_background {
        None => ImageBackground::White,
        Some(Value::String(s)) => ImageBackground::parse(s).ok_or_else(|| bad("export", "`background` must be white or transparent"))?,
        Some(_) => return Err(bad("export", "`background` must be white or transparent")),
    };
    if asked_background.is_some() && format != "svg" {
        return Err(bad("export", "`background` applies to SVG files only"));
    }
    let true_size = match p.get("trueSize").filter(|v| !v.is_null()) {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("export", "`trueSize` must be true or false"))?,
    };
    if true_size && format != "svg" {
        return Err(bad("export", "`trueSize` applies to SVG files only"));
    }
    file::update_room_labels(s)?;
    let d = s.state()?.shown_drawing();
    let image = ImageOptions { background, true_size: if true_size { Some(1.0 / file::pdf::units_per_mm(&d)) } else { None } };
    let (bytes, mut notes) = if opts.version.is_some() || opts.binary {
        let w = file::write_as().ok_or_else(|| bad("export", "exporting at a chosen version or as binary DXF is not available in this build"))?;
        (w(&d, &output_name, &opts).map_err(|e| bad("export", e))?, Vec::new())
    } else {
        file::write_noted(hooks, &d, &output_name, image).map_err(|e| bad("export", e))?
    };
    if true_size && d.header.i64("INSUNITS", 0) == 0 {
        notes.push("The drawing has no insertion unit, so one drawing unit was written as 1 mm. Set the unit with UNITS for another size.".into());
    }
    let folder = path.and_then(file::new_folder);
    let mut r = match path {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            file::write_output(s, "export", path, &bytes)?;
            #[cfg(target_arch = "wasm32")]
            file::deliver_file("export", path, &bytes, file::deliver())?;
            json!({ "path": path, "format": format, "bytes": bytes.len(), "message": format!("Exported to {path}") })
        }
        None => json!({ "data": file::base64_encode(&bytes), "format": format, "bytes": bytes.len() }),
    };
    if let (Some(v), Some(o)) = (opts.version, r.as_object_mut()) {
        o.insert("version".into(), json!(v.year()));
    }
    file::report_new_folder(s, &mut r, folder);
    file::report_loss(s, &mut r, &output_name, opts.version);
    file::report_notes(s, &mut r, notes);
    Ok(r)
}
