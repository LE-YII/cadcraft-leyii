//! A user's save over a drawing file that another program changed after it was opened asks what
//! to do. The engine refuses such a save unless it says `overwrite: true`
//! (`cadcraft_engine::cmd::file::on_disk`), and a user at the GUI has no way to say that: File ▸
//! Save, Save As onto the same file, Save in the close prompt and Save Anyway in the lossy-save
//! warning ask instead.

use crate::file_fixture::{WRITTEN, install};
use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, EntityKind, RawTag, Space, Unknown};
use cadcraft_ui_egui::save_changed::Choice;
use cadcraft_ui_egui::{CadApp, Services, closing, menus, save_loss, saveas};
use serde_json::json;

const MINE: &[u8] = b"what was opened";
pub(crate) const THEIRS: &[u8] = b"what another program saved";

/// `name` opened from a file in `dir` and edited, with `services`.
pub(crate) fn opened(dir: &Folder, name: &str, services: Services) -> (CadApp, String) {
    install();
    let path = dir.file(name, MINE);
    let mut app = CadApp::new(Session::empty(), services);
    app.session.execute("open", &json!({ "path": path })).expect("open");
    app.run("line", json!({ "points": [[0, 0], [10, 0]] })).expect("draw");
    (app, path)
}

/// A folder of the test's own in the system temp directory, removed when the test ends. (The
/// shared `support/temp_dir.rs` is already a module of this binary, in `typed_open`.)
pub(crate) struct Folder(std::path::PathBuf);

impl Folder {
    pub(crate) fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cadcraft-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the test's folder");
        Folder(dir)
    }

    pub(crate) fn path_str(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }

    fn file(&self, name: &str, contents: &[u8]) -> String {
        let path = self.path_str(name);
        std::fs::write(&path, contents).expect("write a test file");
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn on_disk(path: &str) -> Vec<u8> {
    std::fs::read(path).expect("read the file back")
}

fn dirty(app: &CadApp) -> bool {
    app.session.state().is_ok_and(|st| st.is_dirty())
}

#[test]
fn an_untouched_file_saves_without_asking() {
    let dir = Folder::new("disk-same");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    menus::activate(&mut app, "qsave");
    assert!(!app.shows_modal());
    assert_eq!(on_disk(&path), WRITTEN);
    assert!(!dirty(&app));
}

#[test]
fn qsave_over_a_file_someone_else_saved_asks_and_overwrite_replaces_it() {
    let dir = Folder::new("disk-qsave");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    std::fs::write(&path, THEIRS).unwrap();

    menus::activate(&mut app, "qsave");
    assert!(app.shows_modal(), "the save asks instead of refusing");
    let pending = app.save_changed.clone().expect("the save waits for an answer");
    assert_eq!(pending.path(), path);
    assert!(!pending.unchecked(), "the file was read and holds something else");
    assert_eq!(on_disk(&path), THEIRS, "nothing is written before the answer");

    app.answer_save_changed(Choice::Cancel);
    assert!(app.save_changed.is_none());
    assert_eq!(on_disk(&path), THEIRS, "cancel leaves their file");
    assert!(dirty(&app), "and the drawing keeps its changes");

    menus::activate(&mut app, "qsave");
    app.answer_save_changed(Choice::Overwrite);
    assert!(app.save_changed.is_none());
    assert_eq!(on_disk(&path), WRITTEN, "overwrite replaces it");
    assert!(!dirty(&app));

    // The answer covered that save: a later change on disk asks again.
    std::fs::write(&path, THEIRS).unwrap();
    app.run("line", json!({ "points": [[0, 5], [10, 5]] })).unwrap();
    menus::activate(&mut app, "qsave");
    assert!(app.save_changed.is_some(), "asked again");
}

#[test]
fn save_as_in_the_question_keeps_their_file() {
    let dir = Folder::new("disk-keep");
    let mine = dir.path_str("plan-mine.dxf");
    let to = mine.clone();
    let services = Services { pick_save: Some(Box::new(move |_| Some(to.clone()))), ..Services::default() };
    let (mut app, path) = opened(&dir, "plan.dxf", services);
    std::fs::write(&path, THEIRS).unwrap();

    menus::activate(&mut app, "qsave");
    app.answer_save_changed(Choice::SaveAs);
    // Save As asks the file type and version first; its Save… opens the picker.
    saveas::save(&mut app);
    assert!(app.save_changed.is_none());
    assert_eq!(on_disk(&path), THEIRS, "their file stays");
    assert_eq!(on_disk(&mine), WRITTEN, "the drawing went to the new file");
}

#[test]
fn save_as_onto_the_same_file_asks_too() {
    let dir = Folder::new("disk-saveas");
    let same = dir.path_str("plan.dxf");
    let services = Services { pick_save: Some(Box::new(move |_| Some(same.clone()))), ..Services::default() };
    let (mut app, path) = opened(&dir, "plan.dxf", services);
    std::fs::write(&path, THEIRS).unwrap();

    menus::activate(&mut app, "saveas");
    // Save As asks the file type and version first; its Save… opens the picker.
    saveas::save(&mut app);
    assert!(app.shows_modal(), "Save As onto the drawing's own file asks");
    assert_eq!(on_disk(&path), THEIRS);

    app.answer_save_changed(Choice::Overwrite);
    assert_eq!(on_disk(&path), WRITTEN);
    assert!(!dirty(&app));
}

#[test]
fn save_in_the_close_prompt_asks_too() {
    let dir = Folder::new("disk-close");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    std::fs::write(&path, THEIRS).unwrap();

    app.request_close_all();
    assert!(app.close_prompt().is_some());
    app.answer_close(closing::Choice::Save);
    assert!(app.close_prompt().is_none());
    assert!(app.shows_modal(), "Save in the close prompt asks");
    assert_eq!(on_disk(&path), THEIRS);
    assert_eq!(app.session.docs.len(), 1, "the drawing stays open until the user answers");

    app.answer_save_changed(Choice::Overwrite);
    assert_eq!(on_disk(&path), WRITTEN);
    assert!(!dirty(&app));
}

#[test]
fn save_anyway_in_the_lossy_save_warning_asks_too() {
    let dir = Folder::new("disk-lossy");
    let (mut app, path) = opened(&dir, "plan.dwg", Services::default());
    let mline = EntityKind::Unknown(Unknown { dxf_type: "MLINE".into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() });
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), mline).unwrap();
    std::fs::write(&path, THEIRS).unwrap();

    menus::activate(&mut app, "qsave");
    assert!(app.save_loss.is_some(), "the lossy-save warning comes first");
    app.answer_save_loss(save_loss::Choice::SaveAnyway);
    assert!(app.shows_modal(), "then the changed file asks");
    assert_eq!(on_disk(&path), THEIRS);

    app.answer_save_changed(Choice::Overwrite);
    assert_eq!(on_disk(&path), WRITTEN);
}

/// Overwrite is no answer about content the save came to lose while the question was up: that is
/// asked before anything is written (#4933).
#[test]
fn overwrite_asks_about_a_loss_that_came_up_meanwhile() {
    let dir = Folder::new("disk-new-loss");
    let (mut app, path) = opened(&dir, "plan.dwg", Services::default());
    std::fs::write(&path, THEIRS).unwrap();
    menus::activate(&mut app, "qsave");
    assert!(app.save_changed.is_some());
    let mline = EntityKind::Unknown(Unknown { dxf_type: "MLINE".into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() });
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), mline).unwrap();

    app.answer_save_changed(Choice::Overwrite);
    assert!(app.save_loss.is_some());
    assert_eq!(on_disk(&path), THEIRS);

    app.answer_save_loss(save_loss::Choice::SaveAnyway);
    app.answer_save_changed(Choice::Overwrite);
    assert_eq!(on_disk(&path), WRITTEN);
}

/// Overwrite answers for the file the question named. A save under another name while the
/// question is up (the control channel, a script) moves the drawing to another file; QSAVE would
/// then write there, so the answer saves nothing.
#[test]
fn overwrite_never_writes_to_a_file_the_question_did_not_name() {
    let dir = Folder::new("disk-moved");
    let (mut app, path) = opened(&dir, "plan.dxf", Services::default());
    std::fs::write(&path, THEIRS).unwrap();
    menus::activate(&mut app, "qsave");
    assert!(app.save_changed.is_some());

    let other = dir.path_str("elsewhere.dxf");
    app.session.execute("saveas", &json!({ "path": other })).expect("a save under another name");
    let elsewhere: &[u8] = b"what is now in the other file";
    std::fs::write(&other, elsewhere).unwrap();
    app.run("line", json!({ "points": [[0, 5], [10, 5]] })).unwrap();

    app.answer_save_changed(Choice::Overwrite);
    assert!(app.save_changed.is_none());
    assert_eq!(on_disk(&other), elsewhere, "the drawing's new file was not named in the question");
    assert_eq!(on_disk(&path), THEIRS, "the file it named is no longer the drawing's");
    assert!(dirty(&app), "the drawing keeps its changes");
}

#[cfg(windows)]
#[test]
fn desktop_lease_follows_atomic_saves_and_read_only_is_sticky() {
    install();
    let dir = Folder::new("desktop-lease");
    let path = dir.file("plan.dxf", MINE);
    let copy = dir.path_str("copy.dxf");
    let to = copy.clone();
    let writer = |p: &str| std::fs::OpenOptions::new().write(true).open(p);
    let mut first = Session::empty();
    first.protect_drawings = true;
    dir.file("plan.dwl", b"stale hint");
    first.execute("open", &json!({"path":path})).unwrap();
    assert!(!first.state().unwrap().read_only());
    assert_eq!(writer(&path).unwrap_err().raw_os_error(), Some(32));
    first.execute("qsave", &json!({})).unwrap();
    assert_eq!(on_disk(&path), WRITTEN);
    assert!(writer(&path).is_err());
    let mut second = CadApp::new(Session::empty(), Services { pick_save: Some(Box::new(move |_| Some(to.clone()))), ..Services::default() });
    second.session.protect_drawings = true;
    second.session.execute("open", &json!({"path":path})).unwrap();
    assert!(second.session.state().unwrap().read_only());
    drop(first);
    assert!(writer(&path).is_ok());
    second.run("line", json!({"points":[[0,0],[1,1]]})).unwrap();
    assert!(second.session.execute("qsave", &json!({"overwrite":true})).is_err());
    assert!(second.session.execute("saveas", &json!({"path":dir.0.join(".").join("plan.dxf"),"overwrite":true})).is_err());
    assert!(dirty(&second));
    std::fs::write(&path, THEIRS).unwrap();
    let handle = second.session.doc().unwrap().model.iter().next().unwrap().handle;
    second.session.execute("layout.new", &json!({"name":"Protected", "viewport":false})).unwrap();
    for (cmd, params) in [
        ("wblock", json!({"path":path,"name":"*"})),
        ("-wblock", json!({"path":path,"handles":[handle.hex()]})),
        ("export", json!({"path":path,"format":"dxf"})),
        ("export", json!({"path":dir.0.join(".").join("plan.dxf"),"format":"svg"})),
        ("layout.saveas", json!({"name":"Protected","path":path})),
    ] {
        let error = second.session.execute(cmd, &params).unwrap_err().to_string();
        assert!(error.contains("read-only"), "{cmd}: {error}");
        assert_eq!(on_disk(&path), THEIRS);
        assert!(second.session.doc().unwrap().entity(handle).is_some(), "a refused -WBLOCK must not erase the selection");
    }
    let exported = dir.path_str("export.dxf");
    second.session.execute("export", &json!({"path":exported})).unwrap();
    assert_eq!(on_disk(&exported), WRITTEN);
    assert!(second.session.state().unwrap().read_only());
    menus::activate(&mut second, "qsave");
    assert_eq!(on_disk(&copy), WRITTEN);
    assert!(!second.session.state().unwrap().read_only());
    assert!(writer(&copy).is_err());
    let busy = writer(&path).unwrap();
    assert!(second.session.execute("saveas", &json!({"path":path,"overwrite":true})).is_err());
    assert!(writer(&copy).is_err());
    drop(busy);
    second.session.execute("saveas", &json!({"path":path})).unwrap();
    assert!(writer(&copy).is_ok());
    assert!(writer(&path).is_err());
    drop(second);
    assert!(writer(&path).is_ok());
}

#[cfg(windows)]
#[test]
fn desktop_busy_prompt_can_cancel_or_open_without_claiming_the_file() {
    use egui_kittest::{Harness, kittest::Queryable};
    use std::{
        os::windows::fs::OpenOptionsExt,
        time::{Duration, Instant},
    };
    install();
    let dir = Folder::new("desktop-busy");
    let file = dir.file("floor.dwg", MINE);
    let path = std::path::Path::new(&file);
    dir.file("floor.dwl2", b"<whprops><username>Designer</username><machinename>PC-01</machinename></whprops>");
    let _external = std::fs::OpenOptions::new().write(true).share_mode(1).open(path).unwrap();
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.session.protect_drawings = true;
    app.ui.interface_language = cadcraft_ui_egui::i18n::Preference::Chinese;
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1000., 740.)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    let wait = |h: &mut Harness<'_, CadApp>| {
        let t = Instant::now();
        while h.state().opening.busy() && t.elapsed() < Duration::from_secs(10) {
            h.step();
            std::thread::sleep(Duration::from_millis(3));
        }
        h.run_steps(3);
    };
    for label in ["取消", "以只读方式打开"] {
        h.state_mut().open_path(path);
        wait(&mut h);
        assert!(h.state().shows_modal());
        assert!(h.state().session.docs.is_empty());
        assert!(h.query_all_by_label_contains("Designer").next().is_some());
        if let Ok(directory) = std::env::var("CRAFT_UI_VISUAL_DIR") {
            h.render().unwrap().save(format!("{directory}/readonly.png")).unwrap();
        }
        h.get_by_label(label).click();
        h.run_steps(3);
        wait(&mut h);
        assert!(!h.state().shows_modal());
        if label == "取消" {
            assert!(h.state().session.docs.is_empty());
        }
    }
    assert!(h.state().session.state().unwrap().read_only());
    assert_eq!(on_disk(&file), MINE);
}

#[cfg(windows)]
#[test]
fn failed_replacement_keeps_the_original_file_and_writer_lease() {
    use std::os::windows::fs::OpenOptionsExt;
    install();
    let dir = Folder::new("desktop-failed-rename");
    let path = dir.file("file.dxf", MINE);
    let mut editor = Session::empty();
    editor.protect_drawings = true;
    editor.execute("open", &json!({"path":path})).unwrap();
    editor.execute("line", &json!({"points":[[0,0],[1,1]]})).unwrap();
    // Another reader allows normal writes but denies deletion (so rename fails).
    let other = std::fs::OpenOptions::new().read(true).share_mode(3).open(&path).unwrap();
    assert!(editor.execute("qsave", &json!({})).is_err());
    assert_eq!(on_disk(&path), MINE);
    assert!(editor.state().unwrap().is_dirty());
    drop(other);
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
    editor.execute("qsave", &json!({})).unwrap();
    assert_eq!(on_disk(&path), WRITTEN);
}
