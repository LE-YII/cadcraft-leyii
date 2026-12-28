//! What a DXF before 2007 leaves out for its proxies' string streams, counted by the real DXF
//! writer (#3229): only what 2007 would keep, from the drawing the command writes. In its own
//! test binary because it installs the real io hooks for the whole process.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, SaveAs, set_io, set_proxies_lost, set_write_as};
use cadcraft_engine::doc::Drawing;
use serde_json::{Value, json};
#[path = "support/temp_dir.rs"]
mod temp_dir;

use temp_dir::TempDir;

/// The real reader and writer, and the real proxy-loss count.
fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        assert!(set_io(IoHooks {
            read: |b, name| {
                let mut d = cadcraft_io::read(b, name).map_err(|e| e.to_string())?;
                // Inject readback faults after decoding: a count-only test would pass.
                let fault = match std::path::Path::new(name).file_name().and_then(|s| s.to_str()) {
                    Some("changed-proxy.dwg") => Some(("ACAD_PROXY_OBJECT", 310, "FFFF")),
                    Some("changed-target.dwg") => Some(("ACAD_PROXY_OBJECT", 340, "0")),
                    Some("changed-owner.dwg") => Some(("ACAD_PROXY_OBJECT", 330, "30")),
                    Some("changed-kind.dwg") => {
                        let obj = std::sync::Arc::make_mut(&mut d.foreign).objects.iter_mut().find(|o| o.kind == "ACAD_PROXY_OBJECT").unwrap();
                        obj.tags.iter_mut().find(|t| t.code == 340).unwrap().code = 330;
                        None
                    }
                    Some("changed-style.dwg") => Some(("VISUALSTYLE", 2, "Different")),
                    Some("competing.dwg") => {
                        // Another writer creates the chosen name during verification.
                        std::fs::write(name, b"other drawing").unwrap();
                        None
                    }
                    Some("warning.dwg") => {
                        d.read_notes.push("incomplete drawing".into());
                        None
                    }
                    _ => None,
                };
                if let Some((kind, code, value)) = fault {
                    let o = std::sync::Arc::make_mut(&mut d.foreign).objects.iter_mut().find(|o| o.kind == kind).unwrap();
                    o.tags.iter_mut().find(|t| t.code == code).unwrap().value = value.into();
                }
                Ok(d)
            },
            write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
            plot: None,
        }));
        assert!(set_write_as(|d, name, o: &SaveAs| {
            cadcraft_io::write_with(d, name, &cadcraft_io::SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string())
        }));
        assert!(set_proxies_lost(cadcraft_io::proxies_lost));
        assert!(cadcraft_engine::cmd::file::set_dwg_compat_lost(cadcraft_io::dwg_compat_lost));
        assert!(cadcraft_engine::cmd::file::set_dxf_compat_lost(cadcraft_io::dxf_compat_lost));
        assert!(cadcraft_engine::cmd::file::set_dwg_notes(cadcraft_io::dwg_notes));
    });
}

/// A proxy entity of class 500 (WIDGETX) in `owner`, with a string stream of `strings` bytes.
fn proxy(handle: &str, owner: &str, strings: &str, class: &str) -> Vec<(String, String)> {
    let p = |c: &str, v: &str| (c.to_string(), v.to_string());
    vec![
        p("0", "ACAD_PROXY_ENTITY"),
        p("5", handle),
        p("330", owner),
        p("100", "AcDbEntity"),
        p("8", "0"),
        p("100", "AcDbProxyEntity"),
        p("90", "498"),
        p("91", class),
        p("95", "393245"),
        p("70", "0"),
        p("162", strings),
        p("161", "16"),
        p("310", "AABB"),
    ]
}

fn pairs(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    lines.chunks(2).map(|c| (c[0].trim().to_string(), c.get(1).map_or(String::new(), |v| v.trim().to_string()))).collect()
}

/// A drawing with `$ACADVER` `acadver` read from a DXF holding the class WIDGETX and, in model
/// space, the proxies `entities` gives (each from the model space block record's handle).
fn drawing(acadver: &str, entities: impl Fn(&str) -> Vec<Vec<(String, String)>>) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.header.set_str("ACADVER", "AC1024");
    let text = String::from_utf8(cadcraft_io::write(&d, "p.dxf").unwrap()).unwrap();
    let mut p = pairs(&text);
    let g = |c: &str, v: &str| (c.to_string(), v.to_string());
    let classes = p.iter().position(|q| q.0 == "2" && q.1 == "CLASSES").unwrap() + 1;
    let class =
        [g("0", "CLASS"), g("1", "WIDGETX"), g("2", "AcDbWidgetX"), g("3", "ObjectDBX Classes"), g("90", "4095"), g("280", "0"), g("281", "1")];
    p.splice(classes..classes, class);
    // The model space block record: the owner of model space entities.
    let record_end = |i: usize| i + 1 + p[i + 1..].iter().position(|q| q.0 == "0").unwrap_or(p.len() - i - 1);
    let ms = (0..p.len())
        .filter(|&i| p[i].0 == "0" && p[i].1 == "BLOCK_RECORD")
        .find(|&i| p[i..record_end(i)].iter().any(|q| q.0 == "2" && q.1.eq_ignore_ascii_case("*Model_Space")))
        .unwrap();
    let owner = p[ms..].iter().find(|q| q.0 == "5").unwrap().1.clone();
    let ents = p.iter().position(|q| q.0 == "2" && q.1 == "ENTITIES").unwrap();
    let end = ents + p[ents..].iter().position(|q| q.0 == "0" && q.1 == "ENDSEC").unwrap();
    p.splice(end..end, entities(&owner).into_iter().flatten());
    let bytes: String = p.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect();
    let mut d = cadcraft_io::read(bytes.as_bytes(), "p.dxf").unwrap();
    d.header.set_str("ACADVER", acadver);
    d
}

/// Two proxies with string streams, one whose class number names no class (no version writes
/// it), and one without: before 2007 only the first one is lost to the string stream.
fn three_proxies(owner: &str) -> Vec<Vec<(String, String)>> {
    vec![proxy("AAA1", owner, "8", "500"), proxy("AAA2", owner, "8", "777"), proxy("AAA3", owner, "0", "500")]
}

fn not_saved(r: &Value) -> Value {
    r.get("notSaved").cloned().unwrap_or(Value::Null)
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[path = "support/legacy_dwg.rs"]
mod legacy_dwg;

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn legacy_drawing(proxies: usize, styles: usize) -> Drawing {
    legacy_dwg::drawing(cadcraft_io::Version::R2007, proxies, styles)
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn checked_dwg_copy_preserves_the_legacy_mix_across_two_saves() {
    use cadcraft_engine::cmd::file::loss_on_save;
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("checked-dwg");
    let original = dir.file("old.dwg", b"untouched");
    let source = legacy_drawing(439, 26);
    let (_, omissions) = cadcraft_io::write_noted(&source, "old.dwg", &Default::default()).unwrap();
    assert!(omissions.is_empty(), "{omissions:?}");
    for version in [2013, 2018] {
        let mut s = Session::empty();
        s.protect_drawings = true;
        s.open_drawing(source.clone(), "old.dwg", Some(original.clone()));
        assert_eq!(loss_on_save(&s, &original), omissions);
        let path = dir.path_str(&format!("copy-{version}.dwg"));
        let r = s.execute("saveas", &json!({"path":path,"version":version,"checkedDwgCopy":true})).unwrap();
        assert_eq!(r["checkedDwgCopy"], true);
        assert_eq!(not_saved(&r), Value::Null);
        assert_eq!(s.state().unwrap().path.as_deref(), Some(path.as_str()));
        for pass in 0..2 {
            let bytes = std::fs::read(&path).unwrap();
            let back = cadcraft_io::read(&bytes, &path).unwrap();
            assert!(back.read_notes.is_empty());
            let proxies: Vec<_> = back.foreign.objects.iter().filter(|o| o.kind == "ACAD_PROXY_OBJECT").collect();
            assert_eq!(proxies.len(), 439);
            let line = back.model.iter().find(|e| matches!(e.kind, cadcraft_engine::doc::EntityKind::Line(_))).unwrap().handle.hex();
            for o in &proxies {
                assert_eq!(back.foreign.proxy_class(&o.tags), Some("CUSTOMOBJECT"));
                assert!(o.tags.iter().any(|t| t.code == 340 && t.value == line));
            }
            let payloads: std::collections::BTreeSet<_> =
                proxies.iter().map(|o| o.tags.iter().find(|t| t.code == 310).unwrap().value.clone()).collect();
            assert_eq!(payloads, (0..439).map(|i| format!("{i:04X}")).collect());
            let styles: Vec<_> = back.foreign.objects.iter().filter(|o| o.kind == "VISUALSTYLE").collect();
            assert_eq!(styles.len(), 26);
            for o in styles {
                assert!(o.tags.iter().any(|t| t.code == 40 && t.value.parse::<f64>() == Ok(0.5)));
            }
            if pass == 0 {
                s = Session::empty();
                s.protect_drawings = true;
                s.open_drawing(back, "copy.dwg", Some(path.clone()));
                s.execute("line", &json!({"points":[[0,1],[2,3]]})).unwrap();
                s.execute("qsave", &json!({})).unwrap();
            }
        }
        assert_eq!(std::fs::read(&original).unwrap(), b"untouched");
    }
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn legacy_qsave_keeps_the_version_and_rejects_a_broken_reference_before_writing() {
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("legacy-qsave");
    let path = dir.file("source.dwg", b"untouched");
    let mut s = Session::empty();
    s.open_drawing(legacy_drawing(439, 26), "source.dwg", Some(path.clone()));
    assert!(cadcraft_engine::cmd::file::loss_on_save(&s, &path).is_empty());
    s.execute("line", &json!({"points":[[0,1],[2,3]]})).unwrap();
    let r = s.execute("qsave", &json!({})).unwrap();
    assert_eq!(not_saved(&r), Value::Null);
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"AC1021"));
    let back = cadcraft_io::read(&bytes, &path).unwrap();
    assert_eq!(back.foreign.objects.iter().filter(|o| o.kind == "ACAD_PROXY_OBJECT").count(), 439);
    assert_eq!(back.foreign.objects.iter().filter(|o| o.kind == "VISUALSTYLE").count(), 26);
    let f = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    let obj = f.objects.iter_mut().find(|o| o.kind == "ACAD_PROXY_OBJECT").unwrap();
    obj.tags.iter_mut().find(|t| t.code == 340).unwrap().value = "FFFFF".into();
    assert!(s.execute("qsave", &json!({})).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn legacy_unsafe_classes_are_counted_once_before_and_after_writing() {
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    for case in ["duplicate", "missing", "wrong-kind", "blank", "conversion", "strings"] {
        let mut d = legacy_drawing(1, 0);
        let f = std::sync::Arc::make_mut(&mut d.foreign);
        match case {
            "duplicate" => {
                f.class_order.push(f.class_order[0].clone());
                let mut other = f.classes[0].clone();
                other.iter_mut().find(|t| t.code == 2).unwrap().value = "OtherClass".into();
                f.classes.push(other);
            }
            "missing" => f.class_order.clear(),
            "wrong-kind" => f.classes[0].iter_mut().find(|t| t.code == 281).unwrap().value = "1".into(),
            "blank" => f.classes[0].iter_mut().find(|t| t.code == 2).unwrap().value.clear(),
            "conversion" => f.version = Some("AC1024".into()),
            _ => {
                f.version = Some("AC1018".into());
                d.header.set_str("ACADVER", "AC1018");
                let o = f.objects.iter_mut().find(|o| o.kind == "ACAD_PROXY_OBJECT").unwrap();
                o.tags.push(cadcraft_engine::doc::RawTag { code: 96, value: "5".into() });
            }
        }
        let (_, report) = cadcraft_io::write_noted(&d, "old.dwg", &Default::default()).unwrap();
        assert_eq!(json!(report), json!({"ACAD_PROXY_OBJECT":1}), "{case}");
        let mut s = Session::empty();
        s.open_drawing(d, "old.dwg", None);
        assert_eq!(cadcraft_engine::cmd::file::loss_on_save(&s, "old.dwg"), report, "{case}");
    }
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn checked_dwg_copy_refuses_an_existing_target_and_a_missing_class() {
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("refused-dwg");
    let original = dir.file("original.dwg", b"original");
    let mut s = Session::empty();
    s.open_drawing(legacy_drawing(1, 1), "original.dwg", Some(original.clone()));
    let competing = dir.path_str("competing.dwg");
    assert!(s.execute("saveas", &json!({"path":competing,"version":2018,"checkedDwgCopy":true})).is_err());
    assert_eq!(std::fs::read(&competing).unwrap(), b"other drawing");
    let target = dir.path_str("new.dwg");
    for params in
        [json!({"path":original,"version":2018}), json!({"path":target,"version":2007}), json!({"path":dir.path_str("new.dxf"),"version":2018})]
    {
        let mut p = params;
        p["checkedDwgCopy"] = json!(true);
        assert!(s.execute("saveas", &p).is_err());
    }
    std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign).class_order.clear();
    let before = s.state().unwrap().doc.clone();
    assert!(s.execute("saveas", &json!({"path":target,"version":2018,"checkedDwgCopy":true})).is_err());
    assert!(std::sync::Arc::ptr_eq(&before, &s.state().unwrap().doc));
    assert_eq!(s.state().unwrap().path.as_deref(), Some(original.as_str()));
    assert_eq!(std::fs::read(&original).unwrap(), b"original");
    assert!(!dir.join("new.dwg").exists());
    assert!(!dir.join("new.dxf").exists());
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn checked_dwg_copy_stops_before_publishing_changed_data() {
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("changed-dwg");
    let original = dir.file("original.dwg", b"original");
    let mut s = Session::empty();
    s.open_drawing(legacy_drawing(1, 1), "original.dwg", Some(original.clone()));
    s.execute("line", &json!({"points":[[2,3],[7,8]]})).unwrap();
    let before = s.state().unwrap().doc.clone();
    for name in ["changed-proxy.dwg", "changed-target.dwg", "changed-owner.dwg", "changed-kind.dwg", "changed-style.dwg", "warning.dwg"] {
        let target = dir.path_str(name);
        let err = s.execute("saveas", &json!({"path":target,"version":2018,"checkedDwgCopy":true})).unwrap_err();
        assert!(err.to_string().contains(if name == "warning.dwg" { "warnings" } else { "changed on DWG readback" }), "{err}");
        assert!(!dir.join(name).exists());
        let st = s.state().unwrap();
        assert!(st.is_dirty());
        assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
        assert_eq!(st.path.as_deref(), Some(original.as_str()));
    }
    assert_eq!(std::fs::read(&original).unwrap(), b"original");
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn checked_dwg_copy_accepts_a_remapped_pointer_between_named_proxies() {
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("linked-copy");
    let mut d = legacy_drawing(2, 0);
    let obj = std::sync::Arc::make_mut(&mut d.foreign).objects.iter_mut().find(|o| o.handle.0 == 0x100).unwrap();
    obj.tags.iter_mut().find(|t| t.code == 340).unwrap().value = "101".into();
    let mut s = Session::empty();
    s.open_drawing(d, "source.dwg", None);
    let target = dir.path_str("linked.dwg");
    s.execute("saveas", &json!({"path":target,"version":2018,"checkedDwgCopy":true})).unwrap();
    let back = cadcraft_io::read(&std::fs::read(&target).unwrap(), &target).unwrap();
    let named = |key| back.foreign.dictionary.iter().find(|(k, _)| k == key).unwrap().1;
    let first = back.foreign.objects.iter().find(|o| o.handle == named("Probe0")).unwrap();
    assert!(first.tags.iter().any(|t| t.code == 340 && t.value == named("Probe1").hex()));
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn checked_dwg_copy_refuses_dangling_pointers_even_if_the_writer_replaces_them_with_null() {
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("dangling-copy");
    let path = dir.file("source.dwg", b"original");
    let mut s = Session::empty();
    s.open_drawing(legacy_drawing(1, 0), "source.dwg", Some(path.clone()));
    let f = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    let obj = f.objects.iter_mut().find(|o| o.kind == "ACAD_PROXY_OBJECT").unwrap();
    obj.tags.iter_mut().find(|t| t.code == 340).unwrap().value = "FFFFF".into();
    for version in [2013, 2018] {
        let target = dir.path_str("candidate.dwg");
        let err = s.execute("saveas", &json!({"path":target,"version":version,"checkedDwgCopy":true})).unwrap_err();
        assert!(err.to_string().contains("reference target"), "{err}");
        assert!(!dir.join("candidate.dwg").exists());
        assert_eq!(s.state().unwrap().path.as_deref(), Some(path.as_str()));
        assert!(s.state().unwrap().is_dirty());
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
    }
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn checked_dwg_copy_handles_an_entity_in_model_space() {
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("entity-dwg");
    let mut s = Session::empty();
    let d = drawing("AC1021", |owner| vec![proxy("AAA1", owner, "0", "500")]);
    s.open_drawing(d, "entities.dwg", None);
    let target = dir.path_str("copy.dwg");
    s.execute("saveas", &json!({"path":target,"version":2018,"checkedDwgCopy":true})).unwrap();
    let back = cadcraft_io::read(&std::fs::read(&target).unwrap(), &target).unwrap();
    assert!(back.model.iter().any(|e|matches!(&e.kind,cadcraft_engine::doc::EntityKind::Unknown(u) if u.dxf_type=="ACAD_PROXY_ENTITY" && u.tags.iter().any(|t|t.code==310 && t.value=="AABB"))));
}

#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn legacy_visualstyles_warn_only_when_the_target_writer_drops_them() {
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    let mut drawing = legacy_drawing(0, 1);
    std::sync::Arc::make_mut(&mut drawing.foreign).version = Some("AC1024".into());
    let mut session = Session::empty();
    session.open_drawing(drawing, "styles.dxf", None);
    // A known source layout can now be preserved even on a 2010 → 2007 downgrade.
    assert!(cadcraft_engine::cmd::file::loss_on_save(&session, "styles.dwg").is_empty());
    assert!(cadcraft_engine::cmd::file::loss_on_save(&session, "styles.dxf").is_empty());
    let saves = [("dwg", 2007, false), ("dwg", 2013, false), ("dxf", 2007, false), ("dxf", 2010, false), ("dxf", 2013, true), ("dxf", 2018, true)];
    for (format, version, lost) in saves {
        let start = session.log.len();
        let result = session.execute("document.bytes", &json!({"format": format, "version": version})).unwrap();
        if format == "dwg" {
            let bytes = cadcraft_engine::cmd::file::base64_decode(result["data"].as_str().unwrap()).unwrap();
            let back = cadcraft_io::read(&bytes, "styles.dwg").unwrap();
            assert!(back.foreign.objects.iter().any(|o| o.kind == "VISUALSTYLE" && o.tags.iter().any(|t| t.code == 2 && t.value == "Synthetic0")));
        }
        if lost {
            assert_eq!(not_saved(&result), json!({ "VISUALSTYLE": 1 }), "{format} {version}");
            assert!(session.log[start..].iter().any(|message| message.contains("VISUALSTYLE")), "{format} {version}");
        } else {
            assert_eq!(not_saved(&result), Value::Null, "{format} {version}");
            assert!(!session.log[start..].iter().any(|message| message.contains("VISUALSTYLE")), "{format} {version}");
        }
    }
    // Without a source layout the encoder still leaves the fixed-property style out.
    std::sync::Arc::make_mut(&mut session.doc_mut().unwrap().foreign).version = None;
    assert_eq!(cadcraft_engine::cmd::file::loss_on_save(&session, "styles.dwg").get("VISUALSTYLE"), Some(&1));
    let result = session.execute("document.bytes", &json!({"format":"dwg","version":2007})).unwrap();
    assert_eq!(not_saved(&result), json!({"VISUALSTYLE":1}));
}

/// A linetype with more dash elements than a DWG counts is saved with its first 255, and each
/// way of writing a DWG says so in one note (#1923, F-05); a DXF keeps it whole and says nothing.
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn a_dwg_save_notes_the_linetypes_it_cuts() {
    use cadcraft_engine::doc::{Common, DashElement, EntityKind, Line, Linetype, Space};
    use cadcraft_engine::geom::Vec3;
    install();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("ltype-notes");
    let linetype = |name: &str, n: usize| Linetype {
        name: name.into(),
        description: String::new(),
        pattern: (0..n).map(|i| DashElement::dash(if i % 2 == 0 { 1.0 } else { -0.5 })).collect(),
    };
    let mut d = Drawing::new_metric();
    d.linetypes.extend([linetype("LONG", 256), linetype("FITS", 255)]);
    // Lines drawn with it in model space and on a sheet, so WBLOCK and LAYOUT SAVEAS keep it.
    let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) });
    let common = Common { linetype: "LONG".into(), ..Common::default() };
    let model_line = d.add(&Space::Model, common.clone(), line.clone()).unwrap();
    d.add(&Space::Paper("Layout1".into()), common, line).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "ltypes.dxf", None);
    let one_note = |r: &Value| matches!(r["warnings"].as_array().map(Vec::as_slice), Some([note]) if note.as_str().is_some_and(|t| t.contains("1 linetype") && t.contains("255")));
    let notes_since = |s: &Session, n: usize| s.log[n..].iter().filter(|l| l.contains("dash elements")).count();
    let dwg = dir.path_str("out.dwg");
    assert!(s.execute("saveas", &json!({"path":dwg,"version":2018,"checkedDwgCopy":true})).is_err());
    assert!(!dir.join("out.dwg").exists());
    let writes = [
        ("saveas", json!({ "path": dwg })),
        ("document.bytes", json!({ "format": "dwg" })),
        ("export", json!({ "format": "dwg" })),
        ("wblock", json!({ "path": dir.path_str("all.dwg"), "name": "*" })),
        ("layout.saveas", json!({ "name": "Layout1", "path": dir.path_str("sheet.dwg") })),
        ("-wblock", json!({ "path": dir.path_str("line.dwg"), "handles": [model_line.0] })),
    ];
    for (cmd, p) in writes {
        let n = s.log.len();
        let r = s.execute(cmd, &p).unwrap();
        assert!(one_note(&r), "{cmd}: {r}");
        assert_eq!(notes_since(&s, n), 1, "{cmd}: {:?}", &s.log[n..]);
    }
    // -WBLOCK at the command line says it too (a DWG file has no precision prompt).
    let n = s.log.len();
    let path = dir.path_str("typed.dwg").replace('\\', "/");
    s.cmdline(&format!("(command \"_.-WBLOCK\" \"{path}\" \"*\")")).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(notes_since(&s, n), 1, "{:?}", &s.log[n..]);
    let back = cadcraft_io::read(&std::fs::read(&dwg).unwrap(), "out.dwg").unwrap();
    assert_eq!(back.linetype("LONG").map(|l| l.pattern.len()), Some(255));
    let n = s.log.len();
    let r = s.execute("saveas", &json!({ "path": dir.path_str("out.dxf") })).unwrap();
    assert!(r.get("warnings").is_none() && !s.log[n..].iter().any(|l| l.contains("dash elements")), "{r} {:?}", &s.log[n..]);
}

#[test]
fn a_proxy_no_version_writes_is_not_reported() {
    install();
    let dir = TempDir::new("proxy-loss");
    let mut s = Session::empty();
    s.open_drawing(drawing("AC1015", three_proxies), "proxy.dxf", None);
    let path = dir.path_str("out.dxf");
    let r = s.execute("saveas", &json!({ "path": path, "version": 2000 })).unwrap();
    assert_eq!(not_saved(&r), json!({ "ACAD_PROXY_ENTITY": 1 }), "{:?}", s.log);
    let r = s.execute("saveas", &json!({ "path": path, "version": 2007 })).unwrap();
    assert_eq!(not_saved(&r), Value::Null);
}

#[test]
fn export_reports_the_drawing_it_writes() {
    // In the Block Editor EXPORT writes the block, which holds no proxy: nothing is lost.
    install();
    let mut s = Session::empty();
    s.open_drawing(drawing("AC1015", three_proxies), "proxy.dxf", None);
    let r = s.execute("export", &json!({ "format": "dxf" })).unwrap();
    assert_eq!(not_saved(&r), json!({ "ACAD_PROXY_ENTITY": 1 }));
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let line = s.execute("entities", &json!({ "type": "LINE" })).unwrap()["entities"][0]["handle"].as_str().unwrap().to_string();
    s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [line], "keep": "convert" })).unwrap();
    s.execute("bedit", &json!({ "name": "B" })).unwrap();
    let n = s.log.len();
    let r = s.execute("export", &json!({ "format": "dxf" })).unwrap();
    assert_eq!(not_saved(&r), Value::Null, "{:?}", &s.log[n..]);
}

#[test]
fn a_reference_edit_working_copy_is_not_counted_twice() {
    install();
    let dir = TempDir::new("proxy-loss");
    let mut s = Session::empty();
    s.open_drawing(drawing("AC1015", |o| vec![proxy("AAA1", o, "8", "500")]), "proxy.dxf", None);
    s.execute("block", &json!({ "name": "W", "base": [0, 0], "handles": ["AAA1"], "keep": "convert" })).unwrap();
    let ins = s.execute("entities", &json!({ "type": "INSERT" })).unwrap()["entities"][0]["handle"].as_str().unwrap().to_string();
    let path = dir.path_str("before.dxf");
    let r = s.execute("saveas", &json!({ "path": path, "version": 2000 })).unwrap();
    assert_eq!(not_saved(&r), json!({ "ACAD_PROXY_ENTITY": 1 }), "in the block");
    s.execute("refedit", &json!({ "handle": ins })).unwrap();
    // Saves wait for REFCLOSE; the QSAVE question and `document.bytes` count the committed drawing.
    let r = s.execute("document.bytes", &json!({ "format": "dxf", "version": 2000 })).unwrap();
    assert_eq!(not_saved(&r), json!({ "ACAD_PROXY_ENTITY": 1 }), "the working copy isn't written");
    assert_eq!(cadcraft_engine::cmd::file::loss_on_save(&s, "during.dxf"), [("ACAD_PROXY_ENTITY".to_string(), 1)].into_iter().collect());
}

#[test]
fn dash_wblock_of_the_whole_drawing_reports_a_pre_2007_dxf() {
    install();
    let dir = TempDir::new("proxy-loss");
    let mut s = Session::empty();
    s.open_drawing(drawing("AC1015", three_proxies), "proxy.dxf", None);
    let path = dir.path_str("whole.dxf").replace('\\', "/");
    s.cmdline(&format!("(command \"_.-WBLOCK\" \"{path}\" \"\" \"*\")")).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(std::path::Path::new(&path).exists());
    assert!(s.log.iter().any(|l| l.contains("DXF before 2007") && l.ends_with("1 ACAD_PROXY_ENTITY")), "{:?}", s.log);
}

#[test]
fn proxy_edits_require_class_permissions_and_keep_the_payload() {
    install();
    let mut d = drawing("AC1032", |owner| {
        let mut proxies = three_proxies(owner);
        proxies[0].splice(4..4, [("102".into(), "{PLUGIN".into()), ("62".into(), "3".into()), ("102".into(), "}".into())]);
        proxies
    });
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    f.classes[0].iter_mut().find(|t| t.code == 90).unwrap().value = "100".into(); // colour, scale, visibility
    let mut s = Session::empty();
    s.open_drawing(d, "edit.dxf", None);
    assert!(s.execute("properties.set", &json!({"handle":"AAA1","layer":"Forbidden"})).is_err());
    assert!(s.doc().unwrap().layer("Forbidden").is_none());
    assert!(s.execute("properties.set", &json!({"handle":"AAA2","color":1})).is_err());
    s.execute("properties.set", &json!({"handle":"AAA1","color":1,"ltscale":2.5,"visible":false})).unwrap();
    assert_eq!(s.execute("erase", &json!({"handle":"AAA1"})).unwrap()["erased"], 0);
    let bytes = cadcraft_io::write(s.doc().unwrap(), "edit.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "edit.dxf").unwrap();
    let e = back.model.iter().find(|e| e.handle.hex() == "AAA1").unwrap();
    assert_eq!(e.common.color.to_aci(), 1);
    assert!(matches!(&e.kind, cadcraft_engine::doc::EntityKind::Unknown(u) if u.tags.iter().any(|t| t.code == 62 && t.value == "3")));
    assert_eq!(e.common.ltscale, 2.5);
    assert!(!e.common.visible);
    assert!(matches!(&e.kind, cadcraft_engine::doc::EntityKind::Unknown(u) if u.tags.iter().any(|t| t.code == 310 && t.value == "AABB")));
}

#[test]
fn proxy_erase_skips_unresolved_classes_and_can_be_undone() {
    install();
    let mut s = Session::empty();
    s.open_drawing(drawing("AC1032", three_proxies), "erase.dxf", None);
    assert_eq!(s.execute("erase", &json!({"handles":["AAA1","AAA2"]})).unwrap()["erased"], 1);
    assert!(s.doc().unwrap().model.iter().any(|e| e.handle.hex() == "AAA2"));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().model.iter().count(), 3);
}

fn restricted_proxy() -> (Session, cadcraft_engine::doc::Handle) {
    install();
    let mut d = drawing("AC1032", three_proxies);
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    f.classes[0].iter_mut().find(|t| t.code == 90).unwrap().value = "0".into();
    let h = d.model.iter().find(|e| e.handle.hex() == "AAA1").unwrap().handle;
    let mut s = Session::empty();
    s.open_drawing(d, "edit.dxf", None);
    (s, h)
}

#[test]
fn proxy_delete_and_cut_keep_restricted_members_and_the_previous_clipboard() {
    for cmd in ["erase.selection", "erase", "cutclip", "cutbase"] {
        let (mut s, h) = restricted_proxy();
        s.execute("line", &json!({"points":[[1,2],[3,4]]})).unwrap();
        let line = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, cadcraft_engine::doc::EntityKind::Line(_))).unwrap().handle;
        s.execute("copyclip", &json!({"handle":line.hex()})).unwrap();
        let key = if cmd.starts_with("cut") { "cut" } else { "erased" };
        s.set_selection(vec![h]);
        assert_eq!(s.execute(cmd, &json!({"base":[0,0]})).unwrap()[key], 0, "{cmd}");
        assert!(s.doc().unwrap().entity(h).is_some());
        assert_eq!(s.clipboard[0].handle, line);
        assert!(s.log.iter().any(|m| m.contains("Skipped proxy")));
        s.set_selection(vec![h, line]);
        assert_eq!(s.execute(cmd, &json!({"base":[0,0]})).unwrap()[key], 1, "{cmd}");
        assert!(s.doc().unwrap().entity(h).is_some() && s.doc().unwrap().entity(line).is_none());
        assert_eq!(s.clipboard.len(), 1);
        s.execute("undo", &json!({})).unwrap();
        assert!(s.doc().unwrap().entity(line).is_some());
        assert!(s.doc().unwrap().entity(h).is_some());
    }
}

#[test]
fn proxy_layer_commands_do_not_create_a_forbidden_layer_or_move_restricted_members() {
    let (mut s, h) = restricted_proxy();
    let r = s.execute("laymch", &json!({"handle":"AAA1","layer":"Forbidden"})).unwrap();
    assert_eq!(r["changed"], 0);
    assert!(s.doc().unwrap().layer("Forbidden").is_none());
    s.doc_mut().unwrap().ensure_layer("Other");
    s.doc_mut().unwrap().header.set_str("CLAYER", "Other");
    assert_eq!(s.execute("laycur", &json!({"handle":"AAA1"})).unwrap()["changed"], 0);
    assert_eq!(s.doc().unwrap().entity(h).unwrap().common.layer, "0");
    let mut allowed = Session::empty();
    allowed.open_drawing(drawing("AC1032", three_proxies), "allowed.dxf", None);
    let r = allowed.execute("laymch", &json!({"handles":["AAA1","AAA2"],"layer":"Other"})).unwrap();
    assert_eq!(r["changed"], 1);
    assert_eq!(allowed.doc().unwrap().entity(h).unwrap().common.layer, "Other");
}

#[test]
fn proxy_block_operations_refuse_before_writing_or_removing_members() {
    let (mut s, h) = restricted_proxy();
    let dir = TempDir::new("restricted-wblock");
    let path = dir.path_str("copy.dxf");
    assert!(s.execute("-wblock", &json!({"handle":"AAA1","path":path})).is_err());
    assert!(!std::path::Path::new(&path).exists());
    for keep in ["convert", "delete"] {
        assert!(s.execute("block", &json!({"handle":"AAA1","name":"Test","keep":keep})).is_err());
        assert!(s.doc().unwrap().block("Test").is_none());
        assert!(s.doc().unwrap().entity(h).is_some());
    }
}
