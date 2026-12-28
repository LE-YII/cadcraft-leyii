//! QSAVE, SAVEAS and document.bytes. Validate the destination before encoding,
//! and commit the new identity and saved state only after delivery succeeds.
#[cfg(target_arch = "wasm32")]
use super::deliver;
use super::loss::{drawing_version, lost_writing, own_version, report_notes, report_saved};
use super::{IoHooks, SaveAs, Version, base64_encode, checked_copy, file_name, io, is_drawing_file, is_dxf_file, write_as, write_noted};
#[cfg(not(target_arch = "wasm32"))]
use super::{MAX_DRAWING_BYTES, backup};
use crate::cmd::{bad, plotstyle_folder, str_param};
use crate::{Result, Session};
use cadcraft_doc::Drawing;
use serde_json::{Value, json};
use std::sync::Arc;

/// The versions a drawing can be saved in, for messages ("2000, 2004, …, 2018").
fn version_list() -> String {
    Version::ALL.iter().map(|v| v.year()).collect::<Vec<_>>().join(", ")
}

/// The `version` and `binary` parameters of a save: a version is a year (2018 or "2018"), "R2018"
/// or an `$ACADVER` code ("AC1032").
pub(in crate::cmd) fn save_options(cmd: &str, p: &Value) -> Result<SaveAs> {
    let version = match p.get("version") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            let name: String = text.chars().take(40).collect();
            Some(Version::parse(&text).ok_or_else(|| bad(cmd, format!("unknown version `{name}` (use {})", version_list())))?)
        }
    };
    let binary = match p.get("binary") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`binary` must be true or false")),
    };
    let portable_fonts = match p.get("portableFonts") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`portableFonts` must be true or false")),
    };
    Ok(SaveAs { version, binary, portable_fonts })
}

/// The drawing written to `path` with `opts`: an image, or a drawing file with no option set,
/// through [`super::IoHooks::write`] (with an image's notes, [`write_noted`]); a drawing file at a
/// chosen version or as binary DXF through the [`write_as`] hook.
fn write_bytes(d: &Drawing, cmd: &str, path: &str, opts: &SaveAs) -> Result<(Vec<u8>, Vec<String>)> {
    let hooks = io().ok_or_else(|| bad(cmd, "file formats are not available in this build"))?;
    if opts.binary && !is_dxf_file(path) {
        return Err(bad(cmd, "binary applies to DXF files only"));
    }
    let copy = (opts.portable_fonts && is_drawing_file(path)).then(|| Drawing { portable_fonts: true, ..d.clone() });
    let d = copy.as_ref().unwrap_or(d);
    encode_output(hooks, d, cmd, path, opts)
}

/// SAVE and EXPORT select different drawing snapshots, but use the same encoder.
/// `path` selects the format and may be a synthetic name for an in-memory export.
pub(in crate::cmd) fn encode_output(hooks: &IoHooks, d: &Drawing, cmd: &str, path: &str, opts: &SaveAs) -> Result<(Vec<u8>, Vec<String>)> {
    // An image has no version: `write_as` would write the same bytes without the notes.
    let r = if !is_drawing_file(path) || (opts.version.is_none() && !opts.binary) {
        write_noted(hooks, d, path, Default::default())
    } else {
        let w = write_as().ok_or_else(|| {
            let action = if cmd == "export" { "exporting" } else { "saving" };
            bad(cmd, format!("{action} at a chosen version or as binary DXF is not available in this build"))
        })?;
        w(d, path, opts).map(|bytes| (bytes, super::hooks::drawing_support_note(d, path).into_iter().collect()))
    };
    r.map_err(|e| bad(cmd, e))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SaveMode {
    Normal,
    Overwrite,
    CheckedDwgCopy,
}

/// `overwrite`: save over the drawing's own file although another program changed it.
fn save_mode(cmd: &str, p: &Value) -> Result<SaveMode> {
    let overwrite = match p.get("overwrite") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        _ => return Err(bad(cmd, "`overwrite` must be true or false")),
    };
    if cmd == "saveas" {
        match p.get("checkedDwgCopy") {
            None | Some(Value::Null | Value::Bool(false)) => (),
            Some(Value::Bool(true)) if overwrite => return Err(bad(cmd, "checkedDwgCopy cannot overwrite an existing file")),
            Some(Value::Bool(true)) => return Ok(SaveMode::CheckedDwgCopy),
            _ => return Err(bad(cmd, "`checkedDwgCopy` must be true or false")),
        }
    }
    Ok(if overwrite { SaveMode::Overwrite } else { SaveMode::Normal })
}

/// Whether `a` and `b` name the same file: the same text, or the same file once resolved
/// (`./plan.dxf` and `plan.dxf`, a relative and an absolute path, a link).
#[cfg(not(target_arch = "wasm32"))]
fn same_file(a: &str, b: &str) -> bool {
    std::path::Path::new(a) == std::path::Path::new(b)
        || (crate::file_access::check_read(a).is_ok() && matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b))
}

/// Also used by preflight. Never resolve a destination outside the write roots.
pub(super) fn same_drawing_path(own: &str, path: &str) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        own == path || (crate::file_access::check_write(path).is_ok() && same_file(own, path))
    }
    #[cfg(target_arch = "wasm32")]
    {
        own == path
    }
}

/// A read-only tab stays read-only even after the other writer closes. Check the
/// destination, not the output format: an export can have an arbitrary file name.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::cmd) fn check_output(s: &Session, cmd: &str, path: &str) -> Result<()> {
    crate::file_access::check_write(path).map_err(|e| bad(cmd, e))?;
    if let Some(st) = s.try_state().filter(|st| st.read_only())
        && let Some(original) = &st.path
        && same_file(original, path)
    {
        return Err(bad(cmd, "Drawing is read-only; use SAVEAS with a different file name."));
    }
    Ok(())
}

/// Native drawing, template, plot and export outputs other than a save with a lease.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::cmd) fn write_output(s: &Session, cmd: &str, path: &str, bytes: &[u8]) -> Result<()> {
    check_output(s, cmd, path)?;
    crate::atomic_write::write_atomic_making_folders(std::path::Path::new(path), bytes).map_err(|e| bad(cmd, format!("{path}: {e}")))
}

/// What saving the active drawing to `path` would replace, before anything is written: whether the
/// drawing's own file still holds what was opened or last saved here. [`OnDisk::Same`] when there is
/// nothing to compare: another file, a file that is gone, not a drawing file, or a target the
/// automation roots refuse (the save refuses it first, [`check_disk`]). The drawing's own path is
/// resolved only where it may be read. A user's save asks with this; [`check_disk`] refuses with it.
///
/// [`OnDisk::Same`]: crate::disk_stamp::OnDisk::Same
pub fn on_disk(s: &Session, path: &str) -> crate::disk_stamp::OnDisk {
    use crate::disk_stamp::OnDisk;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Ok(st) = s.state() else { return OnDisk::Same };
        let Some(stamp) = st.disk else { return OnDisk::Same };
        if !is_drawing_file(path) || crate::file_access::check_write(path).is_err() {
            return OnDisk::Same;
        }
        let own = st.path.as_deref().filter(|own| same_file(own, path));
        if own.is_none() {
            return OnDisk::Same;
        }
        crate::disk_stamp::compare(std::path::Path::new(path), stamp, MAX_DRAWING_BYTES)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (s, path);
        OnDisk::Same
    }
}

/// Refuse to save over the drawing's own file when it no longer holds what was opened or last
/// saved here (another program or person wrote it, and a save would silently replace their work),
/// or when it can't be read to tell ([`on_disk`]).
///
/// The file is compared only where the save may go: with automation roots in force
/// ([`crate::file_access`]), a target outside the write root is refused first, as the write
/// itself would be.
fn check_disk(s: &Session, cmd: &str, path: &str, overwrite: bool) -> Result<()> {
    if overwrite || !is_drawing_file(path) || s.state()?.disk.is_none() {
        return Ok(());
    }
    #[cfg(not(target_arch = "wasm32"))]
    crate::file_access::check_write(path).map_err(|e| bad(cmd, e))?;
    let keep = "Nothing was saved. Save under another name (saveas), or reopen the file to see what it holds; \
                `overwrite: true` replaces it anyway.";
    match on_disk(s, path) {
        crate::disk_stamp::OnDisk::Same => Ok(()),
        crate::disk_stamp::OnDisk::Changed => {
            Err(bad(cmd, format!("{path} changed on disk after it was opened: another program or person saved it. {keep}")))
        }
        crate::disk_stamp::OnDisk::Unchecked(e) => {
            Err(bad(cmd, format!("{path} may have changed on disk after it was opened: it could not be read to check ({e}). {keep}")))
        }
    }
}

/// Save to `path` with `opts`. A drawing file then keeps the version and binary choice: the
/// version goes into the drawing's `$ACADVER`, so later saves (QSAVE) write it again. Also an
/// image's notes ([`write_noted`]).
fn save_as(
    s: &mut Session,
    cmd: &str,
    path: &str,
    opts: &SaveAs,
    mode: SaveMode,
    lost: &mut std::collections::BTreeMap<String, usize>,
    converted: bool,
) -> Result<(usize, Vec<String>)> {
    let checked = mode == SaveMode::CheckedDwgCopy;
    if s.doc()?.refedit.is_some() {
        return Err(bad(cmd, "A block reference is being edited in place: finish with REFCLOSE (Save or Discard) before saving."));
    }
    #[cfg(not(target_arch = "wasm32"))]
    check_output(s, cmd, path)?;
    if checked {
        checked_copy::check_target(path, opts)?;
        #[cfg(not(target_arch = "wasm32"))]
        if s.state()?.path.as_deref().is_some_and(|own| same_file(own, path)) {
            return Err(bad(cmd, "choose a new path for the checked DWG copy"));
        }
    }
    #[cfg(windows)]
    let protected = is_drawing_file(path) && (s.protect_drawings || !matches!(s.state()?.access, crate::drawlock::Access::Unmanaged));
    #[cfg(windows)]
    let own = protected && s.state()?.path.as_deref().is_some_and(|p| same_file(p, path));
    check_disk(s, cmd, path, mode == SaveMode::Overwrite)?;
    refresh_output(s, path)?;
    // Save the host drawing even in the Block Editor. Images show the active view.
    let snapshot = output_snapshot(s, path)?;
    // Ctrl+S with a version preference is a SAVEAS to the current path. An
    // overwrite override only acknowledges an external edit, not data loss.
    let dwg = cadcraft_doc::Format::from_path(path) == Some(cadcraft_doc::Format::Dwg);
    if dwg
        && opts.version.unwrap_or_else(|| own_version(&snapshot, path)) == Version::R2000
        && (cmd == "save" || s.state()?.path.as_deref().is_some_and(|own| same_drawing_path(own, path)))
        && super::dwg2000::requires_newer_version(&snapshot)
    {
        return Err(bad(cmd, super::dwg2000::UNSUPPORTED));
    }
    let (bytes, notes) = if converted {
        let encode = super::services::dwg_copy().ok_or_else(|| bad(cmd, "DWG conversion is not available"))?;
        let portable = opts.portable_fonts.then(|| Drawing { portable_fonts: true, ..(*snapshot).clone() });
        let (bytes, omitted, notes, links_changed) = encode(portable.as_ref().unwrap_or(&snapshot), Version::R2007).map_err(|e| bad(cmd, e))?;
        for kind in ["ACAD_PROXY_ENTITY", "ACAD_PROXY_OBJECT"] {
            lost.remove(kind);
        }
        lost.extend(omitted);
        if (links_changed || lost.keys().any(|k| cadcraft_doc::foreign::protected_dwg_loss(k)))
            && s.state()?.path.as_deref().is_some_and(|p| same_drawing_path(p, path))
        {
            return Err(bad(cmd, "DWG: conversion would discard protected data; use SAVEAS with a different file name"));
        }
        (bytes, notes)
    } else {
        write_bytes(&snapshot, cmd, path, opts)?
    };
    if dwg
        && let Some(version) = opts.version.or(converted.then_some(Version::R2007))
        && !bytes.starts_with(version.code().as_bytes())
    {
        return Err(bad(cmd, "the DWG writer did not return the requested version"));
    }
    if checked {
        checked_copy::verify(&snapshot, path, &bytes, opts)?;
    }
    // A native merge may involve multiple isolated reads. Check again before
    // delivery, not only before starting that work. Explicit overwrite keeps
    // its normal semantics; no external file ever becomes the merge base.
    if !snapshot.foreign.dwg_source.is_empty() {
        check_disk(s, cmd, path, mode == SaveMode::Overwrite)?;
    }
    #[cfg(windows)]
    let n = if protected {
        use crate::drawlock::Access;
        let mut lease = if own && s.state()?.access.writable() {
            std::mem::replace(&mut s.state_mut()?.access, Access::ReadOnly)
        } else {
            match Access::acquire(std::path::Path::new(path)) {
                Ok(access) => access,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Access::Unmanaged,
                Err(e) => return Err(bad(cmd, format!("{path}: {e}"))),
            }
        };
        let result = commit_save(s, path, &bytes, snapshot, |p, b| store(p, b, checked, Some(&mut lease)));
        if own || result.is_ok() {
            s.state_mut()?.access = lease;
            if s.state()?.read_only() {
                s.echo("Could not renew the drawing lock. This tab is now read-only; use SAVEAS.");
            }
        }
        result?
    } else {
        commit_save(s, path, &bytes, snapshot, |p, b| store(p, b, checked, None))?
    };
    #[cfg(target_arch = "wasm32")]
    let delivery = super::Delivery::of_save(cmd, s.state()?.path.as_deref(), path);
    #[cfg(target_arch = "wasm32")]
    let n = commit_save(s, path, &bytes, snapshot, |p, b| store(p, b, checked, delivery))?;
    #[cfg(not(any(windows, target_arch = "wasm32")))]
    let n = commit_save(s, path, &bytes, snapshot, |p, b| store(p, b, checked))?;
    if is_drawing_file(path) {
        let st = s.state_mut()?;
        st.binary_dxf = opts.binary;
        if let Some(v) = opts.version
            && st.drawing().header.get("ACADVER").and_then(cadcraft_doc::HVal::as_str) != Some(v.code())
        {
            Arc::make_mut(st.drawing_arc_mut()).header.set_str("ACADVER", v.code());
            st.saved = st.drawing().clone();
        }
    }
    Ok((n, notes))
}

/// Put saved bytes where the user gets them: natively the file at `path`; on the web, which has
/// no file system, a browser download named after `path` via [`super::deliver`].
///
/// Natively the file is replaced atomically ([`crate::atomic_write`]: a fresh temporary file
/// beside it, renamed over it), so a crash leaves either the old file or the new one, never a
/// truncated one. Saving over a drawing first keeps the previous file as `<name>.bak` (ISAVEBAK,
/// #540).
fn store(
    path: &str,
    bytes: &[u8],
    checked: bool,
    #[cfg(target_arch = "wasm32")] delivery: super::Delivery,
    #[cfg(windows)] lease: Option<&mut crate::drawlock::Access>,
) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_write(path).map_err(|e| bad("save", e))?;
        if checked {
            let target = std::path::Path::new(path);
            checked_copy::publish(target, bytes)?;
            #[cfg(windows)]
            if let Some(lease) = lease {
                *lease = crate::drawlock::Access::acquire(target).unwrap_or(crate::drawlock::Access::ReadOnly);
            }
            return Ok(());
        }
        // A file in a folder still to be made has nothing to back up.
        if is_drawing_file(path) && crate::autosave::isavebak() && crate::atomic_write::missing_folder(std::path::Path::new(path)).is_none() {
            backup(std::path::Path::new(path))
                .map_err(|e| bad("save", format!("{path}: the backup copy could not be written ({e}); nothing was saved")))?;
        }
        // Exclusively create a fresh temporary file and rename it over `path`, so a planted
        // `<path>.cadcraft-tmp` symlink cannot redirect the write onto another file (CWE-59).
        #[cfg(windows)]
        if let Some(lease) = lease {
            return crate::atomic_write::write_making_folders_with(std::path::Path::new(path), bytes, |tmp, dest| lease.replace(tmp, dest))
                .map_err(|e| bad("save", format!("{path}: {e}")));
        }
        crate::atomic_write::write_atomic_making_folders(std::path::Path::new(path), bytes).map_err(|e| bad("save", format!("{path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    {
        if checked {
            return Err(bad("saveas", "checked DWG copies require the desktop app"));
        }
        let name = file_name(path);
        let deliver = deliver().ok_or_else(|| bad("save", "saving files is not available in this build; use document.bytes"))?;
        deliver(&name, "application/octet-stream", bytes, delivery).map_err(|e| bad("save", format!("{name}: {e}")))
    }
}

/// Store the bytes, then mark the drawing saved under `path`. If storing fails the drawing keeps
/// its unsaved changes, file name and title. On the web a started download counts as saved: the
/// browser owns the file from there (we can't see whether the user keeps it), and the name stays so
/// a later QSAVE downloads the drawing again under it. An image or PDF export (SVG, PNG, PDF) only
/// stores the file: the drawing keeps its name, title and unsaved changes, so closing still asks.
fn commit_save(s: &mut Session, path: &str, bytes: &[u8], snapshot: Arc<Drawing>, store: impl FnOnce(&str, &[u8]) -> Result<()>) -> Result<usize> {
    s.state()?;
    store(path, bytes)?;
    if !is_drawing_file(path) {
        return Ok(bytes.len());
    }
    let st = s.state_mut()?;
    // The opening view is file metadata, not an edit or a new undo step. Only
    // persist the folder tables actually embedded in the saved drawing.
    if st.drawing().plot_style_tables != snapshot.plot_style_tables {
        Arc::make_mut(st.drawing_arc_mut()).plot_style_tables.clone_from(&snapshot.plot_style_tables);
    }
    st.saved = st.drawing().clone();
    st.path = Some(path.to_string());
    st.title = file_name(path);
    st.disk = Some(crate::disk_stamp::DiskStamp::of(bytes));
    // A BEgin group still open when the drawing is saved ends there.
    st.end_undo_group();
    Ok(bytes.len())
}

/// The save result; on the web it also names the file the browser downloaded.
fn saved(path: &str, bytes: usize) -> Value {
    let mut r = json!({ "path": path, "bytes": bytes });
    if cfg!(target_arch = "wasm32") {
        r["download"] = json!(file_name(path));
    }
    r
}

pub(super) fn run_qsave(s: &mut Session, p: &Value) -> Result<Value> {
    refuse_background("qsave", p)?;
    let path = match str_param(p, "path") {
        Some(p) => p.to_string(),
        None => s.state()?.path.clone().ok_or_else(|| bad("qsave", "drawing has no file name yet; use saveas {path}"))?,
    };
    save_reporting(s, &path, None, save_mode("qsave", p)?)
}

pub(super) fn run_saveas(s: &mut Session, p: &Value) -> Result<Value> {
    refuse_background("saveas", p)?;
    let opts = save_options("saveas", p)?;
    let path = str_param(p, "path").ok_or_else(|| bad("saveas", "`path` is required"))?;
    save_reporting(s, path, Some(opts), save_mode("saveas", p)?)
}

pub(super) fn run_bytes(s: &mut Session, p: &Value) -> Result<Value> {
    refuse_background("document.bytes", p)?;
    let fmt = str_param(p, "format").unwrap_or("dxf");
    let opts = save_options("document.bytes", p)?;
    let path = format!("drawing.{fmt}");
    refresh_output(s, &path)?;
    let drawing = output_snapshot(s, &path)?;
    let version = opts.version.unwrap_or_else(|| own_version(&drawing, &path));
    let lost = lost_writing(&drawing, &path, version);
    let (bytes, notes) = write_bytes(&drawing, "document.bytes", &path, &opts)?;
    let mut r = json!({ "data": base64_encode(&bytes), "bytes": bytes.len() });
    report_notes(s, &mut r, notes);
    report_saved(s, &mut r, &path, version, &lost);
    Ok(r)
}

/// The folder a write to `path` has to create, asked before writing so it can be reported after.
/// The web has no folders.
pub(in crate::cmd) fn new_folder(path: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_write(path).ok()?;
        crate::atomic_write::missing_folder(std::path::Path::new(path)).map(|f| f.display().to_string())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        None
    }
}

/// Say on the command line that the file went into a folder that didn't exist, so a mistyped path
/// is noticed, and name the folder in the result's `createdFolder`.
pub(in crate::cmd) fn report_new_folder(s: &mut Session, r: &mut Value, folder: Option<String>) {
    let Some(folder) = folder else { return };
    s.echo(format!("Created the folder {folder}, which did not exist. Check the path if you did not mean to."));
    if let Some(o) = r.as_object_mut() {
        o.insert("createdFolder".into(), json!(folder));
    }
}

/// QSAVE inherits the encoding of the open drawing. SAVEAS has explicit options
/// (even when all default) and reports the chosen format in its response.
fn save_reporting(s: &mut Session, path: &str, requested: Option<SaveAs>, mode: SaveMode) -> Result<Value> {
    let checked = mode == SaveMode::CheckedDwgCopy;
    let st = s.state()?;
    // A pre-2000 DWG has no matching writer. An automatic conversion must never
    // replace its source, even if the user accepted an unrelated loss warning.
    if st.disk.is_some_and(|stamp| stamp.pre_2000_dwg) && st.path.as_deref().is_some_and(|own| same_drawing_path(own, path)) {
        let cmd = if requested.is_some() { "saveas" } else { "save" };
        return Err(bad(cmd, "DWG: the original version predates DWG 2000; use SAVEAS with a different file name"));
    }
    let default = own_version(st.drawing(), path);
    let (cmd, opts) = match requested {
        Some(opts) => ("saveas", opts),
        None => {
            let inherited = drawing_version(s, path);
            // Keep the ordinary writer (including its notes) unless the actual
            // disk format differs from the default, notably for AC1015.
            let version = (inherited != default).then_some(inherited);
            ("save", SaveAs { version, binary: st.binary_dxf && is_dxf_file(path), ..SaveAs::default() })
        }
    };
    let version = opts.version.unwrap_or(default);
    let (mut lost, converted) = super::loss::save_plan(st, path, version, !checked && !opts.binary);
    // A preference change or an external-change override is not permission to
    // discard a plug-in record. A separate conversion must leave the source intact.
    if cadcraft_doc::Format::from_path(path) == Some(cadcraft_doc::Format::Dwg)
        && !converted
        && lost.keys().any(|k| cadcraft_doc::foreign::protected_dwg_loss(k))
        && st.path.as_deref().is_some_and(|own| same_drawing_path(own, path))
    {
        return Err(bad(
            cmd,
            "DWG: the selected version would discard proxy objects, visual styles or table style dependencies; use SAVEAS with a different file name",
        ));
    }
    if checked && (!lost.is_empty() || !super::dwg_notes(st.drawing()).is_empty()) {
        return Err(bad(cmd, "the requested DWG version would still omit or truncate data; no copy was saved"));
    }
    let folder = new_folder(path);
    let (n, notes) = save_as(s, cmd, path, &opts, mode, &mut lost, converted)?;
    let mut r = saved(path, n);
    if checked {
        r["checkedDwgCopy"] = json!(true);
    }
    report_notes(s, &mut r, notes);
    if requested.is_some() && is_drawing_file(path) {
        r["version"] = json!(version.year());
        r["binary"] = json!(opts.binary);
        r["portableFonts"] = json!(opts.portable_fonts);
    }
    report_new_folder(s, &mut r, folder);
    report_saved(s, &mut r, path, version, &lost);
    if is_drawing_file(path) {
        report_fonts(s, &mut r);
    }
    Ok(r)
}

/// Name the text styles whose font in the saved file AutoCAD on Windows doesn't have: in the
/// result, and at the command line when the list changed since the last save. Styles from an xref
/// (`XREF|name`) aren't saved: AutoCAD takes them from the xref.
fn report_fonts(s: &mut Session, r: &mut Value) {
    use cadcraft_fonts::windows::{missing_on_windows, windows_font, written_font};
    let portable = r.get("portableFonts").and_then(Value::as_bool).unwrap_or(false);
    let Some(d) = s.try_state().map(|st| st.drawing()) else { return };
    let fonts: Vec<(String, String)> = d
        .text_styles
        .iter()
        .filter(|t| !t.name.contains('|') && missing_on_windows(written_font(&t.font, portable)))
        .map(|t| (t.name.clone(), t.font.clone()))
        .collect();
    let list = fonts.iter().map(|(style, font)| format!("{style} ({font})")).collect::<Vec<_>>().join(", ");
    let changed = s.try_state_mut().map(|st| std::mem::replace(&mut st.fonts_noted, list.clone()) != list).unwrap_or(true);
    if fonts.is_empty() {
        return;
    }
    if changed {
        let hint = if fonts.iter().any(|(_, font)| windows_font(font).is_some()) {
            " SAVEAS with portableFonts writes Windows fonts for those that have one."
        } else {
            ""
        };
        s.echo(format!("Fonts AutoCAD on Windows doesn't have: {list}.{hint}"));
    }
    if let Some(o) = r.as_object_mut() {
        o.insert("nonPortableFonts".into(), json!(fonts.iter().map(|(style, font)| json!({ "style": style, "font": font })).collect::<Vec<_>>()));
    }
}

fn refuse_background(cmd: &str, p: &Value) -> Result<()> {
    match p.get("background") {
        None | Some(Value::Null) => Ok(()),
        Some(_) => Err(bad(cmd, "`background` is not a save option; use EXPORT to write an SVG with a background")),
    }
}

fn refresh_output(s: &mut Session, path: &str) -> Result<()> {
    if !is_drawing_file(path) {
        return update_room_labels(s);
    }
    let notes = crate::cmd::blocks::roomtag::refresh(s.state_mut()?.drawing_arc_mut()).notes();
    notes.into_iter().for_each(|n| s.echo(n));
    Ok(())
}

pub(crate) fn update_room_labels(s: &mut Session) -> Result<()> {
    let notes = crate::cmd::blocks::roomtag::refresh(&mut s.state_mut()?.doc).notes();
    notes.into_iter().for_each(|n| s.echo(n));
    Ok(())
}

fn output_snapshot(s: &Session, path: &str) -> Result<Arc<Drawing>> {
    if !is_drawing_file(path) {
        return Ok(s.state()?.shown_drawing());
    }
    let st = s.state()?;
    let drawing = st.drawing();
    // Neither source revisions nor standalone native frames encode extra DXF view
    // variables. In particular OPEN's automatic fit must not turn a native QSAVE
    // into a compatibility conversion. Leave an existing stored view untouched.
    let native = !drawing.foreign.dwg_source.is_empty()
        || (drawing.foreign.version.is_none()
            && drawing.header.saved_view().is_none()
            && st.path.as_deref().is_some_and(|p| is_drawing_file(p) && !is_dxf_file(p)));
    let file = if !is_dxf_file(path) && native { drawing.clone() } else { drawing_to_save(s)? };
    Ok(plotstyle_folder::save_snapshot(&file))
}

pub fn drawing_to_save(s: &Session) -> Result<std::sync::Arc<Drawing>> {
    let mut d = s.state()?.drawing().clone();
    let stored = d.header.saved_view();
    if let Some(v) = s.opening_view().filter(crate::view::usable_view)
        && stored != Some((v.center, v.height))
        && (stored.is_some() || !crate::view::is_start_view(&v))
    {
        std::sync::Arc::make_mut(&mut d).header.set_saved_view(v.center, v.height);
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    #[test]
    fn failed_store_keeps_unsaved_changes_and_delivered_save_clears_them() {
        let mut s = Session::new();
        s.cmdline("circle 4,4 1").unwrap();
        let st = s.state().unwrap();
        let title = st.title.clone();
        assert!(st.is_dirty() && st.path.is_none());

        // The file route is unavailable or fails (the web without a download): no success, still dirty.
        let snapshot = st.drawing().clone();
        let failed = commit_save(&mut s, "a/Owned.dxf", b"0\nEOF\n", snapshot.clone(), |_, _| Err(bad("save", "no download")));
        assert!(failed.is_err());
        let st = s.state().unwrap();
        assert!(st.is_dirty(), "a save that delivered nothing must keep the unsaved state");
        assert_eq!((st.path.as_deref(), st.title.as_str()), (None, title.as_str()));

        // The file route took the bytes (written, or a download started): saved under that name.
        let mut got = None;
        let n = commit_save(&mut s, "a/Owned.dxf", b"0\nEOF\n", snapshot, |p, b| {
            got = Some((p.to_string(), b.len()));
            Ok(())
        })
        .unwrap();
        assert_eq!((n, got), (6, Some(("a/Owned.dxf".to_string(), 6))));
        let st = s.state().unwrap();
        assert!(!st.is_dirty());
        assert_eq!((st.path.as_deref(), st.title.as_str()), (Some("a/Owned.dxf"), "Owned.dxf"));
        assert_eq!(saved("a/Owned.dxf", n)["bytes"], 6);
    }
}
