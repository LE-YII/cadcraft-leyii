use super::args::Background;
use super::args::ConvertArgs;
use super::error::Result;
use super::output::{Streams, empty_model_layouts_message, export_framed, export_window, read_note_messages, skipped_message, undrawn_message};
use super::{open, unicode};
use cadcraft_engine::Session;

pub(crate) fn convert(a: &ConvertArgs, io: &mut Streams) -> Result {
    let i = unicode(&a.input)?;
    let framing = a.framing.framing();
    let mut s = Session::empty();
    open(&mut s, &a.input)?;
    let d = s.doc()?;
    for m in read_note_messages(d, i).into_iter().chain(skipped_message(d, i)) {
        io.errln(format_args!("{m}"));
    }
    if let Some(version) = a.compatible_dwg {
        if !a.output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dwg")) {
            return Err(super::CliError::Usage("--compatible-dwg requires a new .dwg output".into()));
        }
        let (bytes, omitted, report) = cadcraft_io::compatible_dwg(d, version)?;
        io.errln(format_args!(
            "Compatibility copy: {} proxy picture blocks (decoded graphics only); native merge skipped: {}.",
            report.picture_blocks, report.native_merge_skipped
        ));
        if let Some(reason) = report.proxy_fallback {
            io.errln(format_args!("WARNING: proxy conversion failed; using the standard DWG writer without picture substitution: {reason}"));
        }
        if report.dictionary_links_changed {
            io.errln(format_args!("WARNING: proxy dictionary links changed; plug-in dependencies may be incomplete."));
        }
        if report.proxies_without_picture > 0 {
            io.errln(format_args!("WARNING: {} proxies have no drawable picture; geometry may be missing.", report.proxies_without_picture));
        }
        if !omitted.is_empty() {
            io.errln(format_args!("WARNING: not written: {omitted:?}"));
        }
        cadcraft_engine::atomic_write::publish_new(&a.output, &bytes)?;
        return Ok(());
    }
    if cadcraft_io::is_image(&a.output) {
        let d = s.doc()?;
        if let Some(m) = undrawn_message(d, i) {
            io.errln(format_args!("{m}"));
        }
        if let Some(m) = empty_model_layouts_message(d, i) {
            io.errln(format_args!("{m}"));
        }
    }
    let window = export_window(&s, framing, None)?;
    let background = a.background.map(Background::svg).unwrap_or_default();
    export_framed(&s, &a.output, window, background, io)
}
