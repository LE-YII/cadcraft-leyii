//! File menu: new, close, switching drawings. Open/save of DWG/DXF go through the io layer,
//! registered by the host (desktop/CLI) via [`install_services`]. On the web, where there is
//! no file system, saved files reach the user through the host's [`crate::cmd::file::set_deliver`].

#[cfg(not(target_arch = "wasm32"))]
pub mod archive;
mod backup;
mod checked_copy;
/// COMPARE (drawing comparison).
pub mod compare;
mod dwg2000;
mod hooks;
mod loss;
mod open;
pub(super) mod pdf;
mod pgp;
mod save;
mod script;
mod services;
mod template;

use super::{CommandSpec, always, bad, bool_or, ok};
use crate::{Result, Session};
use cadcraft_doc::Format;
use serde_json::{Value, json};

// Keep the public cmd::file surface stable for native, CLI and browser hosts.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use backup::backup;
pub use backup::{backup_path, completeness, looks_complete, looks_like_drawing, save_keeps_current};
pub use craft_dxf::Version;
pub use dwg2000::UNSUPPORTED as DWG_2000_UNSUPPORTED;
#[cfg(test)]
pub(super) use hooks::install_test_io;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use hooks::recovery_writer;
#[cfg(test)]
pub(crate) use hooks::without_entity_sub_record;
pub use hooks::{
    DeliverHook, Delivery, DwgCompatLost, DwgNotes, DxfCompatLost, EntityCodec, EntitySubRecord, ImageBackground, ImageHook, ImageOptions, IoHooks,
    NotedIo, ObjectRecords, PdfImportHook, PlotHook, ProxiesLost, RecoveryWrite, SaveAs, WriteAsHook, deliver, dwg_notes, entity_codec,
    entity_sub_record, image_decoder, io, object_records, set_deliver, set_dwg_compat_lost, set_dwg_notes, set_dxf_compat_lost, set_entity_codec,
    set_entity_sub_record, set_image_decoder, set_io, set_noted_io, set_object_records, set_pdf_import, set_proxies_lost, set_recovery_write,
    set_write_as, write_as,
};
pub(crate) use hooks::{plot_noted, write_noted};
pub use loss::left_out_message;
pub(super) use loss::report_loss;
pub use loss::{
    DWG_NATIVE_RECORDS, drawing_version, drops_unknown, dxf_lost, loss_on_save, loss_on_save_as, not_saved, not_saved_as, not_saved_message,
};
pub(crate) use loss::{lost_message, lost_writing, own_version, report_dwg_notes, report_lost, report_notes};
pub use open::keeps_file;
pub(super) use open::load_referenced;
pub(crate) use open::opened_on_a_view;
#[cfg(windows)]
pub use open::read_desktop;
pub use open::{ControlledRead, OPEN_CANCELLED, ReadFile, finish_open, read_file, read_file_with, set_controlled_read};
pub(super) use open::{DrawingSource, open_access};
pub(crate) use save::update_room_labels;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use save::{check_output, write_output};
pub use save::{drawing_to_save, on_disk};
pub(super) use save::{new_folder, report_new_folder, save_options};
pub use services::{FileServices, install_services};

/// The rules the Command Aliases dialog checks before it sends an alias to ALIASEDIT.
pub use pgp::{
    MAX_ALIAS_PROFILE_BYTES, MAX_ALIASES, alias_name, alias_profile, command_id, layer_aliases, restore_aliases, user_alias_command,
    user_aliases_starting_with,
};
pub(crate) use pgp::{greek_alias, specs as alias_specs, user_alias};
pub use template::clean_template;

/// Largest drawing accepted from a local path, matching the per-file xref limit. A path naming an
/// endless device must be rejected before it exhausts memory (CWE-400), so native opens read
/// through [`crate::capped_read`] rather than buffering to EOF.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_DRAWING_BYTES: usize = 512 << 20;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("new", "New Drawing...", run_new)
            .menu(&["File", "New Drawing..."])
            .key("Cmd+N")
            .alias(&["qnew"])
            .params("{metric?: bool (default MEASUREINIT), template?: path to a .dwt/.dxf template (\".\" for none; default QNEWTEMPLATE)}")
            .enabled(always)
            .noundo(),
        CommandSpec::new("open", "Open...", open::run_open)
            .menu(&["File", "Open..."])
            .key("Cmd+O")
            .params("{path} | {data: base64, name} → {index, entities?, warnings: what reading left out, view_refused: too large to fit in a view}")
            .enabled(always)
            .noundo(),
        CommandSpec::new("whohas", "Who Has", open::run_whohas)
            .params("{path?: a drawing file (default: the current drawing's)} → {path, holder: {user, host, instance, opened} | null}")
            .enabled(always)
            .noundo(),
        CommandSpec::new("close", "Close", run_close).menu(&["File", "Close"]).key("Cmd+W").params("{index?}").noundo(),
        CommandSpec::new("closeall", "Close All", run_closeall).menu(&["File", "Close All"]).enabled(always).noundo(),
        CommandSpec::new("qsave", "Save", save::run_qsave).menu(&["File", "Save"]).key("Cmd+S").alias(&["save"]).params("{path?, overwrite?: bool}").noundo(),
        CommandSpec::new("saveas", "Save As...", save::run_saveas)
            .menu(&["File", "Save As..."])
            .key("Cmd+Shift+S")
            .params(
                "{path, version?: 2000|2004|2007|2010|2013|2018, binary?: bool, portableFonts?: bool (Windows fonts for Linux ones, in this file), overwrite?: bool, checkedDwgCopy?: bool (new DWG 2013/2018 file only; verify proxy payloads and visual style names/types before writing)}",
            )
            .noundo(),
        #[cfg(not(target_arch = "wasm32"))]
        CommandSpec::new("archive", "Archive...", archive::run)
            .menu(&["File", "Archive..."])
            .params(
                "{path?: new ZIP file; omit to preview, organized?: true, shx?: true, systemFonts?: false, plotStyles?: true, \
                 dataLinks?: approved paths from availableDataLinks, files?: expected source paths, snapshot?: preview content stamps}",
            )
            .noundo(),
        CommandSpec::new("document.switch", "Switch Drawing", run_switch).params("{index}").enabled(always).noundo(),
        CommandSpec::new("document.next", "Next Drawing", |s, _| run_cycle(s, true))
            .menu(&["Window", "Next Drawing"])
            .key(if cfg!(target_os = "macos") { "Ctrl+Tab" } else { "Cmd+Tab" })
            .params("{} → {index}: the open drawing after this one, the first after the last")
            .enabled(always)
            .noundo(),
        CommandSpec::new("document.prev", "Previous Drawing", |s, _| run_cycle(s, false))
            .menu(&["Window", "Previous Drawing"])
            .key(if cfg!(target_os = "macos") { "Ctrl+Shift+Tab" } else { "Cmd+Shift+Tab" })
            .params("{} → {index}: the open drawing before this one, the last before the first")
            .enabled(always)
            .noundo(),
        CommandSpec::new("document.bytes", "Drawing as bytes", save::run_bytes)
            .params("{format?: dxf, version?: 2000…2018, binary?: bool, portableFonts?: bool} → {data: base64, warnings?: what an image draws short of the drawing}")
            .noundo(),
        CommandSpec::new("script", "Run Script...", script::run_script)
            .menu(&["Tools", "Run Script..."])
            .alias(&["scr"])
            .params("{path: script (.scr) file} | {text: the lines to run} | {data: base64} → {lines}")
            .noundo()
            .interactive(|_| Ok(Box::new(script::ScriptM))),
    ]
}

fn run_new(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(r) = template::run_new(s, p)? {
        return Ok(r);
    }
    let metric = s.settings.measureinit;
    let i = s.new_drawing(bool_or(p, "metric", metric));
    Ok(json!({ "index": i, "title": s.docs.get(i).map(|d| d.title.clone()) }))
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
}

pub(super) fn extension(path: &str) -> String {
    std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// No file system on the web: hand the bytes to the host's delivery hook (a browser download)
/// named after `path`, like SAVE and TABLEEXPORT do. EXPORT and PLOT (PUBLISH, EXPORTPDF) use it.
#[cfg(any(test, target_arch = "wasm32"))]
pub(super) fn deliver_file(cmd: &str, path: &str, bytes: &[u8], hook: Option<DeliverHook>) -> Result<()> {
    let name = file_name(path);
    let mime = match extension(&name).as_str() {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    };
    let deliver = hook.ok_or_else(|| bad(cmd, "files can't be written in this build; omit `path` to get the file as base64 `data`"))?;
    deliver(&name, mime, bytes, Delivery::Export).map_err(|e| bad(cmd, format!("{name}: {e}")))
}

/// `close [index]`: cancel the running command, remove the drawing (default: active), keep the active index valid, and bump the document epoch; an unknown index is an error.
fn run_close(s: &mut Session, p: &Value) -> Result<Value> {
    let i = p.get("index").and_then(Value::as_u64).map(|i| i as usize).unwrap_or(s.active);
    if i >= s.docs.len() {
        return Err(bad("close", "no such drawing"));
    }
    s.cancel();
    s.docs.remove(i);
    s.lisp_forget_closed();
    // A drawing in the Block Editor keeps the drawing outside it too, to go back to.
    crate::spatial::forget_closed(s.docs.iter().flat_map(|doc| [&*doc.doc, &**doc.drawing()]));
    if i < s.active {
        // An earlier drawing went away: the active one shifted down by one.
        s.active -= 1;
    }
    if s.active >= s.docs.len() {
        s.active = s.docs.len().saturating_sub(1);
    }
    s.bump_doc_epoch();
    ok()
}

/// `closeall`: cancel the running command, remove every drawing, reset the active index to 0 and bump the document epoch.
fn run_closeall(s: &mut Session, _p: &Value) -> Result<Value> {
    s.cancel();
    s.docs.clear();
    s.lisp_forget_closed();
    crate::spatial::forget_closed([]);
    s.active = 0;
    s.bump_doc_epoch();
    ok()
}

/// `document.switch index`: require the index, cancel the running command, activate that drawing and bump the epoch even if it was already active (screenshot identity).
fn run_switch(s: &mut Session, p: &Value) -> Result<Value> {
    let i = p.get("index").and_then(Value::as_u64).ok_or_else(|| bad("document.switch", "`index` is required"))? as usize;
    if i >= s.docs.len() {
        return Err(bad("document.switch", "no such drawing"));
    }
    s.cancel();
    s.active = i;
    // Bump even when `i` is already active. This is intentionally conservative: the command
    // cancels the active command, and a screenshot client can only see observed state, not
    // whether the switch was a no-op. Rejecting an outstanding capture is safer than returning
    // an image whose queueing identity the client cannot distinguish from a real switch.
    s.bump_doc_epoch();
    ok()
}

/// `document.next` and `document.prev`: switch to the neighbouring open drawing, wrapping round at either end. With one drawing open nothing changes.
fn run_cycle(s: &mut Session, forward: bool) -> Result<Value> {
    let count = s.docs.len();
    if count < 2 {
        return Ok(json!({ "index": s.active }));
    }
    let i = if forward { (s.active + 1) % count } else { (s.active + count - 1) % count };
    run_switch(s, &json!({ "index": i }))?;
    Ok(json!({ "index": i }))
}

/// Whether `path` is saved as a drawing (DXF, DWG) rather than exported as an image.
fn is_drawing_file(path: impl AsRef<std::path::Path>) -> bool {
    Format::from_path(path).is_some_and(Format::is_drawing)
}

/// Whether `path` is a DXF file.
fn is_dxf_file(path: impl AsRef<std::path::Path>) -> bool {
    Format::from_path(path) == Some(Format::Dxf)
}

/// Encode bytes with the standard padded Base64 alphabet.
pub fn base64_encode(data: &[u8]) -> String {
    craft_mime::base64::STANDARD.encode(data)
}

/// Decode the legacy file/control Base64 form, retaining its permissive alphabet and padding.
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    craft_mime::base64_compat::decode(s).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    fn active_title(s: &Session) -> String {
        s.state().unwrap().title.clone()
    }

    #[test]
    fn closing_earlier_inactive_drawing_keeps_active_drawing() {
        let mut s = Session::new();
        s.execute("new", &json!({})).unwrap();
        s.execute("new", &json!({})).unwrap();
        s.execute("document.switch", &json!({"index": 1})).unwrap();
        assert_eq!(active_title(&s), "Drawing2");
        s.execute("close", &json!({"index": 0})).unwrap();
        assert_eq!(active_title(&s), "Drawing2");
        assert_eq!(s.docs.len(), 2);
    }

    #[test]
    fn closing_later_inactive_drawing_keeps_active_drawing() {
        let mut s = Session::new();
        s.execute("new", &json!({})).unwrap();
        s.execute("new", &json!({})).unwrap();
        s.execute("document.switch", &json!({"index": 1})).unwrap();
        s.execute("close", &json!({"index": 2})).unwrap();
        assert_eq!(active_title(&s), "Drawing2");
    }

    #[test]
    fn next_and_previous_drawing_wrap_round_and_end_the_running_command() {
        let mut s = Session::new();
        s.execute("new", &json!({})).unwrap();
        s.execute("new", &json!({})).unwrap();
        assert_eq!((s.docs.len(), s.active), (3, 2));
        assert_eq!(s.execute("document.next", &json!({})).unwrap()["index"], 0, "after the last comes the first");
        assert_eq!(s.active, 0);
        assert_eq!(s.execute("document.prev", &json!({})).unwrap()["index"], 2, "before the first comes the last");
        s.execute("document.prev", &json!({})).unwrap();
        assert_eq!(s.active, 1);
        s.cmdline("line").unwrap();
        assert!(s.running.is_some());
        s.execute("document.next", &json!({})).unwrap();
        assert!(s.running.is_none(), "a command left running belongs to the drawing it started in");
        assert_eq!(s.active, 2);
    }

    #[test]
    fn next_drawing_with_one_drawing_open_changes_nothing() {
        let mut s = Session::new();
        assert_eq!(s.docs.len(), 1);
        assert_eq!(s.execute("document.next", &json!({})).unwrap()["index"], 0);
        assert_eq!(s.execute("document.prev", &json!({})).unwrap()["index"], 0);
        assert_eq!(s.docs.len(), 1);
    }
}
