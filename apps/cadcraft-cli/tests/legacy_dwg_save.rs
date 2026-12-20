//! Real host hooks, files and isolated codec workers. No in-process fallback.
#![cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]

#[path = "../../../crates/engine/tests/support/legacy_dwg.rs"]
mod legacy_dwg;
#[path = "../../../crates/engine/tests/support/temp_dir.rs"]
mod temp_dir;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{DWG_2000_UNSUPPORTED, backup_path, drawing_version, loss_on_save};
use cadcraft_engine::doc::{Drawing, EntityKind};
use cadcraft_io::{SaveOptions, Version, dwg_worker};
use serde_json::json;
use std::fs;
use std::path::Path;
use temp_dir::TempDir;

fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        cadcraft_host::install_io().unwrap();
        dwg_worker::use_worker(env!("CARGO_BIN_EXE_cadcraft-cli").into(), vec![dwg_worker::WORKER_ARG.into()]);
    });
}

fn open(path: &str, protected: bool) -> Session {
    let mut s = Session::empty();
    s.protect_drawings = protected;
    s.execute("open", &json!({"path":path})).unwrap();
    assert!(s.doc().unwrap().read_notes.is_empty());
    s
}

fn line(s: &mut Session, y: usize) {
    s.execute("line", &json!({"points":[[0,y],[2,y]]})).unwrap();
    assert!(s.state().unwrap().is_dirty());
}

fn write(d: &Drawing, v: Version) -> Vec<u8> {
    cadcraft_io::write_with(d, "test.dwg", &SaveOptions { version: Some(v), binary: false }).unwrap()
}

#[test]
fn two_quick_saves_keep_disk_version_backups_and_edits_after_reopen() {
    install();
    let dir = TempDir::new("worker-qsave");
    for v in Version::ALL {
        let (proxies, styles) = match v {
            Version::R2000 => (2, 0),
            Version::R2007 => (439, 26),
            _ => (0, 0),
        };
        let d = if proxies == 0 { Drawing::new_imperial() } else { legacy_dwg::drawing(v, proxies, styles) };
        let mut previous = write(&d, v);
        let path = dir.file(&format!("{}.DWG", v.year()), &previous);
        let backup = backup_path(Path::new(&path));
        let mut s = open(&path, true);
        for pass in 1..=2 {
            line(&mut s, pass);
            assert_eq!(drawing_version(&s, &path), v);
            assert!(loss_on_save(&s, &path).is_empty(), "{v:?}");
            let r = s.execute("qsave", &json!({})).unwrap();
            assert!(r["notSaved"].is_null(), "{r}");
            assert!(!s.state().unwrap().is_dirty());
            assert!(fs::read(&backup).unwrap() == previous, "{v:?} pass {pass} backup");
            previous = fs::read(&path).unwrap();
            assert!(previous.starts_with(v.code().as_bytes()), "{v:?}");
        }
        drop(s);
        let reopened = open(&path, true);
        let d = reopened.doc().unwrap();
        for y in [1., 2.] {
            assert!(d.model.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.a.y == y && l.b.y == y)));
        }
        let objects = &d.foreign.objects;
        assert_eq!(objects.iter().filter(|o| o.kind == "VISUALSTYLE").count(), styles);
        let kept: Vec<_> = objects.iter().filter(|o| o.kind == "ACAD_PROXY_OBJECT").collect();
        assert_eq!(kept.len(), proxies);
        let payloads: std::collections::BTreeSet<_> = kept.iter().map(|o| o.tags.iter().find(|t| t.code == 310).unwrap().value.clone()).collect();
        assert_eq!(payloads, (0..proxies).map(|i| format!("{i:04X}")).collect());
    }
}

#[test]
fn explicit_2000_is_sticky_but_does_not_silently_drop_colour_or_force_conversions() {
    install();
    let dir = TempDir::new("worker-2000");
    let path = dir.path_str("source.dwg");
    let mut s = Session::new();
    line(&mut s, 1);
    s.execute("saveas", &json!({"path":path,"version":2000})).unwrap();
    // Undo the edit made before SAVEAS, returning to an earlier drawing
    // snapshot. It must not undo the file's on-disk version.
    s.execute("u", &json!({})).unwrap();
    assert_eq!(drawing_version(&s, &path), Version::R2000);
    line(&mut s, 2);
    s.execute("qsave", &json!({})).unwrap();
    let original = fs::read(&path).unwrap();
    assert!(original.starts_with(b"AC1015"));
    let backup = backup_path(Path::new(&path));
    let before = fs::read(&backup).unwrap();
    s.execute("color", &json!({"color":"10,20,30"})).unwrap();
    line(&mut s, 3);
    let err = s.execute("qsave", &json!({"overwrite":true})).unwrap_err();
    assert!(err.to_string().contains(DWG_2000_UNSUPPORTED), "{err}");
    assert!(s.state().unwrap().is_dirty());
    assert!(fs::read(&path).unwrap() == original && fs::read(&backup).unwrap() == before);
    let other = dir.path_str("other.dwg");
    assert_eq!(drawing_version(&s, &other), Version::R2004);
    s.execute("saveas", &json!({"path":other})).unwrap();
    assert!(fs::read(&other).unwrap().starts_with(b"AC1018"));
    assert_eq!(drawing_version(&s, &other), Version::R2004);
    let reopened = open(&other, false);
    use cadcraft_engine::doc::color::{Color, Rgb};
    assert!(reopened.doc().unwrap().model.iter().any(|e| e.common.color == Color::True(Rgb(10, 20, 30))));
}

#[test]
fn rejected_reference_and_external_changes_preserve_the_original_and_backup() {
    install();
    let dir = TempDir::new("worker-rollback");
    let original = write(&legacy_dwg::drawing(Version::R2000, 2, 0), Version::R2000);
    let path = dir.file("old.dwg", &original);
    let backup = dir.file("old.bak", b"previous backup");
    let mut s = open(&path, false);
    line(&mut s, 1);
    let original_records = s.doc().unwrap().foreign.clone();
    let f = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    let obj = f.objects.iter_mut().find(|o| o.kind == "ACAD_PROXY_OBJECT").unwrap();
    obj.tags.iter_mut().find(|t| t.code == 340).unwrap().value = "FFFFF".into();
    assert!(s.execute("qsave", &json!({})).is_err());
    assert!(fs::read(&path).unwrap() == original);
    assert!(s.state().unwrap().is_dirty());
    s.doc_mut().unwrap().foreign = original_records;
    fs::write(&path, b"external change").unwrap();
    let err = s.execute("qsave", &json!({})).unwrap_err();
    assert!(err.to_string().contains("changed on disk"), "{err}");
    assert_eq!(fs::read(&path).unwrap(), b"external change");
    assert_eq!(fs::read(&backup).unwrap(), b"previous backup");
    fs::write(&path, &original).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    assert!(fs::read(&backup).unwrap() == original);
}

#[test]
#[cfg(windows)]
fn a_replaced_legacy_dwg_stays_locked_to_other_tabs() {
    install();
    let dir = TempDir::new("worker-lock");
    let path = dir.file("locked.dwg", write(&Drawing::new_imperial(), Version::R2000));
    let mut owner = open(&path, true);
    line(&mut owner, 1);
    owner.execute("qsave", &json!({})).unwrap();
    let saved = fs::read(&path).unwrap();
    let mut second = open(&path, true);
    assert!(second.state().unwrap().read_only());
    line(&mut second, 2);
    let err = second.execute("qsave", &json!({"overwrite":true})).unwrap_err();
    assert!(err.to_string().contains("read-only"), "{err}");
    assert!(fs::read(&path).unwrap() == saved);
    drop(owner);
    assert!(!open(&path, true).state().unwrap().read_only());
}
