//! OPEN and WHOHAS. Decoding can run on a worker; installation, reporting and
//! resolving references always happen on the session thread.
#[cfg(not(target_arch = "wasm32"))]
use super::MAX_DRAWING_BYTES;
use super::{base64_decode, file_name, io, is_drawing_file};
use crate::cmd::{bad, blocks, image, str_param};
use crate::{Result, Session};
use cadcraft_doc::Drawing;
use cadcraft_doc::read_control::{ReadControl, ReadStage};
use serde_json::{Value, json};
use std::sync::OnceLock;

/// [`super::IoHooks::read`] that also takes the [`ReadControl`] of a read on another thread: the reader
/// reports its stages to it and stops, with an error, once it is cancelled (#3830).
pub type ControlledRead = fn(&[u8], &str, &ReadControl) -> std::result::Result<Drawing, String>;

static CONTROLLED_READ: OnceLock<ControlledRead> = OnceLock::new();

/// Install the [`ControlledRead`] (optional: without it [`read_file_with`] uses
/// [`super::IoHooks::read`], which can only be stopped before and after it runs). Only
/// [`read_file_with`] uses it; [`read_file`] and every other read keep [`super::IoHooks::read`].
pub fn set_controlled_read(f: ControlledRead) {
    let _ = CONTROLLED_READ.set(f);
}

/// The end of the message of a read stopped by its [`ReadControl`] ([`read_file_with`]).
pub const OPEN_CANCELLED: &str = "the open was cancelled";

/// A file read and decoded but not yet added to a [`Session`]. Reading is the slow part of OPEN and
/// needs no session, so a host can do it on a worker thread and hand the result to
/// [`finish_open`] on the thread that owns the session.
pub struct ReadFile {
    drawing: Drawing,
    name: String,
    source: DrawingSource,
    access: Option<cadcraft_doc::read_control::Pending<crate::drawlock::Access>>,
}

/// Carry the decoded source metadata together, including across a worker handoff.
/// The reservation stays cancellable until the host actually installs the drawing.
pub(in crate::cmd) struct DrawingSource {
    path: Option<String>,
    disk: Option<crate::disk_stamp::DiskStamp>,
    binary_dxf: bool,
}

impl DrawingSource {
    fn new(path: Option<String>, bytes: &[u8]) -> Self {
        let disk = path.as_ref().map(|_| crate::disk_stamp::DiskStamp::of(bytes));
        Self { path, disk, binary_dxf: craft_dxf::is_binary(bytes) }
    }

    pub(in crate::cmd) fn recovered(path: Option<String>, bytes: &[u8]) -> Self {
        let mut source = Self::new(path, bytes);
        // Unsaved recovery copies have no original encoding to preserve on QSAVE.
        source.binary_dxf &= source.path.is_some();
        source
    }

    pub(in crate::cmd) fn install(self, s: &mut Session, drawing: Drawing, title: &str, access: crate::drawlock::Access) -> Result<usize> {
        let i = s.open_drawing_unsaid(drawing, title, self.path);
        let st = s.state_mut()?;
        st.access = if self.disk.is_some() { access } else { crate::drawlock::Access::Unmanaged };
        st.disk = self.disk;
        st.binary_dxf = self.binary_dxf;
        Ok(i)
    }
}

impl ReadFile {
    /// Read-only access for host diagnostics on the open worker, before installation.
    pub fn drawing(&self) -> &Drawing {
        &self.drawing
    }

    /// Let the open worker check style fonts after the drawing directory was registered.
    pub fn text_styles(&self) -> impl Iterator<Item = &cadcraft_doc::TextStyle> {
        self.drawing.text_styles.iter()
    }
}

/// Desktop background open: ask before decoding a busy drawing, and keep the
/// reservation with the result until the UI installs it or cancels the job.
#[cfg(windows)]
pub fn read_desktop(
    path: &std::path::Path,
    control: &ReadControl,
    read_only: bool,
) -> std::result::Result<std::result::Result<ReadFile, String>, crate::drawlock::Conflict> {
    use crate::drawlock::Access;
    let access = if read_only {
        Access::ReadOnly
    } else if is_drawing_file(path) {
        Access::for_open(path)?
    } else {
        Access::Unmanaged
    };
    let Some(access) = control.hold(access) else {
        return Ok(Err(bad("open", format!("{}: {OPEN_CANCELLED}", path.display())).to_string()));
    };
    Ok(read_file_with(path, control).map(|mut f| {
        if f.source.path.is_some() {
            f.access = Some(access);
        }
        f
    }))
}

/// Read and decode `path` (the slow half of `OPEN {path}`). Needs no session; runs anywhere.
pub fn read_file(path: &std::path::Path) -> std::result::Result<ReadFile, String> {
    read_file_in(path, None)
}

/// [`read_file`], reporting its stages to `control` and stopping with an error ending in
/// [`OPEN_CANCELLED`] once `control` is cancelled. A read cancelled before its last check leaves
/// nothing behind: the folder searched for the drawing's fonts is added only after that check, so a
/// Cancel that comes later lets the read finish with the folder already added.
pub fn read_file_with(path: &std::path::Path, control: &ReadControl) -> std::result::Result<ReadFile, String> {
    read_file_in(path, Some(control))
}

/// [`read_file`] (`given` None: [`super::IoHooks::read`], as before #3830) or [`read_file_with`].
fn read_file_in(path: &std::path::Path, given: Option<&ReadControl>) -> std::result::Result<ReadFile, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let plain = ReadControl::default();
        let control = given.unwrap_or(&plain);
        let r = std::panic::catch_unwind(|| {
            let shown = path.display();
            // The session keeps paths as text; a name that isn't Unicode could never be saved back to.
            let Some(text_path) = path.to_str() else {
                return Err(bad("open", format!("{shown}: the file name is not valid Unicode, so CADCraft can't save back to it")));
            };
            crate::file_access::check_read(text_path).map_err(|e| bad("open", e))?;
            let cancelled = || bad("open", format!("{shown}: {OPEN_CANCELLED}"));
            let bytes = crate::capped_read::read_capped_with(path, MAX_DRAWING_BYTES, control).map_err(|e| {
                if control.cancelled() && e.kind() == std::io::ErrorKind::Interrupted { cancelled() } else { bad("open", format!("{shown}: {e}")) }
            })?;
            read_bytes_with(&bytes, text_path, Some(text_path.to_string()), given).map_err(|e| if control.cancelled() { cancelled() } else { e })
        });
        match r {
            Ok(r) => r.map_err(|e| e.to_string()),
            Err(_) => Err(bad("open", format!("{}: the file could not be read", path.display())).to_string()),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path, given);
        Err(bad("open", "paths are not available on the web; pass `data`").to_string())
    }
}

/// Add a [`read_file`] result to the session as the active drawing: the fast half of OPEN.
pub fn finish_open(s: &mut Session, mut f: ReadFile) -> Result<Value> {
    let access = match f.access.take() {
        Some(held) => held.take().ok_or_else(|| bad("open", OPEN_CANCELLED))?,
        None => open_access(s, f.source.path.as_deref()),
    };
    install_open(s, f, access, true)
}

/// Parse a drawing's bytes, and search its folder for fonts where the automation roots allow.
fn read_bytes(bytes: &[u8], name: &str, path: Option<String>) -> Result<ReadFile> {
    read_bytes_with(bytes, name, path, None)
}

/// [`read_bytes`] with a [`ReadControl`] (`given`), passed to the [`ControlledRead`] when one is
/// installed (which checks it before it starts) and checked after the format reader: a cancelled
/// read returns an error before the drawing's folder is added to the font search. Without a
/// control the format reader is [`super::IoHooks::read`], as before #3830.
fn read_bytes_with(bytes: &[u8], name: &str, path: Option<String>, given: Option<&ReadControl>) -> Result<ReadFile> {
    let plain = ReadControl::default();
    let control = given.unwrap_or(&plain);
    let drawing = match super::pdf::open_pdf(bytes) {
        Some(result) => result.map_err(|e| bad("open", e))?,
        None => match given.and(CONTROLLED_READ.get()) {
            Some(read) => read(bytes, name, control).map_err(|e| bad("open", e))?,
            None => {
                let hooks = io().ok_or_else(|| bad("open", "file formats are not available in this build"))?;
                (hooks.read)(bytes, name).map_err(|e| bad("open", e))?
            }
        },
    };
    if control.cancelled() {
        return Err(bad("open", OPEN_CANCELLED));
    }
    control.stage(ReadStage::Finishing);
    // A file that isn't a drawing (an imported SVG) gives the drawing no file name: QSAVE then
    // asks where to save instead of exporting over the original.
    let path = path.filter(|p| is_drawing_file(p) && !super::pdf::is_pdf(bytes));
    // The SHX fonts its text styles name are looked for beside the drawing too.
    if let Some(dir) = path.as_deref().and_then(|p| std::path::Path::new(p).parent()) {
        // A bare file name is in the current folder.
        let dir = if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir };
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        match crate::file_access::current() {
            None => cadcraft_fonts::shx::add_drawing_dir(&dir),
            // The folder holds no record of the roots, and a font's name there can be a link leading
            // out of them: the search asks the roots about each file before it opens one.
            Some(roots) => {
                let owner = format!("{:?}|{:?}", roots.read_roots(), roots.write_roots());
                let guard = std::sync::Arc::new(move |font: &std::path::Path| roots.check(font, crate::file_access::Access::Read).is_ok());
                cadcraft_fonts::shx::add_drawing_dir_guarded(&dir, &owner, guard);
            }
        }
    }
    Ok(ReadFile { drawing, name: name.to_string(), source: DrawingSource::new(path, bytes), access: None })
}

/// Synchronous OPEN and RECOVER never prompt. Reserve before reading, so the
/// bytes being decoded cannot change before the tab gets its reservation.
pub(in crate::cmd) fn open_access(s: &Session, path: Option<&str>) -> crate::drawlock::Access {
    #[cfg(windows)]
    if s.protect_drawings
        && let Some(path) = path
    {
        return crate::drawlock::Access::for_open(std::path::Path::new(path)).unwrap_or(crate::drawlock::Access::ReadOnly);
    }
    #[cfg(not(windows))]
    let _ = (s, path);
    crate::drawlock::Access::Unmanaged
}

/// All OPEN entry points resolve external resources exactly once, after source metadata
/// is installed. The byte form historically omits the entity count from its reply.
fn install_open(s: &mut Session, f: ReadFile, access: crate::drawlock::Access, include_entities: bool) -> Result<Value> {
    let notes = f.drawing.read_notes.clone();
    let i = f.source.install(s, f.drawing, &file_name(&f.name), access)?;
    if s.state()?.open_fit_refused {
        s.echo(crate::view::OPEN_TOO_LARGE);
    }
    for note in notes {
        s.echo(note);
    }
    blocks::xref::after_open(s, i);
    image::after_open(s, i);
    Ok(opened(s, i, include_entities))
}

/// OPEN's reply: the drawing's index and what reading it left out.
fn opened(s: &Session, i: usize, entities: bool) -> Value {
    let d = s.docs.get(i).map(|st| &st.doc);
    let mut warnings = d.map(|d| d.read_notes.clone()).unwrap_or_default();
    if s.docs.get(i).is_some_and(|st| st.read_only()) {
        warnings.push("Opened read-only; use SAVEAS to keep changes.".to_string());
    }
    // Opened on the view it was saved at: a viewer keeps it instead of fitting the extents.
    let saved_view = d.is_some_and(|d| crate::view::saved_view(d).is_some());
    // Too large to fit in a view (the command line said so): a viewer doesn't fit it again.
    let view_refused = s.docs.get(i).is_some_and(|st| st.open_fit_refused);
    if entities {
        json!({ "index": i, "entities": d.map(|d| d.entity_count()), "warnings": warnings, "saved_view": saved_view, "view_refused": view_refused })
    } else {
        json!({ "index": i, "warnings": warnings, "saved_view": saved_view, "view_refused": view_refused })
    }
}

/// Open a drawing from bounded regular-file bytes or base64 data and resolve its external references.
pub(super) fn run_open(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(_path) = str_param(p, "path") {
        #[cfg(not(target_arch = "wasm32"))]
        let path = _path;
        #[cfg(not(target_arch = "wasm32"))]
        {
            crate::file_access::check_read(path).map_err(|e| bad("open", e))?;
            let access = open_access(s, Some(path).filter(|p| is_drawing_file(p)));
            let bytes =
                crate::capped_read::read_capped(std::path::Path::new(path), MAX_DRAWING_BYTES).map_err(|e| bad("open", format!("{path}: {e}")))?;
            let f = read_bytes(&bytes, path, Some(path.to_string()))?;
            return install_open(s, f, access, true);
        }
        #[cfg(target_arch = "wasm32")]
        return Err(bad("open", "paths are not available on the web; pass `data`"));
    }
    let data = str_param(p, "data").ok_or_else(|| bad("open", "`path` or `data` (base64) is required"))?;
    let bytes = base64_decode(data).ok_or_else(|| bad("open", "invalid base64"))?;
    let name = str_param(p, "name").unwrap_or("Drawing.dxf");
    let f = read_bytes(&bytes, name, None)?;
    let access = open_access(s, f.source.path.as_deref());
    install_open(s, f, access, false)
}

/// WHOHAS: who has a drawing open, from its lock file ([`crate::drawlock`]): the current
/// drawing's, or the file `path`.
pub(super) fn run_whohas(s: &mut Session, p: &Value) -> Result<Value> {
    // Left out (or null): the current drawing's file; anything but text is an error, not the
    // current drawing asked about by mistake.
    let path = match p.get("path") {
        None | Some(Value::Null) => s.state()?.path.clone().ok_or_else(|| bad("whohas", "the drawing has no file yet; pass `path`"))?,
        Some(Value::String(path)) => path.clone(),
        Some(_) => return Err(bad("whohas", "`path` must be a file path")),
    };
    // The web has no lock files to look at: an error, not "nobody has it open".
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Err(bad("whohas", "drawing locks are not available on the web"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Under the automation roots, the lock beside a file outside them is not looked at.
        crate::file_access::check_read(&path).map_err(|e| bad("whohas", e))?;
        let holder = crate::drawlock::holder(std::path::Path::new(&path));
        let msg = match &holder {
            Some(h) => format!("{} is open by {}.", file_name(&path), h.describe()),
            None => format!("Nobody has {} open (no current lock).", file_name(&path)),
        };
        s.echo(msg);
        Ok(json!({ "path": path, "holder": holder }))
    }
}
