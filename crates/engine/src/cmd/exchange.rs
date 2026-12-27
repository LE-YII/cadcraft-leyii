//! Import drawings and PDF pages, export drawings and images, preview a plot,
//! and publish layouts or rows of frames. ATTACH delegates raster images to
//! IMAGEATTACH; other attachments, SHARE and 3DORBIT report their limits.
//!
//! Files go through the host's io hooks ([`super::file::io`]) like OPEN and SAVEAS, so the engine
//! stays I/O-agnostic; the JSON forms never open dialogs (the UI asks for files when these
//! commands come from a menu, the tool bar or the command line).

mod export;
pub(super) use super::file::pdf::units_per_mm;
pub(super) use import::cleared_note;
mod import;
mod preview;
mod publish;
#[cfg(test)]
mod tests;

pub use super::file::{PdfImportHook, set_pdf_import};
use super::{CommandSpec, file::extension, str_param};
use crate::EngineError;
pub use export::EXPORT_FORMATS;
use export::run_export;
use import::{run_import, run_pdfimport};
use preview::run_preview;
use publish::{run_pdfbook, run_publish};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("import", "Import...", run_import)
            .menu(&["File", "Import..."])
            .alias(&["imp"])
            .params("{path | data: base64, name?: \"x.dwg\"} (DXF or DWG; PDF pages can be imported too), at?: [x,y] (default 0,0), scale?: (default 1) → {imported, handles, layers, styles, blocks, zoomed: whether the view moved to the imported objects, which it does only when none of their boxes is in view}"),
        CommandSpec::new("pdfimport", "Import PDF...", run_pdfimport)
            .menu(&["File", "Import PDF..."])
            .alias(&["pdfi"])
            .params("{path | data: base64, name?: \"x.pdf\", page?: 1.. (default 1), password?, at?: [x,y] (default 0,0), scale?: (default 1), text?: true, fills?: true, lineweights?: true} → {imported, handles, layers, pages, page, warnings?, zoomed}: vector paths, fills and supported text become editable objects; raster images and other unsupported content are reported. A scanned PDF has no editable vector content"),
        CommandSpec::new("export", "Export...", run_export)
            .menu(&["File", "Export..."])
            .alias(&["exp"])
            .params("{path? (else returns base64 `data`), format?: dxf|dwg|svg|png|pdf (default: the path's extension), version?: 2000|2004|2007|2010|2013|2018 (DXF and DWG; default: the drawing's own), binary?: false (DXF only), background?: white|transparent (SVG only; page background only, opaque entities such as WIPEOUT still paint as before; default white), trueSize?: false (SVG only; width and height in mm at the drawing's own size, no margin, only layers that plot, for laser cutters and other CAM; the units come from INSUNITS, and a unitless drawing counts as mm)} → {format, bytes, version? (DXF and DWG), path? | data, warnings?: what an image draws short of the drawing}")
            .noundo(),
        CommandSpec::new("preview", "Plot Preview", run_preview)
            .menu(&["File", "Plot Preview"])
            .alias(&["pre"])
            .params("{layout?: current|\"Model\", paper?, landscape?, fit?, scale?, center?: bool, offset?: [x,y] mm (a layout's saved window or extents), lineweights?, plotTransparency?, width?: pixels (default 1200)} → {data: base64 PNG, width, height, layout, paper}")
            .noundo(),
        CommandSpec::new("publish", "Batch Publish...", run_publish)
            .menu(&["File", "Batch Publish..."])
            .params("{path?: \"NAME.pdf\", layouts?: [name | \"Model\"] (default: non-empty \"Model\" then paper layouts in tab order), singlePdf?: bool (default false), strict?: bool (default false; true: when an xref is missing from a sheet, fail before anything is written)} → singlePdf false: writes NAME-<sheet>.pdf per sheet or returns base64 `data` in each `sheets` entry ({sheets, message}); singlePdf true: one combined multi-page PDF ({path? | data, pages, bytes} as exportpdf). Both add missingXrefs: [{name, path (null for a nested xref), status: Not Found|Unresolved|Not loaded, sheets: [name]}], also said in `warnings`; an xref unloaded with -XREF is not listed")
            .noundo(),
        CommandSpec::new("pdfbook", "Sheet Books to PDF...", run_pdfbook)
            .menu(&["File", "Sheet Books to PDF..."])
            .alias(&["printpdf", "pdfb"])
            .params("{path?: \"DIR/NAME^NAME2.pdf\" (default: the drawing's file; a `^` splits the name into one book name per row of frames; else returns base64 `data` per book), names?: [book names], frameHeight?: mm (default 297), unit?: mm per drawing unit (default 1)} → {books: [{name, pages, bytes, path? | data}], skipped}: closed polylines of the frame height in model space are sheet frames; each row (same lower edge, bottom to top) is one PDF, its frames left to right one page each on the paper (any standard size — ISO, JIS, ANSI — either orientation) they match")
            .noundo(),
        CommandSpec::new("attach", "Attach", |s, p| match str_param(p, "path").map(extension) {
            Some(e) if super::image::is_image_ext(&e) => super::image::run_imageattach(s, p),
            _ => Err(EngineError::Other("ATTACH is not available yet for this file: only raster images (PNG, JPEG, BMP, TIFF; see IMAGEATTACH) can be attached, PDF/DWF/DGN underlays can't be shown yet".into())),
        })
        .params("{path: image file, …} as IMAGEATTACH; other file types are not available yet"),
        CommandSpec::new("share", "Share", |_, _| {
            Err(EngineError::Other("SHARE is not available yet: there is no online service to share through; EXPORT or PUBLISH the drawing and send the file".into()))
        })
        .params("not available yet")
        .noundo(),
        CommandSpec::new("3dorbit", "Orbit", |_, _| Err(EngineError::Other("3DORBIT is not available yet: CADCraft draws in 2D (plan view) only".into())))
            .alias(&["3do", "orbit"])
            .params("not available yet")
            .noundo(),
    ]
}
