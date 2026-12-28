//! Saving over a file that would lose content asks first, and only when a user saves. These run
//! in their own test binary because the engine's I/O hooks are set once per process, and the
//! library's unit tests register a writer that always fails.

use std::path::{Path, PathBuf};

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::foreign::Foreign;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, RawTag, Space, Unknown};
use serde_json::json;

use cadcraft_ui_egui::save_loss::{Choice, Pending};
use cadcraft_ui_egui::{CadApp, Services, menus};

const ORIGINAL: &[u8] = b"original";

fn unknown(kind: &str) -> EntityKind {
    EntityKind::Unknown(Unknown { dxf_type: kind.into(), tags: vec![RawTag { code: 8, value: "0".into() }], graphics: Vec::new() })
}

/// A drawing with objects of `types`, which DWG can't keep, opened from a DWG file on disk.
fn opened(tag: &str, types: &[&str]) -> (CadApp, PathBuf) {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        use cadcraft_engine::cmd::file::{set_dwg_compat_lost, set_write_as};
        // Ordinary saves use a stub; the explicit-version path exercises the real DWG bridge.
        assert!(set_io(IoHooks {
            read: |b, n| cadcraft_io::read(b, n).map_err(|e| e.to_string()),
            write: |_, _| Ok(b"0\nEOF\n".to_vec()),
            plot: None
        }));
        assert!(set_write_as(
            |d, n, o| cadcraft_io::write_with(d, n, &cadcraft_io::SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string())
        ));
        assert!(set_dwg_compat_lost(cadcraft_io::dwg_compat_lost));
    });
    let dir = std::env::temp_dir().join(format!("cadcraft-loss-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Plan.dwg");
    std::fs::write(&path, ORIGINAL).unwrap();
    let mut d = Drawing::new_metric();
    for t in types {
        d.add(&Space::Model, Common::default(), unknown(t)).unwrap();
    }
    let mut s = Session::empty();
    s.open_drawing(d, "Plan.dwg", Some(path.to_string_lossy().into_owned()));
    (CadApp::new(s, Services::default()), path)
}

fn cleanup(path: &Path) {
    if let Some(d) = path.parent() {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn a_users_save_asks_before_the_file_changes_and_cancel_leaves_it() {
    let (mut app, path) = opened("cancel", &["3DSOLID", "MLINE", "MLINE"]);
    menus::activate(&mut app, "qsave");
    let pending = app.save_loss.clone().expect("the save waits for an answer");
    assert_eq!(pending.summary(), "1 3DSOLID, 2 MLINE");
    assert!(app.shows_modal());
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL, "nothing is written before the answer");

    app.answer_save_loss(Choice::Cancel);
    assert!(app.save_loss.is_none());
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL);
    cleanup(&path);
}

#[test]
fn save_anyway_saves_and_the_same_loss_is_not_asked_again() {
    let (mut app, path) = opened("anyway", &["MLINE"]);
    menus::activate(&mut app, "qsave");
    app.answer_save_loss(Choice::SaveAnyway);
    assert!(app.save_loss.is_none());
    assert_ne!(std::fs::read(&path).unwrap(), ORIGINAL);

    menus::activate(&mut app, "qsave");
    assert!(app.save_loss.is_none(), "already agreed to");

    // A new kind of loss is a new question.
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
    menus::activate(&mut app, "qsave");
    assert_eq!(app.save_loss.as_ref().map(Pending::summary).as_deref(), Some("1 3DSOLID, 1 MLINE"));
    cleanup(&path);
}

/// A script can save the drawing elsewhere, or change what the save loses, while the question is
/// up: Save Anyway then asks about that instead of writing what nobody agreed to (#4933).
#[test]
fn save_anyway_asks_again_when_the_save_is_no_longer_what_it_said() {
    let (mut app, path) = opened("recheck", &["MLINE"]);
    menus::activate(&mut app, "qsave");
    app.session.doc_mut().unwrap().add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
    app.answer_save_loss(Choice::SaveAnyway);
    assert_eq!(app.save_loss.as_ref().map(Pending::summary).as_deref(), Some("1 3DSOLID, 1 MLINE"));
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL);

    let other = path.with_file_name("Other.dwg").to_string_lossy().into_owned();
    app.session.execute("saveas", &json!({ "path": other })).unwrap();
    app.answer_save_loss(Choice::SaveAnyway);
    assert_eq!(app.save_loss.as_ref().map(Pending::path), Some(other.as_str()));

    // The file it moved to keeps everything: nothing to ask, but the answer did not name it.
    let dxf = path.with_file_name("Other.dxf").to_string_lossy().into_owned();
    app.session.execute("saveas", &json!({ "path": dxf })).unwrap();
    app.run("line", json!({ "points": [[0, 5], [10, 5]] })).unwrap();
    app.answer_save_loss(Choice::SaveAnyway);
    assert!(app.save_loss.is_none());
    assert!(app.session.state().unwrap().is_dirty(), "not saved");
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL);
    cleanup(&path);
}

/// Another version can lose as many objects of the same type, but not the same ones: 2018 has no
/// place for a solid's SAT text, 2010 none for the data store (#4933).
#[test]
fn save_anyway_asks_again_when_only_the_version_changed() {
    let (mut app, path) = opened("version", &[]);
    let dxf = path.with_file_name("Plan.dxf").to_string_lossy().into_owned();
    app.session.execute("saveas", &json!({ "path": dxf })).unwrap();
    let d = app.session.doc_mut().unwrap();
    d.header.set_str("ACADVER", "AC1032");
    let sat = Unknown { dxf_type: "3DSOLID".into(), tags: vec![RawTag { code: 1, value: "400 1 1 0".into() }], graphics: Vec::new() };
    d.add(&Space::Model, Common::default(), EntityKind::Unknown(sat)).unwrap();
    let stored = d.add(&Space::Model, Common::default(), unknown("3DSOLID")).unwrap();
    let record = [(0, "ACDSRECORD".to_string()), (320, stored.hex()), (2, "ASM_Data".into()), (310, "00".into())];
    let data_store = record.into_iter().map(|(code, value)| RawTag { code, value }).collect();
    d.foreign = std::sync::Arc::new(Foreign { data_store, ..Foreign::default() });

    menus::activate(&mut app, "qsave");
    let asked = app.save_loss.clone().expect("2018 loses the SAT solid");
    app.session.doc_mut().unwrap().header.set_str("ACADVER", "AC1024");
    app.answer_save_loss(Choice::SaveAnyway);
    let again = app.save_loss.clone().expect("2010 loses the other one");
    assert_eq!(asked.summary(), again.summary());
    cleanup(&path);
}

#[test]
fn a_save_that_loses_nothing_does_not_ask() {
    let (mut app, path) = opened("clean", &[]);
    menus::activate(&mut app, "qsave");
    assert!(app.save_loss.is_none());
    assert_ne!(std::fs::read(&path).unwrap(), ORIGINAL);
    cleanup(&path);
}

/// Programmatic calls never open dialogs: the loss is in the result instead.
#[test]
fn programmatic_saves_never_ask() {
    let (mut app, path) = opened("json", &["MLINE"]);
    let r = app.run("qsave", json!({})).unwrap();
    assert!(app.save_loss.is_none());
    assert_eq!(r["notSaved"], json!({ "MLINE": 1 }));
    cleanup(&path);
}

/// Save As from a DWG warning suggests DXF, which the warning says keeps the objects. The user's
/// default format stays what File ▸ Save As suggests.
#[test]
fn save_as_from_the_dwg_warning_suggests_dxf_and_leaves_the_default() {
    let (mut app, path) = opened("suggest", &["MLINE"]);
    let suggested = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = suggested.clone();
    app.services.pick_save = Some(Box::new(move |name: &str| {
        seen.lock().unwrap().push(name.to_string());
        None
    }));
    app.run("ui.saveformat", json!({ "format": "dwg" })).unwrap();
    menus::activate(&mut app, "qsave");
    app.answer_save_loss(Choice::SaveAs);
    assert_eq!(app.saveas.as_ref().unwrap().file_type, cadcraft_ui_egui::saveas::FileType::Dxf);
    assert_eq!(cadcraft_ui_egui::saveas::save(&mut app), Some(false));
    app.run("ui.saveas", json!(null)).unwrap();
    assert_eq!(app.saveas.as_ref().unwrap().file_type, cadcraft_ui_egui::saveas::FileType::Dwg);
    assert_eq!(cadcraft_ui_egui::saveas::save(&mut app), Some(false));
    assert_eq!(suggested.lock().unwrap().as_slice(), ["Plan.dxf", "Plan.dwg"]);
    assert_eq!(app.ui.save_format, cadcraft_ui_egui::SaveFormat::Dwg);
    assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL, "cancelling the dialog writes nothing");
    cleanup(&path);
}

/// Type names come from the file: however many, however long, the warning stays readable.
#[test]
fn a_hostile_list_of_types_is_capped() {
    let long = "X".repeat(5000);
    let many: Vec<String> = (0..50).map(|i| format!("{long}{i}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let (mut app, path) = opened("hostile", &refs);
    menus::activate(&mut app, "qsave");
    let s = app.save_loss.as_ref().unwrap().summary();
    assert!(s.chars().count() < 500, "{}", s.len());
    assert!(s.ends_with("42 more types"), "{s}");
    cleanup(&path);
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[path = "../../engine/tests/support/legacy_dwg.rs"]
mod legacy_dwg;

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod checked_copy {
    use super::*;
    use cadcraft_ui_egui::{framework, i18n, save_loss, theme};
    use egui_kittest::{Harness, kittest::Queryable};

    // Keep an optional WARP device exclusive until its harness drops (#3828).
    static SHOTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn warning_dialog(app: CadApp, shot: &str) -> Harness<'static, CadApp> {
        let dir = std::env::var_os("CADCRAFT_SAVE_SHOTS").map(PathBuf::from);
        let builder = Harness::builder()
            .with_context_setup(|ctx| {
                framework::install_headless(ctx);
                theme::install_fonts(ctx, "zh");
                // Headless builders may not have any CJK fonts.
                ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
            })
            .with_size(egui::vec2(900., 500.));
        let builder = if dir.is_some() { builder.wgpu() } else { builder };
        let mut h = builder.build_ui_state(
            |ui, app: &mut CadApp| {
                theme::apply(ui.ctx(), egui::Theme::Dark, false);
                i18n::with_language("zh", || save_loss::prompt(app, ui.ctx()));
            },
            app,
        );
        h.run_steps(3);
        if let Some(dir) = dir {
            h.render().unwrap().save(dir.join(shot)).unwrap();
        }
        h
    }

    #[test]
    fn native_dxf_save_as_asks_before_conversion_and_keeps_the_chosen_path_and_version() {
        let (mut app, path) = opened("native-dxf", &[]);
        std::sync::Arc::make_mut(&mut app.session.doc_mut().unwrap().foreign).dwg_records = b"D2".as_slice().into();
        let target = path.with_file_name("converted.dxf");
        let picked = target.to_string_lossy().into_owned();
        app.services.pick_save = Some(Box::new(move |_| Some(picked.clone())));
        app.ui.save_version = "2007".into();
        menus::activate(&mut app, "ui.saveas");
        assert_eq!(app.ui.dialog.as_deref(), Some("saveas"));
        app.saveas.as_mut().unwrap().file_type = cadcraft_ui_egui::saveas::FileType::Dxf;
        cadcraft_ui_egui::saveas::save(&mut app);
        assert_eq!(app.save_loss.as_ref().map(Pending::path), target.to_str());
        assert!(!target.exists());
        app.answer_save_loss(Choice::Cancel);
        assert_eq!(app.session.state().unwrap().path.as_deref(), path.to_str());
        assert!(app.session.state().unwrap().is_dirty() && !target.exists());
        menus::activate(&mut app, "ui.saveas");
        assert_eq!(app.ui.dialog.as_deref(), Some("saveas"));
        app.saveas.as_mut().unwrap().file_type = cadcraft_ui_egui::saveas::FileType::Dxf;
        cadcraft_ui_egui::saveas::save(&mut app);
        app.ui.save_version = "2018".into();
        let _turn = SHOTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut h = warning_dialog(app, "native-dxf.png");
        h.get_by_label("仍然保存").click();
        h.run_steps(3);
        let app = h.state_mut();
        assert_eq!(app.session.state().unwrap().path.as_deref(), target.to_str());
        assert_eq!(cadcraft_io::read_dxf(&std::fs::read(&target).unwrap()).unwrap().header.str("ACADVER", ""), "AC1021");
        assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL);
        assert!(!app.hold_lossy_save());
        cleanup(&path);
    }

    #[test]
    fn ctrl_s_preserves_legacy_proxies_when_configured_for_2000() {
        use cadcraft_io::{SaveOptions, Version};
        cadcraft_io::dwg_worker::allow_in_process();
        let (mut app, path) = opened("native2000", &[]);
        let d = legacy_dwg::drawing(Version::R2000, 2, 0);
        let source = cadcraft_io::write_with(&d, &path, &SaveOptions { version: Some(Version::R2000), binary: false }).unwrap();
        std::fs::write(&path, &source).unwrap();
        app.session = Session::empty();
        app.session.execute("open", &json!({"path":path})).unwrap();
        app.ui.save_version = "2000".into();
        app.run("line", json!({"points":[[0,1],[2,3]]})).unwrap();
        menus::activate(&mut app, "qsave");
        assert!(!app.shows_modal() && !app.session.state().unwrap().is_dirty());
        assert_eq!(app.ui.save_version, "2000");
        let saved = std::fs::read(&path).unwrap();
        assert!(saved.starts_with(b"AC1015") && saved != source);
        let back = cadcraft_io::read(&saved, &path).unwrap();
        assert_eq!(back.foreign.objects.iter().filter(|o| o.kind == "ACAD_PROXY_OBJECT").count(), 2);
        app.run("color", json!({"color":"10,20,30"})).unwrap();
        app.run("line", json!({"points":[[0,4],[2,4]]})).unwrap();
        i18n::with_language("zh", || menus::activate(&mut app, "qsave"));
        assert!(app.session.log.iter().any(|line| line.contains("原文件未改动")), "{:?}", app.session.log);
        assert!(app.session.state().unwrap().is_dirty());
        assert!(std::fs::read(&path).unwrap() == saved);
        drop(app);
        cleanup(&path);
    }

    #[test]
    fn ctrl_s_downgrade_to_2000_keeps_the_original_when_true_colour_would_change() {
        use cadcraft_io::{SaveOptions, Version};
        cadcraft_io::dwg_worker::allow_in_process();
        let (mut app, path) = opened("unsafe-downgrade", &[]);
        let opts = SaveOptions { version: Some(Version::R2004), binary: false };
        let source = cadcraft_io::write_with(&Drawing::new_metric(), &path, &opts).unwrap();
        std::fs::write(&path, &source).unwrap();
        app.session = Session::empty();
        app.session.execute("open", &json!({"path":path})).unwrap();
        app.ui.save_version = "2000".into();
        app.run("color", json!({"color":"10,20,30"})).unwrap();
        app.run("line", json!({"points":[[0,1],[2,3]]})).unwrap();
        // The preference-change route dispatches SAVEAS inside the app's own language scope.
        app.ui.interface_language = i18n::Preference::Chinese;
        let expected = if app.language() == "zh" { "原文件未改动" } else { "Nothing was saved" };
        menus::activate(&mut app, "qsave");
        assert!(app.session.log.iter().any(|line| line.contains(expected)), "{:?}", app.session.log);
        assert!(app.session.state().unwrap().is_dirty());
        assert_eq!(std::fs::read(&path).unwrap(), source);
        drop(app);
        cleanup(&path);
    }

    #[test]
    fn ctrl_s_writes_the_selected_version_to_an_existing_dwg() {
        use cadcraft_io::{SaveOptions, Version};
        cadcraft_io::dwg_worker::allow_in_process();
        let (mut app, path) = opened("change-version", &[]);
        let opts = SaveOptions { version: Some(Version::R2004), binary: false };
        let bytes = cadcraft_io::write_with(&Drawing::new_metric(), &path, &opts).unwrap();
        assert!(bytes.starts_with(b"AC1018"));
        std::fs::write(&path, bytes).unwrap();
        app.session = Session::empty();
        app.session.execute("open", &json!({"path":path})).unwrap();
        app.ui.save_version = "2013".into();
        app.run("line", json!({"points":[[0,1],[2,3]]})).unwrap();
        menus::activate(&mut app, "qsave");
        let saved = std::fs::read(&path).unwrap();
        assert!(saved.starts_with(b"AC1027"));
        assert_eq!(cadcraft_io::read(&saved, &path).unwrap().model.len(), 1);
        cleanup(&path);
    }

    fn legacy(tag: &str) -> (CadApp, PathBuf) {
        cadcraft_io::dwg_worker::allow_in_process();
        let (mut app, path) = opened(tag, &[]);
        let input = b"0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1021\n9\n$HANDSEED\n5\n400\n0\nENDSEC\n\
            0\nSECTION\n2\nCLASSES\n0\nCLASS\n1\nCUSTOMOBJECT\n2\nSyntheticObject\n3\nSynthetic\n90\n17\n91\n1\n280\n1\n281\n0\n0\nENDSEC\n\
            0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n3\nProbe\n350\n50\n\
            0\nACAD_PROXY_OBJECT\n5\n50\n330\nC\n100\nAcDbProxyObject\n90\n499\n91\n500\n93\n16\n310\nABCD\n94\n0\n95\n27\n70\n0\n0\nENDSEC\n0\nEOF\n";
        *app.session.doc_mut().unwrap() = cadcraft_io::read_dxf(input).unwrap();
        // The carried groups came from a newer file: downgrading still needs consent.
        std::sync::Arc::make_mut(&mut app.session.doc_mut().unwrap().foreign).version = Some("AC1024".into());
        app.ui.save_version = "2007".into();
        (app, path)
    }

    #[test]
    fn same_version_legacy_proxy_needs_no_confirmation() {
        let (mut app, path) = legacy("same-version");
        std::sync::Arc::make_mut(&mut app.session.doc_mut().unwrap().foreign).version = Some("AC1021".into());
        assert!(!app.hold_lossy_save());
        assert!(app.save_loss.is_none());
        cleanup(&path);
    }

    #[test]
    fn save_warning_offers_a_new_2018_dwg_without_changing_preferences() {
        let (mut app, path) = legacy("checked");
        let target = path.with_file_name("Plan-2018.dwg");
        let copy = target.to_string_lossy().into_owned();
        app.services.pick_save = Some(Box::new(move |name| {
            assert_eq!(name, "Plan-2018.dwg");
            Some(copy.clone())
        }));
        menus::activate(&mut app, "qsave");
        let _turn = SHOTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut h = warning_dialog(app, "save-loss.png");
        h.get_by_label("另存为 DWG 2018...").click();
        h.run_steps(3);
        assert!(h.state().save_loss.is_none());
        assert_eq!(h.state().ui.save_version, "2007");
        assert_eq!(h.state().session.state().unwrap().path.as_deref(), target.to_str());
        assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL);
        let bytes = std::fs::read(&target).unwrap();
        assert!(bytes.starts_with(b"AC1032"));
        let back = cadcraft_io::read(&bytes, "Plan-2018.dwg").unwrap();
        assert!(back.foreign.objects.iter().any(|o| o.kind == "ACAD_PROXY_OBJECT" && o.tags.iter().any(|t| t.code == 310 && t.value == "ABCD")));
        cleanup(&path);
    }

    #[test]
    fn cancelled_copy_and_unmapped_proxy_never_overwrite_the_dwg() {
        let (mut app, path) = legacy("declined");
        app.services.pick_save = Some(Box::new(|_| None));
        menus::activate(&mut app, "qsave");
        app.answer_save_loss(Choice::CheckedDwgCopy);
        let old = path.to_string_lossy().into_owned();
        app.services.pick_save = Some(Box::new(move |_| Some(old.clone())));
        menus::activate(&mut app, "qsave");
        app.answer_save_loss(Choice::CheckedDwgCopy);
        std::sync::Arc::make_mut(&mut app.session.doc_mut().unwrap().foreign).class_order.clear();
        app.services.pick_save = Some(Box::new(|_| panic!("no checked copy for an unmapped class")));
        menus::activate(&mut app, "qsave");
        assert_eq!(app.save_loss.as_ref().unwrap().summary(), "1 ACAD_PROXY_OBJECT");
        app.answer_save_loss(Choice::CheckedDwgCopy);
        assert_eq!(app.session.state().unwrap().path.as_deref(), path.to_str());
        assert_eq!(std::fs::read(&path).unwrap(), ORIGINAL);
        cleanup(&path);
    }
}
