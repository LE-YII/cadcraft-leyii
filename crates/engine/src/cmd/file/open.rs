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
    let path = path.filter(|p| keeps_file(p, bytes));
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
    // PROXYOBJECTSIMPORT: the custom objects of the file become their pictures as it opens, as ordinary
    // objects (1) or one block each (2).
    let how = match s.settings.proxy_objects_import {
        1 => Some(crate::cmd::modify::ProxyAs::Objects),
        2 => Some(crate::cmd::modify::ProxyAs::Blocks),
        _ => None,
    };
    // The model space the index build started by opening is measuring ([`Session::open_drawing`]).
    #[cfg(not(target_arch = "wasm32"))]
    let building = how.and_then(|_| s.docs.get(i)).map(|st| st.doc.model.clone());
    if let Some(how) = how
        && let Ok(n) = crate::cmd::modify::explode_proxies(s, how)
        && n > 0
    {
        let into = if how == crate::cmd::modify::ProxyAs::Blocks { "blocks" } else { "ordinary objects" };
        s.echo(format!("{n} proxy objects made into {into} (PROXYOBJECTSIMPORT)."));
    }
    // Changed by it, that model space is in no drawing: its build would only fill a cache slot.
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(building) = building
        && s.docs.get(i).is_none_or(|st| !st.doc.model.same_as(&building))
    {
        crate::spatial::forget_builds_of(&building);
    }
    let labels = blocks::roomtag::refresh_opened(&mut s.state_mut()?.doc).opening_notes();
    labels.into_iter().for_each(|note| s.echo(note));
    if s.state()?.view_refused() {
        s.echo(crate::view::OPEN_TOO_LARGE);
    }
    for note in notes {
        s.echo(note);
    }
    load_referenced(s, i);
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
    // On a layout tab: the sheet view it was saved at, which the UI's first zoom must not replace.
    let saved_view = s.docs.get(i).is_some_and(opened_on_a_view);
    // Too large to fit in a view (the command line said so): a viewer doesn't fit it again.
    let view_refused = s.docs.get(i).is_some_and(|st| st.view_refused());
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

pub fn keeps_file(path: &str, bytes: &[u8]) -> bool {
    is_drawing_file(path) && !super::pdf::is_pdf(bytes)
}

pub(crate) fn opened_on_a_view(st: &crate::DocState) -> bool {
    match &st.space {
        cadcraft_doc::Space::Model => crate::view::saved_view(&st.doc).is_some(),
        cadcraft_doc::Space::Paper(name) => st.doc.layout(name).is_some_and(|l| crate::view::sheet_view(l).is_some()),
    }
}

pub(in crate::cmd) fn load_referenced(s: &mut Session, i: usize) {
    blocks::xref::after_open(s, i);
    image::after_open(s, i);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(st) = s.docs.get(i) {
        let _ = crate::spatial::warm(&st.doc);
    }
}

#[cfg(test)]
mod saved_views {
    use super::*;
    #[test]
    fn the_open_reply_reports_only_a_read_sheet_view_as_saved() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Space, Viewport};
        for sheet in [true, false] {
            let mut d = Drawing::new_metric();
            d.layouts = vec![Layout::new("A", 1)].into();
            d.header.set_i64("TILEMODE", 0);
            if sheet {
                let vp = Viewport { width: 90.0, height: 60.0, id: 1, ..Viewport::default() };
                d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
            }
            let mut s = Session::new();
            let i = s.open_drawing(d, "t", None);
            assert_eq!(s.docs[i].space, Space::Paper("A".into()));
            assert_eq!(super::opened(&s, i, true)["saved_view"], json!(sheet), "sheet viewport: {sheet}");
        }
    }
    #[test]
    fn the_open_reply_does_not_refuse_a_layout_with_no_sheet_view_for_the_model_fit() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, Space};
        use cadcraft_geom::Vec3;
        let mut d = Drawing::new_metric();
        d.layouts = vec![Layout::new("A", 1)].into();
        d.header.set_i64("TILEMODE", 0);
        // A span no view holds: the Model fit is refused at open.
        let span = EntityKind::Line(Line { a: Vec3::new(-1e308, 0.0, 0.0), b: Vec3::new(1e308, 0.0, 0.0) });
        d.add(&Space::Model, Common::default(), span).unwrap();
        let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) });
        d.add(&Space::Paper("A".into()), Common::default(), line).unwrap();
        let mut s = Session::new();
        let i = s.open_drawing(d, "t", None);
        assert_eq!(s.docs[i].space, Space::Paper("A".into()));
        let r = super::opened(&s, i, true);
        assert_eq!(r["view_refused"], json!(false), "{r}");
        assert_eq!(r["saved_view"], json!(false), "{r}");
    }
    #[test]
    fn the_first_frame_of_a_layout_with_no_sheet_view_fits_its_visible_content() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, Space};
        use cadcraft_geom::Vec3;
        let mut d = Drawing::new_metric();
        d.layouts = vec![Layout::new("A", 1)].into();
        d.header.set_i64("TILEMODE", 0);
        d.ensure_layer("Off");
        d.layer_mut("Off").unwrap().on = false;
        let far = EntityKind::Line(Line { a: Vec3::new(1e6, 1e6, 0.0), b: Vec3::new(1e6, 1e6 + 1.0, 0.0) });
        d.add(&Space::Paper("A".into()), Common { layer: "Off".into(), ..Common::default() }, far).unwrap();
        let near = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) });
        d.add(&Space::Paper("A".into()), Common::default(), near).unwrap();
        let mut s = Session::new();
        s.open_drawing(d, "t", None);
        s.viewport_px = (1200.0, 800.0);
        s.fit_on_first_frame().unwrap();
        let v = s.state().unwrap().view();
        assert!(v.height < 1e3, "the visible line is fitted, not the turned-off one: {v:?}");
        assert!((v.center.x - 50.0).abs() < v.height && (v.center.y - 25.0).abs() < v.height, "{v:?}");
    }
    #[test]
    fn the_first_frame_of_a_layout_holds_a_visible_line_no_fit_of_its_own_can_hold() {
        use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, Space};
        use cadcraft_geom::Vec3;
        let mut d = Drawing::new_metric();
        d.layouts = vec![Layout::new("A", 1)].into();
        d.header.set_i64("TILEMODE", 0);
        let tall = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(0.0, 1.6e308, 0.0) });
        d.add(&Space::Paper("A".into()), Common::default(), tall).unwrap();
        let mut s = Session::new();
        s.open_drawing(d, "t", None);
        s.viewport_px = (1200.0, 800.0);
        s.fit_on_first_frame().unwrap();
        let v = s.state().unwrap().view();
        assert!(v.height >= 1.6e308, "the line is in the view, not the default one: {v:?}");
    }
}

#[cfg(test)]
mod proxy_objects_import_on_open_tests {
    use super::*;
    use cadcraft_doc::{Common, Entity, EntityKind, Handle, Line, Space};
    use cadcraft_geom::Vec3;

    /// A drawing with one proxy whose picture is a line.
    fn with_proxy() -> Drawing {
        let mut d = Drawing::new_metric();
        let drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
        let unknown = crate::proxy_fixture::erasable(&mut d, drawn);
        d.add(&Space::Model, Common::default(), EntityKind::Unknown(unknown)).unwrap();
        d
    }

    fn install(s: &mut Session, drawing: Drawing, name: &str) -> usize {
        let file = ReadFile { drawing, name: name.to_string(), source: DrawingSource::new(None, &[]), access: None };
        install_open(s, file, crate::drawlock::Access::Unmanaged, true).unwrap();
        s.active
    }
    fn proxies(s: &Session, i: usize) -> usize {
        s.docs[i].doc.model.iter().filter(|e| matches!(&e.kind, EntityKind::Unknown(u) if !u.graphics.is_empty())).count()
    }

    #[test]
    fn a_proxy_opens_as_it_is_unless_proxyobjectsimport_says_otherwise() {
        let mut s = Session::new();
        let i = install(&mut s, with_proxy(), "a.dxf");
        assert_eq!(proxies(&s, i), 1, "left as read by default");
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(1)).unwrap();
        let i = install(&mut s, with_proxy(), "b.dxf");
        assert_eq!(proxies(&s, i), 0, "exploded as it opens");
        assert!(s.docs[i].doc.model.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == 5.0)), "into its picture");
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(2)).unwrap();
        let i = install(&mut s, with_proxy(), "c.dxf");
        assert_eq!(proxies(&s, i), 0);
        assert!(s.docs[i].doc.model.iter().any(|e| matches!(&e.kind, EntityKind::Insert(n) if n.block.starts_with("PROXY_"))), "into a block");
    }

    #[test]
    fn unresolved_proxy_is_preserved_even_when_conversion_is_requested() {
        for mode in [1, 2] {
            let mut s = Session::new();
            crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(mode)).unwrap();
            let mut d = with_proxy();
            std::sync::Arc::make_mut(&mut d.foreign).complete_class_table = false;
            let i = install(&mut s, d, "unresolved.dxf");
            assert_eq!(proxies(&s, i), 1);
        }
    }

    #[test]
    fn exploding_the_block_a_proxy_became_keeps_the_proxys_linetype_and_lineweight() {
        use cadcraft_doc::Lineweight;
        let mut d = Drawing::new_metric();
        let mut drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
        drawn.common.linetype = "ByBlock".into();
        drawn.common.lineweight = Lineweight::ByBlock;
        let unknown = crate::proxy_fixture::erasable(&mut d, drawn);
        let common = Common { linetype: "DASHED".into(), lineweight: Lineweight::Mm100(50), ..Common::default() };
        d.add(&Space::Model, common, EntityKind::Unknown(unknown)).unwrap();
        let mut s = Session::new();
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(2)).unwrap();
        install(&mut s, d, "a.dxf");
        let reference =
            s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).map(|e| e.handle).expect("a block reference");
        s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
        let piece = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).cloned().expect("the picture's line");
        assert_eq!(piece.common.linetype, "DASHED", "ByBlock linetype is the reference's");
        assert_eq!(piece.common.lineweight, Lineweight::Mm100(50), "ByBlock lineweight is the reference's");
    }

    #[test]
    fn a_by_layer_reference_passes_on_its_layers_properties_not_the_word() {
        use cadcraft_doc::Lineweight;
        let mut d = Drawing::new_metric();
        d.ensure_layer("A");
        d.ensure_layer("B");
        let a = d.layer_mut("A").unwrap();
        a.linetype = "DASHED".into();
        a.lineweight = Lineweight::Mm100(50);
        a.color = cadcraft_doc::color::Color::Index(1);
        // The picture's line is on another layer than the proxy, with ByBlock everything.
        let mut drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
        drawn.common.layer = "B".into();
        drawn.common.linetype = "ByBlock".into();
        drawn.common.lineweight = Lineweight::ByBlock;
        drawn.common.color = cadcraft_doc::color::Color::ByBlock;
        let unknown = crate::proxy_fixture::erasable(&mut d, drawn);
        // The proxy itself is ByLayer in everything, on layer A.
        let common = Common { layer: "A".into(), ..Common::default() };
        d.add(&Space::Model, common, EntityKind::Unknown(unknown)).unwrap();
        let mut s = Session::new();
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(2)).unwrap();
        install(&mut s, d, "a.dxf");
        let reference =
            s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).map(|e| e.handle).expect("a block reference");
        s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
        let piece = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).cloned().expect("the picture's line");
        assert_eq!(piece.common.linetype, "DASHED", "the linetype layer A gives, not ByLayer on layer B");
        assert_eq!(piece.common.lineweight, Lineweight::Mm100(50));
        assert_eq!(piece.common.color, cadcraft_doc::color::Color::Index(1));
    }

    /// One proxy on layer A, ByLayer in everything, whose picture is a line on `layer` with ByBlock
    /// everything; the line it explodes into.
    fn exploded_by_layer_proxy_piece(layer: &str) -> Entity {
        use cadcraft_doc::Lineweight;
        let mut d = Drawing::new_metric();
        d.ensure_layer("A");
        d.ensure_layer("B");
        let a = d.layer_mut("A").unwrap();
        a.linetype = "DASHED".into();
        a.lineweight = Lineweight::Mm100(50);
        let mut drawn = Entity::new(Handle(0), EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) }));
        drawn.common.layer = layer.into();
        drawn.common.linetype = "ByBlock".into();
        drawn.common.lineweight = Lineweight::ByBlock;
        let unknown = crate::proxy_fixture::erasable(&mut d, drawn);
        d.add(&Space::Model, Common { layer: "A".into(), ..Common::default() }, EntityKind::Unknown(unknown)).unwrap();
        let mut s = Session::new();
        crate::sysvars::set(&mut s, "PROXYOBJECTSIMPORT", &json!(2)).unwrap();
        install(&mut s, d, "a.dxf");
        let reference =
            s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).map(|e| e.handle).expect("a block reference");
        s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
        s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).map(|e| (**e).clone()).expect("the picture's line")
    }

    #[test]
    fn a_layer_0_piece_of_a_by_layer_proxy_stays_by_layer_and_follows_the_proxys_layer() {
        use cadcraft_doc::Lineweight;
        let piece = exploded_by_layer_proxy_piece("0");
        assert_eq!(piece.common.layer, "A", "layer 0 becomes the proxy's layer");
        assert!(piece.common.linetype.eq_ignore_ascii_case("ByLayer"), "still ByLayer, not frozen to what layer A gives now");
        assert_eq!(piece.common.lineweight, Lineweight::ByLayer);
    }

    #[test]
    fn a_piece_on_another_layer_than_a_by_layer_proxy_takes_what_the_proxys_layer_gives() {
        use cadcraft_doc::Lineweight;
        let piece = exploded_by_layer_proxy_piece("B");
        assert_eq!(piece.common.layer, "B");
        assert_eq!(piece.common.linetype, "DASHED");
        assert_eq!(piece.common.lineweight, Lineweight::Mm100(50));
    }

    #[test]
    fn exploding_an_ordinary_block_leaves_its_by_block_linetype_and_lineweight_as_before() {
        use cadcraft_doc::{Block, Insert, Lineweight};
        // A user's block named like a generated one is still an ordinary block.
        for name in ["BOX", "PROXY_BOX"] {
            let mut d = Drawing::new_metric();
            let mut line = Entity::new(Handle(1), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) }));
            line.common.linetype = "ByBlock".into();
            line.common.lineweight = Lineweight::ByBlock;
            let mut block = Block::new(name);
            block.entities.push(line);
            d.blocks.insert(name.into(), std::sync::Arc::new(block));
            let common = Common { linetype: "DASHED".into(), lineweight: Lineweight::Mm100(50), ..Common::default() };
            let reference = d.add(&Space::Model, common, EntityKind::Insert(Insert { block: name.into(), ..Default::default() })).unwrap();
            let mut s = Session::new();
            install(&mut s, d, "a.dxf");
            s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
            let piece = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).cloned().expect("the block's line");
            assert!(piece.common.linetype.eq_ignore_ascii_case("ByBlock"), "general EXPLODE is not changed by this PR");
            assert_eq!(piece.common.lineweight, Lineweight::ByBlock);
        }
    }

    #[test]
    fn a_block_with_the_name_and_description_of_a_converted_proxy_is_taken_for_one() {
        use cadcraft_doc::{Block, Insert, Lineweight};
        // The marker is a convention, not provenance: a user block that carries both is treated as
        // a converted proxy, and this pins that.
        let name = "PROXY_BOX";
        let mut d = Drawing::new_metric();
        let mut line = Entity::new(Handle(1), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0) }));
        line.common.linetype = "ByBlock".into();
        line.common.lineweight = Lineweight::ByBlock;
        let mut block = Block::new(name);
        block.description = "Picture of a TEST object".into();
        block.entities.push(line);
        d.blocks.insert(name.into(), std::sync::Arc::new(block));
        let common = Common { linetype: "DASHED".into(), lineweight: Lineweight::Mm100(50), ..Common::default() };
        let reference = d.add(&Space::Model, common, EntityKind::Insert(Insert { block: name.into(), ..Default::default() })).unwrap();
        let mut s = Session::new();
        install(&mut s, d, "a.dxf");
        s.execute("explode", &json!({"handles": [reference.hex()]})).unwrap();
        let piece = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).cloned().expect("the block's line");
        assert_eq!(piece.common.linetype, "DASHED");
        assert_eq!(piece.common.lineweight, Lineweight::Mm100(50));
    }
    #[test]
    fn proxies_can_become_blocks_that_explode_back_into_their_picture() {
        use crate::cmd::modify::{ProxyAs, explode_proxies};
        let mut s = Session::new();
        let i = install(&mut s, with_proxy(), "a.dxf");
        let proxy = s.docs[i].doc.model.iter().find(|e| matches!(&e.kind, EntityKind::Unknown(_))).map(|e| e.handle).unwrap();
        assert_eq!(explode_proxies(&mut s, ProxyAs::Blocks).unwrap(), 1);
        let d = s.doc().unwrap();
        assert!(d.entity(proxy).is_none());
        let insert = d.model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).expect("a block reference");
        let name = match &insert.kind {
            EntityKind::Insert(i) => i.block.clone(),
            _ => String::new(),
        };
        assert!(name.starts_with("PROXY_") && d.block(&name).is_some_and(|b| b.entities.len() == 1));
        // Its grip sits on the picture, not at the drawing's origin.
        let (at, b) = match &insert.kind {
            EntityKind::Insert(i) => (i.insert, i.insert.xy()),
            _ => (Default::default(), Default::default()),
        };
        let picture = d.model.iter().find(|e| e.handle == insert.handle).map(|e| cadcraft_doc::entity_bounds(d, e, 0)).unwrap_or_default();
        assert!(
            b.x >= picture.min.x - 1e-9 && b.x <= picture.max.x + 1e-9 && b.y >= picture.min.y - 1e-9 && b.y <= picture.max.y + 1e-9,
            "insertion point {at:?} is inside the picture {picture:?}"
        );
        // The reference moves as one object, and EXPLODE takes it apart.
        let h = insert.handle;
        s.execute("move", &json!({"handles": [h.hex()], "delta": [0, 10]})).unwrap();
        s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
        let d = s.doc().unwrap();
        assert!(d.model.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == 15.0)), "the picture's line, moved");
    }
    #[test]
    fn a_proxy_block_never_takes_the_name_of_a_block_already_in_the_drawing() {
        use crate::cmd::modify::{ProxyAs, explode_proxies};
        let mut s = Session::new();
        let i = install(&mut s, with_proxy(), "a.dxf");
        let proxy = s.docs[i].doc.model.iter().find(|e| matches!(&e.kind, EntityKind::Unknown(_))).map(|e| e.handle).unwrap();
        // A block already has the name the proxy would take, only in other letters.
        let taken = format!("Proxy_{}", proxy.hex());
        s.doc_mut().unwrap().blocks.insert(taken.clone(), std::sync::Arc::new(cadcraft_doc::Block::new(&taken)));
        assert_eq!(explode_proxies(&mut s, ProxyAs::Blocks).unwrap(), 1);
        let d = s.doc().unwrap();
        let used = match &d.model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).expect("a block reference").kind {
            EntityKind::Insert(i) => i.block.clone(),
            _ => String::new(),
        };
        assert!(!used.eq_ignore_ascii_case(&taken), "the proxy's block reused {taken}: {used}");
        assert!(d.block(&taken).is_some_and(|b| b.entities.is_empty()), "the block that was there is untouched");
    }
}
