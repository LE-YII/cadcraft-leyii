//! EXPORT encodes the current view of the drawing without committing a save.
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
    let (bytes, notes) = file::encode_output(hooks, s.doc()?, "export", &output_name, &opts)?;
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
