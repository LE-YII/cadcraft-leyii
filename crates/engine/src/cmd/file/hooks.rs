//! File format and host callbacks. Provider selection lives in `services`;
//! this module owns the individual slots and the optional adapter fallbacks.
use super::Version;
use super::services::Hook;
use cadcraft_doc::Drawing;
use serde_json::Value;
use std::sync::OnceLock;

/// Plot a space to PDF bytes with JSON options (`{paper?, landscape?, fit?, lineweights?, …}`).
pub type PlotHook = fn(&Drawing, &cadcraft_doc::Space, &Value) -> std::result::Result<Vec<u8>, String>;

/// File format hooks (installed by the app so the engine stays I/O-agnostic and wasm-safe).
pub struct IoHooks {
    pub read: fn(&[u8], &str) -> std::result::Result<Drawing, String>,
    pub write: fn(&Drawing, &str) -> std::result::Result<Vec<u8>, String>,
    /// PLOT / EXPORTPDF (optional: builds without a plotter report "not available").
    pub plot: Option<PlotHook>,
}

/// A PDF page reader installed by the app that links the PDF library.
pub type PdfImportHook = fn(&[u8], &Value) -> std::result::Result<(Drawing, usize), String>;

static PDF_IMPORT: Hook<PdfImportHook> = Hook::new(|s| &s.pdf_import);

/// Install a standalone PDF reader. Returns false if a provider already owns this hook.
pub fn set_pdf_import(hook: PdfImportHook) -> bool {
    PDF_IMPORT.set(hook)
}

pub(super) fn pdf_reader() -> Option<PdfImportHook> {
    PDF_IMPORT.get().copied()
}

static IO: Hook<IoHooks> = Hook::new(|s| &s.io);

/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_io(h: IoHooks) -> bool {
    IO.set(h)
}
pub fn io() -> Option<&'static IoHooks> {
    IO.get()
}

/// Unit tests share one process under libtest. Use one compatible fixture for every
/// writer/plotter test; a different host must use its own integration-test binary.
#[cfg(test)]
pub(in crate::cmd) fn install_test_io() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        let hooks = IoHooks {
            read: |_, _| Err("no reader in tests".into()),
            write: |d, name| Ok(format!("{name}:{}", d.model.len()).into_bytes()),
            plot: Some(|_, space, opts| Ok(format!("%PDF-1.4 fake {space:?} {opts}").into_bytes())),
        };
        assert!(IO.set(hooks), "a competing test installed process-wide IO hooks");
    });
}

/// [`IoHooks::write`] and [`IoHooks::plot`] that also return what an image (PNG, SVG, PDF) draws
/// short of the drawing because of a render limit, one note each, such as dashed lines drawn
/// continuous past the dash limit (installed by the app with the image writers, a lower layer;
/// see `cadcraft_io::write_framed_noted` and `cadcraft_io::plotter::plot_noted`). EXPORT, QSAVE
/// and SAVEAS to an image, `document.bytes` and PLOT (so PUBLISH and PDFBOOK, sheet by sheet)
/// report them; without the hooks they write through [`IoHooks`] with no such notes. The app
/// installs the same writers as its [`IoHooks`].
/// The page background of an SVG export (`EXPORT`'s `background` option).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageBackground {
    #[default]
    White,
    Transparent,
}

impl ImageBackground {
    /// Parse `white` or `transparent` (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("white") {
            Some(Self::White)
        } else if s.eq_ignore_ascii_case("transparent") {
            Some(Self::Transparent)
        } else {
            None
        }
    }
}

/// How an SVG export is written (`EXPORT`'s `background` and `trueSize` options).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageOptions {
    pub background: ImageBackground,
    /// Millimetres per drawing unit for a picture at its true size; `None` for one to look at.
    pub true_size: Option<f64>,
}
pub struct NotedIo {
    pub write: fn(&Drawing, &str, ImageOptions) -> std::result::Result<(Vec<u8>, Vec<String>), String>,
    pub plot: fn(&Drawing, &cadcraft_doc::Space, &Value) -> std::result::Result<(Vec<u8>, Vec<String>), String>,
}

static NOTED_IO: Hook<NotedIo> = Hook::new(|s| &s.noted_io);

/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_noted_io(h: NotedIo) -> bool {
    NOTED_IO.set(h)
}

/// `d` written as `name` with the image's notes ([`NotedIo::write`]), or through `hooks.write`
/// with none when the app installed no [`NotedIo`].
/// Drawing files refer to shape files even when no entity uses a loaded linetype. CADCraft
/// embeds this shape in its executable, not in the drawing; other CAD programs need the file.
/// Do not create or overwrite a separate file implicitly during save.
pub(super) fn drawing_support_note(d: &Drawing, name: &str) -> Option<String> {
    let file = cadcraft_doc::library::SOFT_INSULATION_SHAPE_FILE;
    let referenced = super::is_drawing_file(name)
        && d.linetypes.iter().any(|lt| {
            lt.pattern.iter().any(|el| {
                el.shape.is_some()
                    && el.style.as_deref().is_some_and(|style| {
                        style.eq_ignore_ascii_case(file) || d.text_style(style).is_some_and(|ts| ts.font.eq_ignore_ascii_case(file))
                    })
            })
        });
    referenced.then(|| format!("This drawing references {file}. Drawing files do not embed it. When sharing with another CAD program, provide the exact SHX file from CADCraft's source tree (crates/fonts/src/shx/)."))
}

/// `d` written as `name` with the image's notes ([`NotedIo::write`]) and the `options` of an
/// SVG, or through `hooks.write` with none when the app installed no [`NotedIo`].
pub(crate) fn write_noted(hooks: &IoHooks, d: &Drawing, name: &str, options: ImageOptions) -> std::result::Result<(Vec<u8>, Vec<String>), String> {
    let (bytes, mut notes) = match NOTED_IO.get() {
        Some(n) => (n.write)(d, name, options),
        None if options == ImageOptions::default() => (hooks.write)(d, name).map(|bytes| (bytes, Vec::new())),
        None => Err("the SVG options are not available in this build".into()),
    }?;
    notes.extend(drawing_support_note(d, name));
    Ok((bytes, notes))
}

/// `d` plotted with the plot's notes ([`NotedIo::plot`]), or through `hook` with none when the
/// app installed no [`NotedIo`].
pub(crate) fn plot_noted(
    hook: PlotHook,
    d: &Drawing,
    space: &cadcraft_doc::Space,
    opts: &Value,
) -> std::result::Result<(Vec<u8>, Vec<String>), String> {
    match NOTED_IO.get() {
        Some(n) => (n.plot)(d, space, opts),
        None => hook(d, space, opts).map(|bytes| (bytes, Vec::new())),
    }
}

/// An entity as DXF groups and back, for AutoLISP's `entget`, `entmake` and `entmod`
/// (installed by the app with the DXF reader and writer, a lower layer).
pub struct EntityCodec {
    /// The entity's type name and the groups of its record, without its `0` group.
    pub groups: fn(&Drawing, &cadcraft_doc::Entity) -> (String, Vec<craft_dxf::Tag>),
    /// An entity from a type name and groups.
    pub entity: fn(&str, &[craft_dxf::Tag]) -> Option<(cadcraft_doc::Common, cadcraft_doc::EntityKind)>,
}

static CODEC: Hook<EntityCodec> = Hook::new(|s| &s.entity_codec);

/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_entity_codec(c: EntityCodec) -> bool {
    CODEC.set(c)
}
pub fn entity_codec() -> Option<&'static EntityCodec> {
    CODEC.get()
}

/// One record written after an entity's own, at `index` (an INSERT's ATTRIB, then its SEQEND):
/// its type name and the groups of its record, without its `0` group. AutoLISP's `entnext` and
/// `entget` reach an INSERT's attributes through it, one record at a time (the attributes have no
/// handle of their own in the drawing). Installed by the app with the DXF writer, a lower layer;
/// optional, so a host without one simply has no such records ([`EntityCodec`] is unchanged).
pub type EntitySubRecord = fn(&Drawing, &cadcraft_doc::Entity, usize) -> Option<(String, Vec<craft_dxf::Tag>)>;

static SUB_RECORD: Hook<EntitySubRecord> = Hook::new(|s| &s.entity_sub_record);

// This thread hid the optional provider ([`without_entity_sub_record`], tests only).
#[cfg(test)]
thread_local! {
    static SUB_RECORD_HIDDEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_entity_sub_record(f: EntitySubRecord) -> bool {
    SUB_RECORD.set(f)
}
pub fn entity_sub_record() -> Option<EntitySubRecord> {
    #[cfg(test)]
    if SUB_RECORD_HIDDEN.with(std::cell::Cell::get) {
        return None;
    }
    SUB_RECORD.get().copied()
}

/// Run `f` as a host that did not install [`EntitySubRecord`]: `entnext` must walk the drawing's
/// entities as it did before the provider existed. Tests only.
#[cfg(test)]
pub(crate) fn without_entity_sub_record<R>(f: impl FnOnce() -> R) -> R {
    struct Unhide;
    impl Drop for Unhide {
        fn drop(&mut self) {
            SUB_RECORD_HIDDEN.with(|h| h.set(false));
        }
    }
    SUB_RECORD_HIDDEN.with(|h| h.set(true));
    let _unhide = Unhide;
    f()
}

/// The drawing's non-graphic records as written (tables, BLOCK records, objects): each one's
/// type, groups after the type and role (see [`cadcraft_doc::foreign::ForeignKey`]). AutoLISP's
/// `namedobjdict`, `tblobjname` and `handent` of non-graphic objects read them (installed by the
/// app with the DXF writer, a lower layer; kept apart from [`EntityCodec`] so hosts that only
/// need entities don't have to provide it).
pub type ObjectRecords = fn(&Drawing) -> Vec<(String, Vec<craft_dxf::Tag>, Option<cadcraft_doc::foreign::ForeignKey>)>;

static OBJECT_RECORDS: Hook<ObjectRecords> = Hook::new(|s| &s.object_records);

/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_object_records(f: ObjectRecords) -> bool {
    OBJECT_RECORDS.set(f)
}
pub fn object_records() -> Option<ObjectRecords> {
    OBJECT_RECORDS.get().copied()
}

/// What a DXF of a version before 2007 leaves out of a drawing because it has no form for a
/// proxy's separate string stream, counted by DXF type (installed by the app with the DXF writer,
/// a lower layer, which finds it by writing; see `cadcraft_io::proxies_lost`). Without it the
/// proxies themselves are counted ([`cadcraft_doc::foreign::proxies_dropped_before_2007`]).
pub type ProxiesLost = fn(&Drawing, Version) -> std::collections::BTreeMap<String, usize>;

static PROXIES_LOST: Hook<ProxiesLost> = Hook::new(|s| &s.proxies_lost);

/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_proxies_lost(f: ProxiesLost) -> bool {
    PROXIES_LOST.set(f)
}

pub(super) fn proxies_lost() -> Option<ProxiesLost> {
    PROXIES_LOST.get().copied()
}

/// Version-specific DWG compatibility omissions, counted by the host's actual writer.
pub type DwgCompatLost = fn(&Drawing, Version) -> std::collections::BTreeMap<String, usize>;

static DWG_COMPAT_LOST: Hook<DwgCompatLost> = Hook::new(|s| &s.dwg_compat_lost);

/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_dwg_compat_lost(f: DwgCompatLost) -> bool {
    DWG_COMPAT_LOST.set(f)
}

pub(super) fn dwg_compat_lost() -> Option<DwgCompatLost> {
    DWG_COMPAT_LOST.get().copied()
}

/// Notes on what a DWG keeps of a drawing only in part, such as a linetype with more dash
/// elements than a DWG can count (installed by the app with the DWG writer, a lower layer; see
/// `cadcraft_io::dwg_notes`).
pub type DwgNotes = fn(&Drawing) -> Vec<String>;

static DWG_NOTES: Hook<DwgNotes> = Hook::new(|s| &s.dwg_notes);

/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_dwg_notes(f: DwgNotes) -> bool {
    DWG_NOTES.set(f)
}

/// The [`DwgNotes`] of `d`, the drawing a DWG save writes: none without the hook.
pub fn dwg_notes(d: &Drawing) -> Vec<String> {
    DWG_NOTES.get().map(|f| f(d)).unwrap_or_default()
}

/// Decode a raster image file (PNG, JPEG, BMP, TIFF) to pixels: installed by the app with the
/// image reader, a lower layer.
pub type ImageHook = fn(&[u8]) -> std::result::Result<cadcraft_doc::Raster, String>;

static IMAGE: Hook<ImageHook> = Hook::new(|s| &s.image_decoder);

/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_image_decoder(h: ImageHook) -> bool {
    IMAGE.set(h)
}
pub fn image_decoder() -> Option<ImageHook> {
    IMAGE.get().copied()
}

/// What a delivered file is to the open drawing, for a host that stores the files itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The drawing's own file, written again.
    Save,
    /// A file the drawing keeps from now on: SAVEAS, or the first save of a drawing without one.
    SaveAs,
    /// A file beside the drawing, which keeps its own: exports, plots, WBLOCK, a saved image.
    Export,
}

impl Delivery {
    /// What saving a drawing whose own file is `own` to `path` with the command `cmd` delivers.
    #[cfg(any(test, target_arch = "wasm32"))]
    pub(super) fn of_save(cmd: &str, own: Option<&str>, path: &str) -> Self {
        if !super::is_drawing_file(path) {
            Self::Export
        } else if cmd == "saveas" || own != Some(path) {
            Self::SaveAs
        } else {
            Self::Save
        }
    }
}

/// Hand finished file bytes to the user where there is no file system (the browser: a download).
/// Arguments: file name, MIME type, bytes, what the file is to the drawing. `Ok` only once the
/// delivery was actually started.
pub type DeliverHook = fn(&str, &str, &[u8], Delivery) -> std::result::Result<(), String>;

static DELIVER: OnceLock<DeliverHook> = OnceLock::new();

/// Install the host's file delivery (the web app: a browser download). Saving uses it on wasm;
/// anything else that produces a file on the web (plots) can use [`deliver`] too.
pub fn set_deliver(h: DeliverHook) {
    let _ = DELIVER.set(h);
}
pub fn deliver() -> Option<DeliverHook> {
    DELIVER.get().copied()
}

/// How a drawing file is written: its version (`None`: the drawing's own, `$ACADVER`), binary
/// instead of ASCII DXF, and Windows fonts for Linux ones ([`cadcraft_doc::Drawing::portable_fonts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveAs {
    pub version: Option<Version>,
    pub binary: bool,
    pub portable_fonts: bool,
}

/// Write a drawing with [`SaveAs`] options (installed by hosts whose writer supports them).
pub type WriteAsHook = fn(&Drawing, &str, &SaveAs) -> std::result::Result<Vec<u8>, String>;

static WRITE_AS: Hook<WriteAsHook> = Hook::new(|s| &s.write_as);

/// Install the host's writer for [`SaveAs`] options; saves that ask for none use [`IoHooks::write`].
/// Install a standalone hook. Returns false if a provider already owns this hook.
pub fn set_write_as(h: WriteAsHook) -> bool {
    WRITE_AS.set(h)
}
pub fn write_as() -> Option<WriteAsHook> {
    WRITE_AS.get().copied()
}

/// Version-specific DXF omissions of kept objects, counted by the host's actual writer (see
/// `cadcraft_io::dxf_compat_lost`).
pub type DxfCompatLost = fn(&Drawing, Version) -> std::collections::BTreeMap<String, usize>;

pub(super) static DXF_COMPAT_LOST: Hook<DxfCompatLost> = Hook::new(|s| &s.dxf_compat_lost);

pub fn set_dxf_compat_lost(f: DxfCompatLost) -> bool {
    DXF_COMPAT_LOST.set(f)
}

/// Writes a drawing as a DXF to recover it from after a crash (see `cadcraft_io::write_recovery`).
pub type RecoveryWrite = fn(&Drawing) -> std::result::Result<Vec<u8>, String>;

static RECOVERY_WRITE: Hook<RecoveryWrite> = Hook::new(|s| &s.recovery_write);

pub fn set_recovery_write(f: RecoveryWrite) {
    let _ = RECOVERY_WRITE.set(f);
}

/// The drawing as autosave writes it: by [`set_recovery_write`]'s writer, else as a DXF save.
/// `None` when the build has no file formats.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn recovery_writer() -> Option<RecoveryWrite> {
    let as_saved: RecoveryWrite =
        |d| io().map_or_else(|| Err("file formats are not available in this build".into()), |h| (h.write)(d, "autosave.dxf"));
    RECOVERY_WRITE.get().copied().or_else(|| io().map(|_| as_saved))
}

#[cfg(test)]
mod delivery_tests {
    use super::Delivery;
    #[test]
    fn only_a_save_to_the_drawings_own_file_is_delivered_as_a_save() {
        let own = Some("Plan.dxf");
        assert_eq!(Delivery::of_save("save", own, "Plan.dxf"), Delivery::Save);
        assert_eq!(Delivery::of_save("saveas", own, "Plan.dxf"), Delivery::SaveAs, "Save As under the suggested name");
        assert_eq!(Delivery::of_save("save", own, "Other.dxf"), Delivery::SaveAs);
        assert_eq!(Delivery::of_save("save", None, "Drawing1.dxf"), Delivery::SaveAs, "the first save");
        assert_eq!(Delivery::of_save("saveas", own, "Plan.png"), Delivery::Export, "an image is not the drawing");
    }
}
