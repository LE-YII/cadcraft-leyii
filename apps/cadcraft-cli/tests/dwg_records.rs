//! Native document and class records must cross the real worker boundary without entering
//! DXF headers, application globals or another tab's output.
#![cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]

#[path = "../../../crates/engine/tests/support/temp_dir.rs"]
mod temp_dir;

use acadrust::document::{FileDependency, SummaryInfo};
use acadrust::{CadDocument, DwgReader, DwgWriter, DxfVersion};
use cadcraft_engine::Session;
use cadcraft_engine::doc::read_control::ReadControl;
use cadcraft_io::dwg_worker;
use serde_json::json;
use std::{fs, io::Cursor, sync::Arc};
use temp_dir::TempDir;

fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        cadcraft_host::install_io().unwrap();
        dwg_worker::use_worker(env!("CARGO_BIN_EXE_cadcraft-cli").into(), vec![dwg_worker::WORKER_ARG.into()]);
    });
}

fn source(title: &str) -> CadDocument {
    let mut d = CadDocument::with_version(DxfVersion::AC1021);
    d.summary_info = SummaryInfo {
        title: title.into(),
        subject: "建筑图".into(),
        author: "示例作者".into(),
        keywords: "A; B".into(),
        comments: "一层平面".into(),
        last_saved_by: "Test".into(),
        revision_number: "02".into(),
        hyperlink_base: "relative/".into(),
        custom_properties: vec![("编号".into(), "A-01".into()), ("空值".into(), String::new()), ("编号".into(), "A-02".into())],
    };
    let font = FileDependency {
        feature: "Text".into(),
        file_name: "样例.shx".into(),
        found_path: "字体/示例.shx".into(),
        fingerprint_guid: Some("{11111111-2222-3333-4444-555555555555}".into()),
        version_guid: None,
        timestamp: 123456,
        file_size: 4200,
        affects_graphics: true,
        reference_count: 2,
    };
    let xref = FileDependency {
        feature: "Acad:XRef".into(),
        file_name: "ref.dwg".into(),
        found_path: String::new(),
        fingerprint_guid: None,
        version_guid: font.fingerprint_guid.clone(),
        affects_graphics: false,
        ..font.clone()
    };
    d.file_dependencies = vec![font.clone(), xref, font];
    d
}

fn verify(bytes: &[u8], expected: &CadDocument) {
    let d = DwgReader::from_stream(Cursor::new(bytes)).read().unwrap();
    assert_eq!(d.summary_info, expected.summary_info);
    assert_eq!(d.file_dependencies, expected.file_dependencies);
}

#[test]
fn metadata_survives_desktop_cache_edits_undo_and_save_as_without_leaking_between_tabs() {
    install();
    let dir = TempDir::new("dwg-properties");
    let original = source("诊室 A");
    let other = source("诊室 B");
    let bytes = DwgWriter::write_to_vec(&original).unwrap();
    verify(&bytes, &original);
    let path = dir.file("a.dwg", &bytes);
    let b = dir.file("b.dwg", DwgWriter::write_to_vec(&other).unwrap());
    let ctrl = ReadControl::new();
    let first = cadcraft_io::read_desktop(&bytes, &path, &ctrl).unwrap();
    let cached = cadcraft_io::read_desktop(&bytes, &path, &ctrl).unwrap();
    assert!(!first.foreign.dwg_records.is_empty() && Arc::ptr_eq(&first.foreign.dwg_records, &cached.foreign.dwg_records));
    verify(&cadcraft_io::write(&cached, &path).unwrap(), &original);
    let dxf = cadcraft_io::write(&cached, "export.dxf").unwrap();
    assert!(cadcraft_io::read_dxf(&dxf).unwrap().foreign.dwg_records.is_empty());

    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    s.execute("open", &json!({"path":b})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    verify(&fs::read(&b).unwrap(), &other);
    s.execute("document.switch", &json!({"index":0})).unwrap();
    s.execute("line", &json!({"points":[[0,0],[10,5]]})).unwrap();
    s.execute("u", &json!({})).unwrap();
    s.execute("redo", &json!({})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    let saved = fs::read(&path).unwrap();
    verify(&saved, &original);
    assert!(fs::read(dir.join("a.bak")).unwrap() == bytes);
    assert_eq!(cadcraft_io::read(&saved, &path).unwrap().model.len(), 1);
    let copy = dir.path_str("copy.dwg");
    s.execute("saveas", &json!({"path":copy,"version":2018,"checkedDwgCopy":true})).unwrap();
    verify(&fs::read(&copy).unwrap(), &original);
    assert!(fs::read(&path).unwrap() == saved);
    let mut reopened = Session::empty();
    reopened.execute("open", &json!({"path":copy})).unwrap();
    reopened.execute("qsave", &json!({})).unwrap();
    verify(&fs::read(&copy).unwrap(), &original);
}

#[test]
fn unsafe_downgrade_and_broken_records_never_replace_the_drawing_or_backup() {
    install();
    let dir = TempDir::new("dwg-record-rollback");
    let original = source("原件");
    let bytes = DwgWriter::write_to_vec(&original).unwrap();
    let path = dir.file("old.dwg", &bytes);
    let backup = dir.file("old.bak", b"good backup");
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    s.execute("circle", &json!({"center":[1,2],"radius":4})).unwrap();
    let err = s.execute("saveas", &json!({"path":path,"version":2000})).unwrap_err();
    // Overwriting this drawing is stopped by the earlier style guard. A new
    // file must still be refused by the document-record writer itself.
    assert!(err.to_string().contains(cadcraft_engine::cmd::file::DWG_2000_UNSUPPORTED), "{err}");
    let copy = dir.join("older.dwg");
    let err = s.execute("saveas", &json!({"path":copy,"version":2000})).unwrap_err();
    assert!(err.to_string().contains("2004 or later"), "{err}");
    assert!(!copy.exists());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read(&backup).unwrap(), b"good backup");
    let records = s.doc().unwrap().foreign.dwg_records.clone();
    let mut extra = records.to_vec();
    extra.push(1);
    for invalid in [&records[..records.len() - 1], extra.as_slice()] {
        Arc::make_mut(&mut s.doc_mut().unwrap().foreign).dwg_records = invalid.into();
        let err = s.execute("qsave", &json!({})).unwrap_err();
        assert!(err.to_string().contains("invalid native document records"), "{err}");
        assert!(s.state().unwrap().is_dirty());
        assert!(fs::read(&path).unwrap() == bytes);
        assert_eq!(fs::read(&backup).unwrap(), b"good backup");
    }
    Arc::make_mut(&mut s.doc_mut().unwrap().foreign).dwg_records = records;
    s.execute("qsave", &json!({})).unwrap();
    verify(&fs::read(&path).unwrap(), &original);
}

#[test]
fn property_reader_limit_allows_viewing_but_not_silent_truncation() {
    install();
    let mut d = source("limit");
    d.summary_info.custom_properties = (0..257).map(|i| (format!("Key{i}"), i.to_string())).collect();
    let bytes = DwgWriter::write_to_vec(&d).unwrap();
    let drawing = cadcraft_io::read(&bytes, "limit.dwg").unwrap();
    assert!(drawing.read_notes.iter().any(|n| n.contains("DWG output is blocked")));
    let err = cadcraft_io::write(&drawing, "limit.dwg").unwrap_err();
    assert!(err.to_string().contains("DWG output is blocked"), "{err}");
}

#[test]
fn lossy_legacy_summary_transcode_fails_before_publication() {
    install();
    let dir = TempDir::new("dwg-transcode");
    let mut original = source("Unicode");
    // Fits AC1021 as UTF-16, but not AC1018's 16-bit byte count after
    // encoding in the older file's code page. Never accept a truncated value.
    original.summary_info.comments = "测".repeat(40_000);
    let bytes = DwgWriter::write_to_vec(&original).unwrap();
    verify(&bytes, &original);
    let path = dir.file("long.dwg", &bytes);
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    let error = s.execute("saveas", &json!({"path":path, "version":2004})).unwrap_err();
    assert!(error.to_string().contains("changed on readback"), "{error}");
    assert!(fs::read(&path).unwrap() == bytes);
    assert!(!dir.join("long.bak").exists());
}

/// A native custom entity, not a proxy in the source. No summary or dependencies.
fn device(version: DxfVersion, dangling: bool, bits: u32) -> Vec<u8> {
    with_device(CadDocument::with_version(version), dangling, bits)
}

fn with_device(mut d: CadDocument, dangling: bool, bits: u32) -> Vec<u8> {
    use acadrust::classes::DxfClass;
    use acadrust::entities::{EntityType, ExtendedEntity, ExtendedEntityData, RegisteredClassEntityData};
    use acadrust::objects::{ProxyObjectReference, ProxyPayload, ProxyReferenceKind};
    let mut class = DxfClass::new_entity("CC_DEVICE", "CcDevice");
    class.application_name = "CC_AUTHOR".into();
    class.dwg_version = 33;
    class.maintenance_version = 4;
    d.classes.add_or_update(class);
    let payload = ProxyPayload::from_bits(&[0x53, 0x80], bits);
    let object_ids = if dangling {
        vec![ProxyObjectReference { kind: ProxyReferenceKind::HardPointer, handle: acadrust::Handle::new(0x1FFF) }]
    } else {
        Vec::new()
    };
    d.add_entity(EntityType::Extended(Box::new(ExtendedEntity {
        common: acadrust::entities::EntityCommon { graphic_data: Some(vec![0x0a, 0, 0x81]), ..Default::default() },
        data: ExtendedEntityData::RegisteredClass(RegisteredClassEntityData {
            dxf_name: "CC_DEVICE".into(),
            cpp_class_name: "CcDevice".into(),
            payload,
            object_ids,
            ..Default::default()
        }),
    })))
    .unwrap();
    DwgWriter::write_to_vec(&d).unwrap()
}

fn native_device(d: &CadDocument) -> &acadrust::entities::UnknownEntity {
    let mut devices = d.entities().filter_map(|e| match e {
        acadrust::entities::EntityType::Unknown(u) if u.dxf_name == "CC_DEVICE" => Some(u),
        _ => None,
    });
    let device = devices.next().unwrap();
    assert!(devices.next().is_none());
    assert!(device.raw_dwg_data.is_some());
    assert_eq!(device.common.graphic_data.as_deref(), Some(&[0x0a, 0, 0x81][..]));
    device
}

#[test]
fn plugin_entity_survives_unrelated_edits_and_rejects_class_substitution() {
    use acadrust::entities::EntityType;
    install();
    let dir = TempDir::new("dwg-plugin");
    let bytes = device(DxfVersion::AC1032, false, 9);
    let path = dir.file("device.dwg", &bytes);
    let read = || DwgReader::from_stream(Cursor::new(fs::read(&path).unwrap())).read().unwrap();
    let initial = read();
    assert!(initial.entities().any(|e| matches!(e, EntityType::Unknown(e) if e.dxf_name == "CC_DEVICE" && e.raw_dwg_data.is_some())));
    let mut previous = bytes;
    for y in [1, 2] {
        let mut s = Session::empty();
        s.execute("open", &json!({"path":path})).unwrap();
        assert!(s.doc().unwrap().read_notes.is_empty(), "{:?}", s.doc().unwrap().read_notes);
        s.execute("line", &json!({"points":[[0,y],[2,y]]})).unwrap();
        s.execute("qsave", &json!({})).unwrap();
        assert!(fs::read(dir.join("device.bak")).unwrap() == previous);
        previous = fs::read(&path).unwrap();
        let saved = read();
        assert_eq!(saved.entities().filter(|e| matches!(e, EntityType::Line(_))).count(), y);
        let c = saved.classes.get_by_name("CC_DEVICE").unwrap();
        assert_eq!((c.dwg_version, c.maintenance_version), (33, 4));
        assert_eq!(c.application_name, "CC_AUTHOR");
        assert_eq!(native_device(&saved), native_device(&initial));
    }
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    s.execute("line", &json!({"points":[[0,3],[2,3]]})).unwrap();
    let foreign = Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    let app = foreign.classes.iter_mut().flatten().find(|tag| tag.code == 3 && tag.value == "CC_AUTHOR").unwrap();
    app.value = "WRONG_PLUGIN".into();
    let backup = fs::read(dir.join("device.bak")).unwrap();
    let err = s.execute("qsave", &json!({})).unwrap_err();
    assert!(err.to_string().contains("application class metadata"), "{err}");
    assert!(s.state().unwrap().is_dirty());
    assert!(fs::read(&path).unwrap() == previous);
    assert!(fs::read(dir.join("device.bak")).unwrap() == backup);
}

#[test]
fn plugin_graphics_only_fallback_never_replaces_the_drawing_or_backup() {
    install();
    for version in cadcraft_io::Version::ALL {
        let source_version = DxfVersion::from_version_string(version.code());
        let dir = TempDir::new("dwg-preview");
        // A dangling hard pointer makes the DXF writer fall back to graphics,
        // silently dropping both the nine private bits and the bad reference.
        let original = device(source_version, true, 9);
        let path = dir.file("opaque.dwg", &original);
        let backup = dir.file("opaque.bak", b"previous backup");
        let copy = dir.path_str("copy.dwg");
        let mut s = Session::empty();
        s.execute("open", &json!({"path":path})).unwrap();
        let doc = s.doc().unwrap();
        assert_eq!(doc.model.len(), 1);
        assert!(doc.read_notes.iter().any(|note| note.contains("plug-in entity data")), "{version:?}: {:?}", doc.read_notes);
        s.execute("line", &json!({"points":[[0,3],[2,3]]})).unwrap();
        for (cmd, args) in [("qsave", json!({})), ("saveas", json!({"path":copy,"version":2018})), ("document.bytes", json!({"format":"dwg"}))] {
            let err = s.execute(cmd, &args).unwrap_err();
            assert!(err.to_string().contains("plug-in entity data"), "{version:?} {cmd}: {err}");
            assert!(s.state().unwrap().is_dirty());
            assert_eq!(s.doc().unwrap().model.len(), 2);
            assert!(fs::read(&path).unwrap() == original);
            assert_eq!(fs::read(&backup).unwrap(), b"previous backup");
            assert!(!dir.join("copy.dwg").exists());
        }
    }
}

#[test]
fn plugin_with_a_genuinely_empty_body_is_not_a_failed_conversion() {
    install();
    for version in cadcraft_io::Version::ALL {
        let original = device(DxfVersion::from_version_string(version.code()), false, 0);
        let drawing = cadcraft_io::read(&original, "empty.dwg").unwrap();
        assert!(drawing.read_notes.is_empty(), "{version:?}: {:?}", drawing.read_notes);
        let opts = cadcraft_io::SaveOptions { version: Some(version), binary: false };
        let (bytes, skipped) = cadcraft_io::write_noted(&drawing, "empty.dwg", &opts).unwrap();
        assert!(skipped.is_empty());
        let saved = DwgReader::from_stream(Cursor::new(bytes)).read().unwrap();
        let initial = DwgReader::from_stream(Cursor::new(&original)).read().unwrap();
        assert_eq!(native_device(&saved), native_device(&initial));
    }
}

fn check_device_file(bytes: &[u8], original: &CadDocument, lines: usize) {
    let actual = DwgReader::from_stream(Cursor::new(bytes)).read().unwrap();
    assert_eq!(actual.version, original.version);
    assert_eq!(native_device(&actual), native_device(original));
    assert_eq!(actual.entities().filter(|e| matches!(e, acadrust::entities::EntityType::Line(_))).count(), lines);
}

#[test]
fn native_plugin_consecutive_saves_undo_redo_external_change_and_rollback() {
    install();
    for version in cadcraft_io::Version::ALL {
        let dir = TempDir::new("native-lifecycle");
        let bytes = device(DxfVersion::from_version_string(version.code()), false, 9);
        let original = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
        let path = dir.file("source.dwg", &bytes);
        let copy = dir.path_str("copy.dwg");
        let mut s = Session::empty();
        s.execute("open", &json!({"path":path})).unwrap();
        let base = s.doc().unwrap().foreign.dwg_source.clone();
        assert_eq!(base.as_ref(), bytes);
        s.execute("line", &json!({"points":[[0,1],[1,1]]})).unwrap();
        s.execute("qsave", &json!({})).unwrap();
        let one = fs::read(&path).unwrap();
        check_device_file(&one, &original, 1);
        s.execute("line", &json!({"points":[[0,2],[1,2]]})).unwrap();
        s.execute("qsave", &json!({})).unwrap();
        check_device_file(&fs::read(&path).unwrap(), &original, 2);
        assert_eq!(fs::read(dir.join("source.bak")).unwrap(), one);
        s.execute("u", &json!({})).unwrap();
        s.execute("qsave", &json!({})).unwrap();
        check_device_file(&fs::read(&path).unwrap(), &original, 1);
        s.execute("redo", &json!({})).unwrap();
        assert!(Arc::ptr_eq(&base, &s.doc().unwrap().foreign.dwg_source));
        let backup = fs::read(dir.join("source.bak")).unwrap();
        let external = device(DxfVersion::AC1032, false, 0);
        fs::write(&path, &external).unwrap();
        assert!(s.execute("qsave", &json!({})).unwrap_err().to_string().contains("changed on disk"));
        let other = if version == cadcraft_io::Version::R2018 { 2013 } else { 2018 };
        assert!(s.execute("saveas", &json!({"path":copy,"version":other})).unwrap_err().to_string().contains("original DWG version"));
        assert!(!dir.join("copy.dwg").exists());
        assert_eq!(s.state().unwrap().path.as_deref(), Some(path.as_str()));
        assert!(s.state().unwrap().is_dirty());
        s.execute("saveas", &json!({"path":copy})).unwrap();
        check_device_file(&fs::read(&copy).unwrap(), &original, 2);
        assert!(!s.state().unwrap().is_dirty());
        s.execute("line", &json!({"points":[[0,3],[1,3]]})).unwrap();
        s.execute("qsave", &json!({})).unwrap();
        check_device_file(&fs::read(&copy).unwrap(), &original, 3);
        assert_eq!(fs::read(&path).unwrap(), external);
        assert_eq!(fs::read(dir.join("source.bak")).unwrap(), backup);
    }
}

#[test]
fn native_xref_resolution_is_not_a_host_edit() {
    install();
    let dir = TempDir::new("native-xref");
    let reference = dir.path_str("wing.dxf");
    let mut x = Session::new();
    x.execute("layer.new", &json!({"name":"Wall"})).unwrap();
    x.execute("line", &json!({"points":[[0,1],[1,1]]})).unwrap();
    x.execute("saveas", &json!({"path":reference})).unwrap();
    let mut host = Session::new();
    host.execute("xattach", &json!({"path":reference})).unwrap();
    let plain = cadcraft_io::write(host.doc().unwrap(), "host.dwg").unwrap();
    let bytes = with_device(DwgReader::from_stream(Cursor::new(plain)).read().unwrap(), false, 9);
    let original = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
    let path = dir.file("host.dwg", &bytes);
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    assert_eq!(s.doc().unwrap().block("wing").unwrap().entities.len(), 1);
    assert!(s.doc().unwrap().layer("wing|Wall").is_some());
    fs::write(&reference, b"changed outside this session").unwrap();
    s.execute("qsave", &json!({})).unwrap();
    assert!(fs::read(&path).unwrap() == bytes);
    s.execute("line", &json!({"points":[[0,2],[1,2]]})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    let saved = fs::read(&path).unwrap();
    check_device_file(&saved, &original, 1);
    let back = cadcraft_io::read(&saved, &path).unwrap();
    let wing = back.block("wing").unwrap();
    assert!(wing.entities.is_empty() && wing.xref_path.as_deref() == Some(reference.as_str()));
    let wing = s.doc_mut().unwrap().blocks.values_mut().find(|b| b.xref_path.is_some()).unwrap();
    Arc::make_mut(wing).xref_path = Some("other.dxf".into());
    assert!(s.execute("qsave", &json!({})).is_err());
    assert!(s.state().unwrap().is_dirty() && fs::read(&path).unwrap() == saved);
}

#[test]
fn native_dxf_loss_is_reported_for_metadata_and_plugin_records() {
    use cadcraft_engine::cmd::file::{DWG_NATIVE_RECORDS, loss_on_save};
    install();
    for bytes in [DwgWriter::write_to_vec(&source("Title")).unwrap(), device(DxfVersion::AC1032, false, 9)] {
        let dir = TempDir::new("native-dxf-loss");
        let path = dir.file("original.dwg", &bytes);
        let target = dir.path_str("converted.dxf");
        let mut s = Session::empty();
        s.execute("open", &json!({"path":path})).unwrap();
        assert_eq!(loss_on_save(&s, &target).get(DWG_NATIVE_RECORDS), Some(&1));
        assert!(!loss_on_save(&s, &path).contains_key(DWG_NATIVE_RECORDS));
        for cmd in ["document.bytes", "export"] {
            let result = s.execute(cmd, &json!({"format":"dxf"})).unwrap();
            assert_eq!(result["notSaved"][DWG_NATIVE_RECORDS], 1);
        }
        let result = s.execute("saveas", &json!({"path":target,"version":2007})).unwrap();
        assert_eq!(result["notSaved"][DWG_NATIVE_RECORDS], 1);
        assert!(cadcraft_io::read_dxf(&fs::read(target).unwrap()).unwrap().foreign.dwg_records.is_empty());
        assert!(fs::read(path).unwrap() == bytes);
    }
}

#[test]
fn native_autosave_after_dxf_conversion_uses_the_source_version_only_for_recovery() {
    use cadcraft_engine::autosave::Autosaver;
    install();
    let dir = TempDir::new("native-dxf-recovery");
    let bytes = device(DxfVersion::AC1032, false, 9);
    let original = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
    let path = dir.file("original.dwg", &bytes);
    let dxf = dir.path_str("converted.dxf");
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    s.execute("saveas", &json!({"path":dxf,"version":2007})).unwrap();
    s.execute("line", &json!({"points":[[1,2],[3,4]]})).unwrap();
    let mut saver = Autosaver::new("22-f");
    assert!(saver.plan(&s, 0., 1, &dir.to_string_lossy()).is_empty());
    let jobs = saver.plan(&s, 61., 1, &dir.to_string_lossy());
    assert_eq!(jobs.len(), 1);
    saver.perform(jobs);
    for _ in 0..3000 {
        saver.reap();
        if !saver.writing() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(saver.failures().collect::<Vec<_>>(), Vec::new());
    let file = saver.files().pop().unwrap();
    check_device_file(&fs::read(&file).unwrap(), &original, 1);
    assert_eq!(s.doc().unwrap().header.str("ACADVER", ""), "AC1021");
    assert_eq!(s.state().unwrap().path.as_deref(), Some(dxf.as_str()));
    assert!(s.state().unwrap().is_dirty());
    let mut recovered = Session::empty();
    recovered.execute("recover", &json!({"path":file,"copy":true})).unwrap();
    assert_eq!(recovered.doc().unwrap().model.len(), 2);
    saver.shutdown();
}

#[test]
fn native_autosave_recovers_the_edited_dwg_without_a_source_path() {
    use cadcraft_engine::autosave::{self, Autosaver};
    install();
    let dir = TempDir::new("native-recover");
    let bytes = device(DxfVersion::AC1015, false, 9);
    let original = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
    let path = dir.file("source.dwg", &bytes);
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    s.execute("line", &json!({"points":[[0,1],[1,1]]})).unwrap();
    let mut saver = Autosaver::new("21-f");
    let previous = autosave::savefilepath();
    autosave::set_savefilepath(&dir.to_string_lossy());
    assert_eq!(saver.save_now(&s), 1);
    for _ in 0..3000 {
        saver.reap();
        if !saver.writing() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    autosave::set_savefilepath(&previous);
    assert_eq!(saver.failures().collect::<Vec<_>>(), Vec::new());
    let file = saver.files().pop().unwrap();
    check_device_file(&fs::read(&file).unwrap(), &original, 1);
    let mut r = Session::empty();
    r.execute("recover", &json!({"path":file,"copy":true})).unwrap();
    assert!(r.state().unwrap().path.is_none());
    r.execute("line", &json!({"points":[[0,2],[1,2]]})).unwrap();
    let copy = dir.path_str("recovered.dwg");
    r.execute("saveas", &json!({"path":copy})).unwrap();
    check_device_file(&fs::read(&copy).unwrap(), &original, 2);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    saver.shutdown();
}

#[test]
fn native_merge_delivery_failure_keeps_the_live_edit_and_prior_identity() {
    install();
    let dir = TempDir::new("native-delivery");
    let bytes = device(DxfVersion::AC1032, false, 9);
    let path = dir.file("draft.dwg", &bytes);
    // The encoder can finish, but the backup path is occupied by a directory.
    fs::create_dir(dir.join("draft.bak")).unwrap();
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    s.execute("line", &json!({"points":[[0,1],[1,1]]})).unwrap();
    let err = s.execute("qsave", &json!({})).unwrap_err();
    assert!(err.to_string().contains("backup"), "{err}");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(s.state().unwrap().path.as_deref(), Some(path.as_str()));
    assert!(s.state().unwrap().is_dirty());
    let copy = dir.path_str("retry.dwg");
    s.execute("saveas", &json!({"path":copy})).unwrap();
    let original = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
    check_device_file(&fs::read(&copy).unwrap(), &original, 1);
}

#[test]
fn direct_dwg_worker_open_qsave_undo_and_dxf_export() {
    install();
    let dir = TempDir::new("direct-dwg");
    let path = dir.path_str("drawing.dwg");
    let mut s = Session::new();
    s.execute("line", &json!({"points":[[0,0],[10,1]]})).unwrap();
    s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
    let original = fs::read(&path).unwrap();
    let d = cadcraft_io::read_desktop(&original, &path, &ReadControl::default()).unwrap();
    assert_eq!(d.model, s.doc().unwrap().model);
    assert!(d.foreign.version.is_none(), "native open must not import a DXF version");
    assert_eq!(cadcraft_io::write(&d, "reopen.dwg").unwrap(), original);
    drop(s);
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    s.execute("line", &json!({"points":[[0,1],[10,2]]})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    let edited = fs::read(&path).unwrap();
    let check = cadcraft_io::read(&edited, "drawing.dwg").unwrap();
    assert!(check.foreign.version.is_none());
    assert_eq!(check.model.len(), 2);
    assert_eq!(fs::read(dir.join("drawing.bak")).unwrap(), original);
    s.execute("u", &json!({})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    s.execute("redo", &json!({})).unwrap();
    s.execute("saveas", &json!({"path":dir.path_str("exchange.dxf")})).unwrap();
    let exchange = cadcraft_io::read_dxf(&fs::read(dir.join("exchange.dxf")).unwrap()).unwrap();
    assert_eq!(exchange.model.len(), 2);
    assert!(exchange.foreign.dwg_source.is_empty() && exchange.foreign.dwg_records.is_empty());
}

#[test]
fn direct_dwg_worker_textedit_and_dxf_exchange() {
    use cadcraft_engine::doc::EntityKind;
    install();
    let dir = TempDir::new("direct-lettering");
    let path = dir.path_str("notes.dwg");
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at":[5,8],"text":"孔径 Ø8","height":2.5,"rotation":25})).unwrap();
    let m =
        s.execute("mtext", &json!({"at":[0,3],"text":"说明\n去毛刺","height":2,"width":24,"justify":"MR","rotation":45,"lineSpacing":1.25})).unwrap();
    s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
    let original = fs::read(&path).unwrap();
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    assert_eq!(edit.doc().unwrap().foreign, s.doc().unwrap().foreign);
    assert_eq!(edit.doc().unwrap().model, s.doc().unwrap().model);
    edit.execute("textedit", &json!({"handle":t["handle"],"text":"孔径 Ø10"})).unwrap();
    edit.execute("textedit", &json!({"handle":m["handle"],"text":"说明\n倒角 1×45°"})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let saved = fs::read(&path).unwrap();
    let d = cadcraft_io::read_desktop(&saved, &path, &ReadControl::default()).unwrap();
    assert!(d.foreign.version.is_none());
    assert_eq!(d.model, edit.doc().unwrap().model);
    assert_eq!(fs::read(dir.join("notes.bak")).unwrap(), original);
    assert_eq!(cadcraft_io::write(&d, "again.dwg").unwrap(), saved);
    edit.execute("saveas", &json!({"path":dir.path_str("notes.dxf")})).unwrap();
    let exchange = cadcraft_io::read_dxf(&fs::read(dir.join("notes.dxf")).unwrap()).unwrap();
    assert!(!exchange.foreign.handles.is_empty(), "the DXF reader records source table handles");
    assert!(exchange.foreign.dwg_source.is_empty() && exchange.foreign.dwg_records.is_empty());
    assert!(exchange.model.iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == "孔径 Ø10")));
    assert!(exchange.model.iter().any(|e| matches!(&e.kind, EntityKind::MText(m) if m.contents == r"说明\P倒角 1×45°")));
}

#[test]
fn direct_dwg_worker_nested_insert_move_undo_and_dxf_exchange() {
    install();
    let dir = TempDir::new("direct-blocks");
    let path = dir.path_str("assembly.dwg");
    let mut s = Session::new();
    let lines = s.execute("line", &json!({"points":[[2,3],[6,3],[6,5]]})).unwrap();
    let part = s.execute("block", &json!({"name":"支架","description":"角件","base":[2,3],"handles":lines["handles"]})).unwrap();
    let copy = s.execute("insert", &json!({"name":"支架","at":[16,3],"scale":[-1,2],"rotation":30})).unwrap();
    s.execute("block", &json!({"name":"Pair","base":[9,3],"handles":[part["insert"],copy["handle"]]})).unwrap();
    let target = s.execute("insert", &json!({"name":"Pair","at":[9,23],"scale":1.25,"rotation":90})).unwrap();
    s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
    let original = fs::read(&path).unwrap();
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    let before = edit.doc().unwrap();
    assert_eq!(before.foreign, s.doc().unwrap().foreign);
    assert_eq!(before.blocks, s.doc().unwrap().blocks);
    assert_eq!(before.model, s.doc().unwrap().model);
    edit.execute("move", &json!({"handles":[target["handle"]],"delta":[7,2]})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let saved = fs::read(&path).unwrap();
    assert_ne!(saved, original);
    assert_eq!(fs::read(dir.join("assembly.bak")).unwrap(), original);
    let d = cadcraft_io::read_desktop(&saved, &path, &ReadControl::default()).unwrap();
    assert_eq!(d.foreign, s.doc().unwrap().foreign);
    assert_eq!(d.model, edit.doc().unwrap().model);
    assert_eq!(d.blocks, s.doc().unwrap().blocks);
    edit.execute("u", &json!({})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    edit.execute("redo", &json!({})).unwrap();
    edit.execute("saveas", &json!({"path":dir.path_str("assembly.dxf")})).unwrap();
    let exchange = cadcraft_io::read_dxf(&fs::read(dir.join("assembly.dxf")).unwrap()).unwrap();
    for name in ["Pair", "支架"] {
        let block = exchange.block(name).unwrap();
        assert_eq!(block.entities.len(), 2);
        assert_eq!(block.base, d.block(name).unwrap().base);
    }
    assert_eq!(exchange.model.len(), 2);
    assert!(exchange.foreign.dwg_source.is_empty() && exchange.foreign.dwg_records.is_empty());
}

#[test]
fn direct_dwg_worker_attedit_keeps_other_instances_and_defaults_independent() {
    use cadcraft_engine::doc::EntityKind;
    install();
    let dir = TempDir::new("direct-attributes");
    let path = dir.path_str("pumps.dwg");
    let mut s = Session::new();
    let outline = s.execute("circle", &json!({"center":[4,4],"radius":4})).unwrap();
    let id = s.execute("attdef", &json!({"at":[0,-2],"tag":"id","prompt":"设备编号","default":"P-00","height":1.5})).unwrap();
    let note = s.execute("attdef", &json!({"at":[0,-5],"tag":"备注","invisible":true})).unwrap();
    let first = s.execute("block", &json!({"name":"水泵","base":[4,4],"handles":[outline["handle"],id["handle"],note["handle"]]})).unwrap();
    s.execute("attedit", &json!({"handle":first["insert"],"values":{"ID":"P-01"}})).unwrap();
    let second = s.execute("insert", &json!({"name":"水泵","at":[30,12],"scale":1.5,"rotation":25,"attribs":{"id":"P-02","备注":"备用"}})).unwrap();
    s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
    let original = fs::read(&path).unwrap();
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    let before = edit.doc().unwrap();
    assert_eq!(before.foreign, s.doc().unwrap().foreign);
    assert_eq!(before.blocks, s.doc().unwrap().blocks);
    assert_eq!(before.model, s.doc().unwrap().model);
    edit.execute("attedit", &json!({"handle":second["handle"],"values":{"ID":"P-03"}})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let saved = fs::read(&path).unwrap();
    assert_ne!(saved, original);
    assert_eq!(fs::read(dir.join("pumps.bak")).unwrap(), original);
    let d = cadcraft_io::read_desktop(&saved, &path, &ReadControl::default()).unwrap();
    assert_eq!(d.foreign, s.doc().unwrap().foreign);
    assert_eq!(d.model, edit.doc().unwrap().model);
    assert_eq!(d.blocks, s.doc().unwrap().blocks);
    let check = |drawing: &cadcraft_engine::doc::Drawing| {
        let block = drawing.block("水泵").unwrap();
        assert!(
            block.entities.iter().any(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag=="ID" && a.text.value=="P-00" && a.prompt=="设备编号"))
        );
        let refs: Vec<_> = drawing
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Insert(i) => Some(i),
                _ => None,
            })
            .collect();
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].attribs[0].text.value, "P-01");
        assert_eq!(refs[1].attribs[0].text.value, "P-03");
        assert_eq!(refs[1].attribs[1].text.value, "备用");
        assert!(refs[1].attribs[1].invisible);
    };
    check(&d);
    edit.execute("u", &json!({})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    edit.execute("redo", &json!({})).unwrap();
    edit.execute("saveas", &json!({"path":dir.path_str("pumps.dxf")})).unwrap();
    let exchange = cadcraft_io::read_dxf(&fs::read(dir.join("pumps.dxf")).unwrap()).unwrap();
    check(&exchange);
    assert!(exchange.foreign.dwg_source.is_empty() && exchange.foreign.dwg_records.is_empty());
}

#[test]
fn direct_dwg_worker_source_revision_and_unverified_rollback() {
    install();
    let dir = TempDir::new("direct-source");
    let mut s = Session::new();
    s.execute("line", &json!({"points":[[0,0],[10,1]]})).unwrap();
    let bytes = cadcraft_io::write(s.doc().unwrap(), "initial.dwg").unwrap();
    let mut doc = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
    doc.version = DxfVersion::AC1027;
    doc.summary_info.title = "诊室 A".into();
    doc.file_dependencies = source("source").file_dependencies;
    let original = DwgWriter::write_to_vec(&doc).unwrap();
    let path = dir.file("drawing.dwg", &original);
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    let d = s.doc().unwrap();
    assert!(d.foreign.version.is_none());
    assert_eq!(d.foreign.dwg_source.as_ref(), original);
    assert!(d.read_notes.is_empty());
    s.execute("line", &json!({"points":[[0,1],[10,2]]})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    let edited = fs::read(&path).unwrap();
    assert!(edited.starts_with(b"AC1027"));
    verify(&edited, &doc);
    assert_eq!(cadcraft_io::read(&edited, &path).unwrap().model.len(), 2);
    assert_eq!(fs::read(dir.join("drawing.bak")).unwrap(), original);
    s.execute("u", &json!({})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);

    let mut extra = original;
    extra.extend_from_slice(b"unmapped section");
    let path = dir.file("guarded.dwg", &extra);
    let backup = dir.file("guarded.bak", b"last good backup");
    let mut s = Session::empty();
    let opened = s.execute("open", &json!({"path":path})).unwrap();
    assert!(opened["warnings"].to_string().contains("cannot verify reconstruction"));
    s.execute("line", &json!({"points":[[0,1],[10,2]]})).unwrap();
    let err = s.execute("qsave", &json!({})).unwrap_err();
    assert!(err.to_string().contains("cannot verify reconstruction"), "{err}");
    assert!(s.state().unwrap().is_dirty());
    assert_eq!(fs::read(&path).unwrap(), extra);
    assert_eq!(fs::read(&backup).unwrap(), b"last good backup");
}

#[test]
fn direct_dwg_worker_named_style_linetype_revision_and_export() {
    use cadcraft_engine::doc::EntityKind;
    install();
    let dir = TempDir::new("direct-styles");
    let mut s = Session::new();
    s.execute("style", &json!({"name":"工程字","font":"simplex.shx","bigFont":"hztxt.shx","widthFactor":0.8})).unwrap();
    s.execute("text", &json!({"at":[5,8],"text":"设备间","height":3.5})).unwrap();
    s.execute("linetype", &json!({"load":"DASHED","current":"DASHED"})).unwrap();
    s.execute("line", &json!({"points":[[0,0],[10,1]]})).unwrap();
    let bytes = cadcraft_io::write(s.doc().unwrap(), "initial.dwg").unwrap();
    let mut native = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
    assert_eq!(native.text_styles.get("工程字").unwrap().big_font_file, "hztxt.shx");
    native.version = DxfVersion::AC1027;
    native.summary_info.title = "施工图".into();
    let original = DwgWriter::write_to_vec(&native).unwrap();
    let path = dir.file("styles.dwg", &original);
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    let d = edit.doc().unwrap();
    assert!(d.foreign.version.is_none());
    assert_eq!(d.foreign.dwg_source.as_ref(), original);
    assert_eq!(d.model, s.doc().unwrap().model);
    assert_eq!(d.linetypes, s.doc().unwrap().linetypes);
    assert!(d.model.iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.style == "工程字")));
    assert!(d.model.iter().any(|e| e.common.linetype == "DASHED"));
    edit.execute("style", &json!({"name":"工程字","widthFactor":0.95})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let edited = fs::read(&path).unwrap();
    assert!(edited.starts_with(b"AC1027"));
    verify(&edited, &native);
    let reopened = cadcraft_io::read(&edited, &path).unwrap();
    assert_eq!(reopened.text_style("工程字").unwrap().width_factor, 0.95);
    assert_eq!(reopened.header.str("CELTYPE", ""), "DASHED");
    assert_eq!(fs::read(dir.join("styles.bak")).unwrap(), original);
    edit.execute("u", &json!({})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    let exchange = cadcraft_io::read_dxf(&cadcraft_io::write(&reopened, "export.dxf").unwrap()).unwrap();
    assert_eq!(exchange.text_style("工程字").unwrap().big_font, "hztxt.shx");
    assert!(exchange.linetype("DASHED").is_some());
    assert!(exchange.foreign.dwg_source.is_empty() && exchange.foreign.dwg_records.is_empty());
}

#[test]
fn direct_dwg_worker_hatch_island_edit_and_exchange() {
    use cadcraft_engine::doc::EntityKind;
    install();
    let dir = TempDir::new("hatch-dwg");
    let path = dir.path_str("island.dwg");
    let mut s = Session::new();
    for r in [16, 6] {
        s.execute("circle", &json!({"center":[0,0],"radius":r})).unwrap();
    }
    s.execute("hatch", &json!({"handles":["100","101"],"pattern":"ANSI31","associative":false})).unwrap();
    s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
    let original = fs::read(&path).unwrap();
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    assert!(edit.doc().unwrap().foreign.version.is_none());
    assert_eq!(edit.doc().unwrap().model, s.doc().unwrap().model);
    edit.execute("hatchedit", &json!({"handles":["102"],"scale":2.5,"angle":15})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let back = cadcraft_io::read(&fs::read(&path).unwrap(), &path).unwrap();
    assert!(back.foreign.version.is_none());
    assert!(back.model.iter().any(|e| matches!(&e.kind,EntityKind::Hatch(h) if h.scale==2.5 && h.loops.len()==2 && !h.loops[1].outer)));
    let dxf = cadcraft_io::read_dxf(&cadcraft_io::write(&back, "exchange.dxf").unwrap()).unwrap();
    assert!(dxf.model.iter().any(|e| matches!(&e.kind,EntityKind::Hatch(h) if h.loops.len()==2)));
    edit.execute("u", &json!({})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn direct_dwg_worker_dimension_style_edit_and_exchange() {
    use cadcraft_engine::doc::EntityKind;
    install();
    let dir = TempDir::new("dimensions-dwg");
    let path = dir.path_str("dims.dwg");
    let mut s = Session::new();
    s.execute("dimstyle", &json!({"name":"详图","DIMTXT":3.5,"DIMASZ":2.0,"DIMDEC":1})).unwrap();
    s.execute("dimlinear", &json!({"p1":[0,0],"p2":[40,0],"at":[20,5],"text":"宽 <>"})).unwrap();
    s.execute("dimaligned", &json!({"p1":[50,0],"p2":[53,4],"at":[55,3]})).unwrap();
    s.execute("dimradius", &json!({"center":[70,0],"point":[74,3]})).unwrap();
    s.execute("dimdiameter", &json!({"center":[90,0],"point":[95,0]})).unwrap();
    s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
    let original = fs::read(&path).unwrap();
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    assert!(edit.doc().unwrap().foreign.version.is_none());
    assert_eq!(edit.doc().unwrap().model, s.doc().unwrap().model);
    edit.execute("dimstyle", &json!({"name":"详图","DIMTXT":4.5})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let back = cadcraft_io::read(&fs::read(&path).unwrap(), &path).unwrap();
    assert!(back.foreign.version.is_none());
    assert_eq!(back.dim_style("详图").unwrap().text_height, 4.5);
    let dxf = cadcraft_io::read_dxf(&cadcraft_io::write(&back, "dims.dxf").unwrap()).unwrap();
    assert_eq!(dxf.model.iter().filter(|e| matches!(&e.kind,EntityKind::Dimension(dm) if dm.style=="详图")).count(), 4);
    edit.execute("u", &json!({})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn direct_dwg_worker_curves_move_and_exchange() {
    use cadcraft_engine::doc::EntityKind;
    install();
    let dir = TempDir::new("curves-dwg");
    let path = dir.path_str("curves.dwg");
    let mut s = Session::new();
    s.execute("ellipse", &json!({"center":[10,10],"major":[8,1],"ratio":0.6})).unwrap();
    s.execute("spline", &json!({"control":[[0,0],[4,2],[8,1],[9,0]]})).unwrap();
    s.execute("3dpoly", &json!({"points":[[0,0,1],[1,2,3],[2,4,0]]})).unwrap();
    s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
    let original = fs::read(&path).unwrap();
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    assert!(edit.doc().unwrap().foreign.version.is_none());
    assert_eq!(edit.doc().unwrap().model, s.doc().unwrap().model);
    edit.execute("move", &json!({"handles":["100","101","102"],"delta":[2,1]})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let back = cadcraft_io::read(&fs::read(&path).unwrap(), &path).unwrap();
    assert!(back.foreign.version.is_none());
    assert_eq!(back.model, edit.doc().unwrap().model);
    let dxf = cadcraft_io::read_dxf(&cadcraft_io::write(&back, "curves.dxf").unwrap()).unwrap();
    assert!(dxf.model.iter().any(|e| matches!(&e.kind,EntityKind::Polyline3d(p) if p.points[1].z==3.)));
    edit.execute("u", &json!({})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn direct_dwg_worker_sheet_owners_and_rename() {
    use cadcraft_engine::doc::EntityKind;
    install();
    let dir = TempDir::new("layouts-dwg");
    let path = dir.path_str("layouts.dwg");
    let mut s = Session::new();
    s.execute("circle", &json!({"center":[0,0],"radius":5})).unwrap();
    s.execute("mview", &json!({"layout":"Layout1","p1":[5,5],"p2":[80,60]})).unwrap();
    s.execute("layout.set", &json!({"name":"Layout2"})).unwrap();
    s.execute("line", &json!({"points":[[0,0],[100,0]]})).unwrap();
    s.execute("layout.set", &json!({"name":"Model"})).unwrap();
    s.execute("layout.new", &json!({"name":"局部","window":[[-6,-6],[6,6]]})).unwrap();
    s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
    let original = fs::read(&path).unwrap();
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    assert!(edit.doc().unwrap().foreign.version.is_none());
    assert_eq!(edit.doc().unwrap().layouts, s.doc().unwrap().layouts);
    edit.execute("layout.rename", &json!({"from":"Layout2","to":"图框"})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let back = cadcraft_io::read(&fs::read(&path).unwrap(), &path).unwrap();
    assert!(back.foreign.version.is_none());
    assert_eq!(back.layouts, edit.doc().unwrap().layouts);
    assert!(back.layout("图框").unwrap().entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(_))));
    let dxf = cadcraft_io::read_dxf(&cadcraft_io::write(&back, "layouts.dxf").unwrap()).unwrap();
    assert!(dxf.layout("局部").unwrap().entities.iter().any(|e| matches!(&e.kind,EntityKind::Viewport(v) if !v.is_sheet())));
    edit.execute("u", &json!({})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn direct_dwg_worker_bare_engineering_source_edit_and_rollback() {
    use acadrust::entities::{EntityType, Line};
    install();
    let dir = TempDir::new("plain-dwg");
    let mut doc = CadDocument::with_version(DxfVersion::AC1027);
    doc.header.insertion_units = 6;
    doc.header.model_space_limits_max = acadrust::types::Vector2::new(900., 600.);
    doc.summary_info.title = "现场测量".into();
    let handle = doc.add_entity(EntityType::Line(Line::from_coords(0., 0., 0., 10., 5., 0.))).unwrap();
    let original = DwgWriter::write_to_vec(&doc).unwrap();
    let path = dir.file("survey.dwg", &original);
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    let d = edit.doc().unwrap();
    assert!(d.foreign.version.is_none());
    assert_eq!(d.foreign.dwg_source.as_ref(), original);
    assert!(d.read_notes.is_empty());
    assert_eq!(d.header.i64("INSUNITS", 0), 6);
    edit.execute("move", &json!({"handles":[format!("{:X}",handle.value())],"delta":[2,1]})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let saved = fs::read(&path).unwrap();
    assert!(saved.starts_with(b"AC1027"));
    verify(&saved, &doc);
    let back = cadcraft_io::read(&saved, &path).unwrap();
    assert_eq!(back.model, edit.doc().unwrap().model);
    assert_eq!(back.foreign.dwg_source.as_ref(), saved);
    assert_eq!(fs::read(dir.join("survey.bak")).unwrap(), original);
    edit.execute("u", &json!({})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    edit.execute("layout.new", &json!({"name":"New sheet","viewport":false})).unwrap();
    let backup = fs::read(dir.join("survey.bak")).unwrap();
    assert!(edit.execute("qsave", &json!({})).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read(dir.join("survey.bak")).unwrap(), backup);
}

#[test]
fn direct_dwg_worker_linked_edits_restore_source_and_redo() {
    use cadcraft_engine::doc::EntityKind;
    install();
    let dir = TempDir::new("linked-dwg");
    for gradient in [false, true] {
        let path = dir.path_str(if gradient { "gradient.dwg" } else { "links.dwg" });
        let mut s = Session::new();
        if gradient {
            s.execute("circle", &json!({"center":[0,0],"radius":12})).unwrap();
            s.execute("gradient", &json!({"handles":["100"],"name":"CYLINDER","angle":20,"color1":"#203080","color2":"#80CCFF"})).unwrap();
        } else {
            s.execute("line", &json!({"points":[[0,0],[12,0]]})).unwrap();
            s.execute("dimaligned", &json!({"p1":[0,0],"p2":[12,0],"at":[5,2]})).unwrap();
        }
        s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
        let original = fs::read(&path).unwrap();
        let mut edit = Session::empty();
        edit.execute("open", &json!({"path":path})).unwrap();
        assert!(edit.doc().unwrap().foreign.version.is_none(), "native: {path}");
        assert_eq!(edit.doc().unwrap().model, s.doc().unwrap().model);
        edit.execute("move", &json!({"handles":["100"],"delta":[5,3]})).unwrap();
        edit.execute("qsave", &json!({})).unwrap();
        let changed = fs::read(&path).unwrap();
        let back = cadcraft_io::read(&changed, &path).unwrap();
        assert!(back.foreign.version.is_none(), "native after move: {path}");
        assert_eq!(back.model, edit.doc().unwrap().model);
        if gradient {
            assert!(back.model.iter().any(
                |e| matches!(&e.kind,EntityKind::Hatch(h) if h.associative && h.gradient.is_some() && h.loops[0].vertices.iter().all(|v|v.p.y==3.))
            ));
        } else {
            assert!(back.model.iter().any(|e| matches!(&e.kind,EntityKind::Dimension(d) if d.assoc.len()==2 && d.p13.x==5. && d.p14.x==17.)));
        }
        edit.execute("u", &json!({})).unwrap();
        edit.execute("qsave", &json!({})).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        edit.execute("redo", &json!({})).unwrap();
        edit.execute("qsave", &json!({})).unwrap();
        assert_eq!(fs::read(&path).unwrap(), changed);
    }
}

#[test]
fn direct_dwg_worker_clipped_sheet_and_fit_geometry() {
    use cadcraft_engine::doc::EntityKind;
    install();
    let dir = TempDir::new("clip-dwg");
    let path = dir.path_str("clip.dwg");
    let mut s = Session::new();
    s.execute("spline", &json!({"fit":[[0,0],[2,4],[5,1],[9,4]]})).unwrap();
    s.execute("dimangular", &json!({"vertex":[20,0],"p1":[25,0],"p2":[20,5],"at":[23,3]})).unwrap();
    s.execute("dimordinate", &json!({"feature":[32,4],"leader":[32,12]})).unwrap();
    s.execute("mview", &json!({"layout":"Layout1","p1":[5,5],"p2":[85,65]})).unwrap();
    s.execute("vpclip", &json!({"layout":"Layout1","handle":"103","points":[[5,5],[85,5],[85,40],[55,65],[5,65]]})).unwrap();
    s.execute("vplayer", &json!({"layout":"Layout1","handle":"103","freeze":["Defpoints"]})).unwrap();
    s.execute("pagesetup", &json!({"layout":"Layout1","paper":"ISO A3","margins":[3,4,5,6],"landscape":false})).unwrap();
    s.execute("saveas", &json!({"path":path,"version":2018})).unwrap();
    let back = cadcraft_io::read(&fs::read(&path).unwrap(), &path).unwrap();
    assert!(back.foreign.version.is_none());
    assert_eq!(back.model, s.doc().unwrap().model);
    assert_eq!(back.layouts, s.doc().unwrap().layouts);
    assert!(back.layouts[0].entities.iter().any(|e| matches!(&e.kind,EntityKind::Viewport(v) if v.clip.is_some() && v.frozen_layers==["Defpoints"])));
}

#[test]
fn direct_dwg_worker_sheet_profiles_and_native_corpus_gate() {
    use acadrust::{
        entities::{EntityType, Line},
        objects::ObjectType,
    };
    use std::process::Command;
    install();
    let dir = TempDir::new("dwg-admission");
    let mut doc = CadDocument::with_version(DxfVersion::AC1027);
    doc.add_layout("二层").unwrap();
    for e in doc.entities_mut() {
        e.common_mut().entity_mode = Some(0);
    }
    let h = doc.add_entity(EntityType::Line(Line::from_coords(0., 0., 0., 14., 7., 0.))).unwrap();
    doc.summary_info.title = "Two sheets".into();
    let original = DwgWriter::write_to_vec(&doc).unwrap();
    let path = dir.file("two.dwg", &original);
    let mut edit = Session::empty();
    edit.execute("open", &json!({"path":path})).unwrap();
    let d = edit.doc().unwrap();
    assert_eq!(d.foreign.dwg_source.as_ref(), original);
    assert_eq!(d.layouts[1].name, "二层");
    edit.execute("move", &json!({"handles":[format!("{:X}",h.value())],"delta":[3,4]})).unwrap();
    edit.execute("qsave", &json!({})).unwrap();
    let saved = fs::read(&path).unwrap();
    assert_ne!(saved, original);
    assert!(saved.starts_with(b"AC1027"));
    verify(&saved, &doc);
    let back = cadcraft_io::read(&saved, &path).unwrap();
    assert_eq!(back.model, edit.doc().unwrap().model);
    assert_eq!(back.layouts, edit.doc().unwrap().layouts);
    assert_eq!(back.foreign.dwg_source.as_ref(), saved);
    let run = |success| {
        let output = Command::new(env!("CARGO_BIN_EXE_cadcraft-cli"))
            .arg("roundtrip")
            .arg(&*dir)
            .args(["--same-format", "--no-census", "--require-native-dwg"])
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice::<serde_json::Value>(&fs::read(dir.join("report/report.json")).unwrap()).unwrap()
    };
    let ok = run(true);
    assert_eq!(ok["dwgAdmissions"]["native-source / source-exact"], 1);
    assert_eq!(ok["files"][0]["dwgEditProbe"], "ltscale-verified");
    assert_eq!(ok["files"][0]["routes"][0]["dwgReopenAdmission"], "source-exact");
    let mut tail = saved;
    tail.extend_from_slice(b"protected suffix");
    dir.file("trailing.dwg", &tail);
    for o in doc.objects.values_mut() {
        if let ObjectType::Layout(l) = o
            && l.name == "二层"
        {
            l.plot_printer_name = "external-printer".into();
        }
    }
    dir.file("device.dwg", DwgWriter::write_to_vec(&doc).unwrap());
    let rejected = run(false);
    assert_eq!(rejected["dwgAdmissions"]["native-source / source-view-only"], 1);
    assert_eq!(rejected["dwgAdmissions"]["compatibility / template"], 1);
    assert_eq!(rejected["dwgAdmissions"]["native-source / source-exact"], 1);
    assert_eq!(fs::read(dir.join("trailing.dwg")).unwrap(), tail);
}

#[test]
fn direct_dwg_worker_retained_database_preserves_original_and_backup_on_rejected_save() {
    use acadrust::{
        Handle,
        entities::{EntityType, Line},
    };
    install();
    let dir = TempDir::new("dwg-database");
    let mut doc = CadDocument::with_version(DxfVersion::AC1027);
    doc.header.polyline_width = 0.625;
    doc.ensure_subdictionary("SITE_RECORDS");
    doc.summary_info.title = "Site".into();
    for id in [0x701, 0x141] {
        let mut line = Line::from_coords(0., 2., 0., 16., 3., 0.);
        line.common.handle = Handle::new(id);
        doc.add_entity(EntityType::Line(line)).unwrap();
    }
    let source = DwgWriter::write_to_vec(&doc).unwrap();
    let before = DwgReader::from_stream(Cursor::new(&source)).read().unwrap();
    let path = dir.file("site.dwg", &source);
    let mut s = Session::empty();
    s.execute("open", &json!({"path":path})).unwrap();
    assert_eq!(s.doc().unwrap().foreign.dwg_records.as_ref(), b"database-plain-v1");
    s.execute("move", &json!({"handles":["701"],"delta":[3,4]})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    let edited = fs::read(&path).unwrap();
    let saved = DwgReader::from_stream(Cursor::new(&edited)).read().unwrap();
    assert_eq!(saved.version, before.version);
    assert_eq!(saved.objects, before.objects);
    assert_eq!(saved.block_records, before.block_records);
    assert_eq!(saved.header.polyline_width, 0.625);
    assert_eq!(saved.get_entity(Handle::new(0x141)), before.get_entity(Handle::new(0x141)));
    assert!(matches!(saved.get_entity(Handle::new(0x701)),Some(EntityType::Line(l)) if l.start.x==3. && l.start.y==6.));
    s.execute("line", &json!({"points":[[0,0],[1,1]]})).unwrap();
    assert!(s.execute("qsave", &json!({})).is_err());
    assert!(s.state().unwrap().is_dirty());
    assert_eq!(fs::read(&path).unwrap(), edited);
    assert_eq!(fs::read(dir.join("site.bak")).unwrap(), source);
    s.execute("u", &json!({})).unwrap();
    s.execute("u", &json!({})).unwrap();
    s.execute("qsave", &json!({})).unwrap();
    assert_eq!(fs::read(&path).unwrap(), source);
}
