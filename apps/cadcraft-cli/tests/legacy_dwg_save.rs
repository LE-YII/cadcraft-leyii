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
fn changing_versions_cannot_overwrite_a_dwg_with_known_proxy_loss() {
    install();
    let dir = TempDir::new("protected-proxy");
    let original = write(&legacy_dwg::drawing(Version::R2000, 2, 0), Version::R2000);
    let path = dir.file("source.dwg", &original);
    let mut s = open(&path, true);
    line(&mut s, 1);
    for overwrite in [false, true] {
        let error = s.execute("saveas", &json!({"path":path,"version":2004,"overwrite":overwrite})).unwrap_err();
        assert!(error.to_string().contains("discard proxy objects"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(s.state().unwrap().is_dirty());
        assert!(!backup_path(Path::new(&path)).exists());
    }
    s.execute("qsave", &json!({})).unwrap();
    assert!(fs::read(&path).unwrap().starts_with(b"AC1015"));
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
fn same_path_saveas_2000_cannot_silently_quantize_true_colour() {
    install();
    let dir = TempDir::new("worker-in-place-2000");
    let original = write(&Drawing::new_imperial(), Version::R2004);
    let path = dir.file("source.dwg", &original);
    let backup = dir.file("source.bak", b"previous backup");
    let mut s = open(&path, true);
    s.execute("color", &json!({"color":"10,20,30"})).unwrap();
    line(&mut s, 1);
    for overwrite in [false, true] {
        let err = s.execute("saveas", &json!({"path":path,"version":2000,"overwrite":overwrite})).unwrap_err();
        assert!(err.to_string().contains(DWG_2000_UNSUPPORTED), "{err}");
        assert!(s.state().unwrap().is_dirty());
        assert_eq!(drawing_version(&s, &path), Version::R2004);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(&backup).unwrap(), b"previous backup");
    }
    s.execute("qsave", &json!({})).unwrap();
    let back = cadcraft_io::read(&fs::read(&path).unwrap(), &path).unwrap();
    assert_eq!(back.model.iter().next().unwrap().common.color, s.doc().unwrap().model.iter().next().unwrap().common.color);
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

#[test]
fn a_pre_2000_source_requires_a_different_destination() {
    install();
    let dir = TempDir::new("legacy-read-only");
    for code in ["AC1012", "AC1014"] {
        // Stub only the disk identity. The decoder must never be given a fake DWG.
        let path = dir.file(&format!("{code}.dwg"), code.as_bytes());
        let mut s = Session::new();
        let st = s.state_mut().unwrap();
        st.path = Some(path.clone());
        st.disk = Some(cadcraft_engine::disk_stamp::DiskStamp::of(code.as_bytes()));
        line(&mut s, 2);
        for (command, args) in [("qsave", json!({})), ("saveas", json!({"path":path,"version":2018,"overwrite":true}))] {
            let err = s.execute(command, &args).unwrap_err();
            assert!(err.to_string().contains("predates DWG 2000"), "{err}");
            assert!(s.state().unwrap().is_dirty());
            assert_eq!(fs::read(&path).unwrap(), code.as_bytes());
            assert!(!backup_path(Path::new(&path)).exists());
        }
        let other = dir.path_str(&format!("{code}-new.dwg"));
        s.execute("saveas", &json!({"path":other,"version":2018})).unwrap();
        assert!(fs::read(&other).unwrap().starts_with(b"AC1032"));
        assert_eq!(fs::read(&path).unwrap(), code.as_bytes());
    }
}

#[test]
fn legacy_proxy_conversion_matrix_preserves_payload_or_blocks_overwrite() {
    install();
    let dir = TempDir::new("proxy-matrix");
    for from in [Version::R2000, Version::R2007] {
        let original = write(&legacy_dwg::drawing(from, 2, 0), from);
        for to in Version::ALL {
            let path = dir.file(&format!("{}-{}.dwg", from.year(), to.year()), &original);
            let mut s = open(&path, true);
            line(&mut s, 1);
            let result = s.execute("saveas", &json!({"path":path,"version":to.year(),"overwrite":true}));
            let bytes = fs::read(&path).unwrap();
            if to != from && to < Version::R2013 {
                assert!(result.unwrap_err().to_string().contains("discard proxy objects"), "{from:?} -> {to:?}");
                assert_eq!(bytes, original);
                assert!(s.state().unwrap().is_dirty());
                continue;
            }
            result.unwrap();
            assert!(bytes.starts_with(to.code().as_bytes()));
            let back = cadcraft_io::read(&bytes, &path).unwrap();
            let mut payloads = Vec::new();
            for o in back.foreign.objects.iter().filter(|o| o.kind == "ACAD_PROXY_OBJECT") {
                assert_eq!(back.foreign.proxy_class(&o.tags), Some("CUSTOMOBJECT"));
                payloads.push(o.tags.iter().find(|t| t.code == 310).unwrap().value.as_str());
                assert!(o.tags.iter().any(|t| t.code == 340 && t.value == "30"));
            }
            payloads.sort();
            assert_eq!(payloads, ["0000", "0001"], "{from:?} -> {to:?}");
        }
    }
}

#[test]
fn native_corpus_gate_requests_the_actual_source_version() {
    use cadcraft_io::roundtrip::corpus::{CorpusOptions, check_bytes};
    install();
    let bytes = write(&legacy_dwg::drawing(Version::R2000, 2, 0), Version::R2000);
    let opts = CorpusOptions { cross_format: false, probe_native_edit: true, ..Default::default() };
    let report = check_bytes(&bytes, "legacy.dwg", &opts);
    assert_eq!(report.routes[0].dwg_reopen_version.as_deref(), Some("AC1015"));
    assert!(report.routes[0].not_written.is_empty());
}

#[test]
fn ac1015_overwrite_cannot_remove_cell_style_dependencies() {
    use cadcraft_engine::doc::{Handle, foreign::ForeignObject};
    install();
    let dir = TempDir::new("protected-cell-map");
    let original = write(&Drawing::new_imperial(), Version::R2000);
    let path = dir.file("cells.dwg", &original);
    let mut s = open(&path, true);
    let f = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    f.objects.push(ForeignObject { handle: Handle(0xabc), kind: "CELLSTYLEMAP".into(), ..Default::default() });
    f.dictionary.push(("ACDB_RECOMPOSE_DATA".into(), Handle(0xabd)));
    line(&mut s, 1);
    let loss = loss_on_save(&s, &path);
    assert_eq!(loss["CELLSTYLEMAP"], 1);
    assert_eq!(loss["ACDB_RECOMPOSE_DATA"], 1);
    let err = s.execute("qsave", &json!({"overwrite":true})).unwrap_err();
    assert!(err.to_string().contains("table style dependencies"));
    assert_eq!(fs::read(path).unwrap(), original);
    assert!(s.state().unwrap().is_dirty());
}

#[test]
fn target_dwg_converts_both_formats_to_one_requested_version() {
    use cadcraft_io::roundtrip::corpus::{CorpusOptions, check_bytes};
    install();
    let opts = CorpusOptions { target_dwg: Some(Version::R2007), ..Default::default() };
    let d = Drawing::new_imperial();
    for (name, bytes) in [("input.dxf", cadcraft_io::write(&d, "input.dxf").unwrap()), ("input.dwg", write(&d, Version::R2004))] {
        let report = check_bytes(&bytes, name, &opts);
        assert_eq!(report.routes.len(), 1);
        let r = &report.routes[0];
        assert!(r.ok(), "{:?} {:?}", r.save_error, r.reopen_error);
        assert_eq!(r.dwg_reopen_version.as_deref(), Some("AC1021"));
    }
}

#[test]
fn compatible_dwg_is_a_new_copy_only() {
    install();
    let dir = TempDir::new("compatible-copy");
    let original = write(&Drawing::new_imperial(), Version::R2004);
    let input = dir.file("original.dwg", &original);
    let output = dir.path_str("copy.dwg");
    let convert = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_cadcraft-cli"))
            .args(["convert", &input, &output, "--compatible-dwg", "2007"])
            .output()
            .unwrap()
    };
    let first = convert();
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    assert!(fs::read(&output).unwrap().starts_with(b"AC1021"));
    fs::write(&output, b"existing").unwrap();
    assert!(!convert().status.success());
    assert_eq!(fs::read(output).unwrap(), b"existing");
    assert_eq!(fs::read(input).unwrap(), original);
}

#[test]
fn saveas_2007_and_followup_qsave_keep_proxy_objects_and_original() {
    install();
    let dir = TempDir::new("proxy-saveas-2007");
    let original = write(&legacy_dwg::drawing(Version::R2000, 2, 0), Version::R2000);
    let path = dir.file("source.dwg", &original);
    let copy = dir.path_str("copy.dwg");
    let mut s = open(&path, true);
    line(&mut s, 2);
    let result = s.execute("saveas", &json!({"path":copy,"version":2007})).unwrap();
    assert!(result["notSaved"]["ACAD_PROXY_OBJECT"].is_null(), "{result}");
    line(&mut s, 3);
    assert!(loss_on_save(&s, &copy).is_empty(), "QSAVE must preflight the same verified bridge as SAVEAS");
    let saved = s.execute("qsave", &json!({})).unwrap();
    assert!(saved.get("notSaved").is_none(), "{saved}");
    let bytes = fs::read(&copy).unwrap();
    assert!(bytes.starts_with(b"AC1021"));
    let back = cadcraft_io::read(&bytes, &copy).unwrap();
    assert_eq!(
        back.foreign.objects.iter().filter(|o| back.foreign.proxy_class(&o.tags) == Some("CUSTOMOBJECT") && o.kind == "ACAD_PROXY_OBJECT").count(),
        2
    );
    assert_eq!(back.model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count(), 3);
    assert_eq!(fs::read(path).unwrap(), original);
}

/// A mixed, synthetic sheet, separate from the opaque record matrix. Use the
/// actual host and worker for both the downgrade and the next same-version edit.
#[test]
fn saveas_2007_keeps_standard_sheet_after_edit_and_reopen() {
    install();
    let dir = TempDir::new("sheet-2007");
    let original = dir.path_str("design.dwg");
    let copy = dir.path_str("delivery.dwg");
    let mut s = Session::new();
    let lines = s.execute("line", &json!({"points":[[0,0],[40,0],[40,20]]})).unwrap();
    s.execute("block", &json!({"name":"设备","base":[0,0],"handles":lines["handles"]})).unwrap();
    s.execute("circle", &json!({"center":[20,10],"radius":3})).unwrap();
    s.execute("style", &json!({"name":"工程字","font":"simplex.shx","bigFont":"hztxt.shx"})).unwrap();
    s.execute("text", &json!({"at":[5,8],"text":"设备间","height":3.5})).unwrap();
    s.execute("dimstyle", &json!({"name":"详图","DIMTXT":3.5,"DIMASZ":2.0})).unwrap();
    s.execute("dimlinear", &json!({"p1":[0,0],"p2":[40,0],"at":[20,5],"text":"宽 <>"})).unwrap();
    s.execute("layout.new", &json!({"name":"Sheet","viewport":false})).unwrap();
    s.execute("layout.set", &json!({"name":"Sheet"})).unwrap();
    s.execute("mview", &json!({"p1":[10,10],"p2":[110,90]})).unwrap();
    s.execute("saveas", &json!({"path":original,"version":2018})).unwrap();
    drop(s);
    let source = fs::read(&original).unwrap();
    let mut edit = open(&original, true);
    edit.execute("saveas", &json!({"path":copy,"version":2007})).unwrap();
    drop(edit);
    for pass in 0..2 {
        assert!(fs::read(&copy).unwrap().starts_with(b"AC1021"));
        let mut reopened = open(&copy, true);
        let d = reopened.doc().unwrap();
        assert_eq!(d.block("设备").unwrap().entities.len(), 2);
        assert!(d.model.iter().any(|e| matches!(&e.kind,EntityKind::Insert(i) if i.block=="设备")));
        assert!(d.model.iter().any(|e| matches!(&e.kind,EntityKind::Circle(c) if c.radius==3. && c.center.x==20. && c.center.y==10.)));
        assert!(d.model.iter().any(|e| matches!(&e.kind,EntityKind::Text(t) if t.value=="设备间" && t.style=="工程字")));
        let style = d.text_style("工程字").unwrap();
        assert_eq!((style.font.as_str(), style.big_font.as_str()), ("simplex.shx", "hztxt.shx"));
        assert!(
            d.model.iter().any(|e| matches!(&e.kind,EntityKind::Dimension(dm) if dm.style=="详图" && dm.text=="宽 <>" && dm.p14.x-dm.p13.x==40.))
        );
        let sheet = d.layouts.iter().find(|l| l.name == "Sheet").unwrap();
        assert!(sheet.entities.iter().any(|e| matches!(&e.kind,EntityKind::Viewport(v) if v.width==100. && v.height==80.)));
        if pass == 0 {
            reopened.execute("layout.set", &json!({"name":"Model"})).unwrap();
            line(&mut reopened, 26);
            reopened.execute("qsave", &json!({})).unwrap();
        } else {
            assert!(d.model.iter().any(|e| matches!(&e.kind,EntityKind::Line(l) if l.a.y==26. && l.b.y==26.)));
        }
    }
    assert_eq!(fs::read(&original).unwrap(), source);
}
