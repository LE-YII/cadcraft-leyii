//! Synthetic DWG experiment. Compare the pinned writer to the production route on identical bytes.
//! No customer data or untrusted input. Only this test
//! calls the codec directly; production also needs worker isolation and bridge repairs.
use crate::{SaveOptions, Version};
use acadrust::classes::DxfClass;
use acadrust::document::FileDependency;
use acadrust::entities::{EntityType, ExtendedEntity, ExtendedEntityData, Line, ProxyEntityData};
use acadrust::objects::{ObjectType, ProxyObject, ProxyObjectReference, ProxyPayload, ProxyReferenceKind, VisualStyle};
use acadrust::types::Vector3;
use acadrust::{CadDocument, DwgReader, DwgWriter, DxfReader, DxfVersion};
use std::collections::BTreeMap;
use std::io::Cursor;

mod plugin;

const VERSIONS: [(Version, i32); 6] =
    [(Version::R2000, 23), (Version::R2004, 25), (Version::R2007, 27), (Version::R2010, 29), (Version::R2013, 31), (Version::R2018, 33)];
const CLASS: &str = "CC_PROBE_OBJECT";
const OBJECTS: usize = 439;
const STYLES: usize = 26;

fn add_line(doc: &mut CadDocument, y: f64) -> acadrust::Handle {
    doc.add_entity(EntityType::Line(Line::from_points(Vector3::new(0., y, 0.), Vector3::new(10., y, 0.)))).unwrap()
}

// Build the input with the native writer, without going through DXF.
fn source(v: Version, code: i32) -> Vec<u8> {
    let mut doc = CadDocument::with_version(DxfVersion::from_version_string(v.code()));
    if v >= Version::R2004 {
        doc.summary_info.title = "CC_title_89".into();
        doc.summary_info.custom_properties = vec![("TestDrawing".into(), "CC_revision_89".into()), ("SecondTag".into(), "SecondValue".into())];
        doc.file_dependencies.push(FileDependency {
            feature: "Text".into(),
            file_name: "CC_probe_89.shx".into(),
            found_path: String::new(),
            fingerprint_guid: None,
            version_guid: None,
            timestamp: 0,
            file_size: 2026,
            affects_graphics: true,
            reference_count: 1,
        });
    }
    let line = add_line(&mut doc, 0.);
    doc.classes.add_or_update(DxfClass::new_entity("CC_PROBE_ENTITY", "CcTestEntity"));
    let id = i32::from(doc.classes.get_by_name("CC_PROBE_ENTITY").unwrap().class_number);
    doc.add_entity(EntityType::Extended(Box::new(ExtendedEntity {
        common: Default::default(),
        data: ExtendedEntityData::Proxy(ProxyEntityData {
            proxy_id: 498,
            class_id: id,
            dxf_subclass: "CC_PROBE_ENTITY".into(),
            version: 0,
            dwg_version: code,
            maintenance_version: 0,
            from_dxf: false,
            graphics: ProxyPayload::default(),
            payload: ProxyPayload::from_bits(&[0xDE, 0x80], 9),
            text_payload: if code >= 27 { ProxyPayload::from_bits(&[0xC0], 3) } else { Default::default() },
            object_ids: vec![ProxyObjectReference { kind: ProxyReferenceKind::HardPointer, handle: line }],
            dxf_data: vec![],
        }),
    })))
    .unwrap();
    let owner = doc.ensure_named_objects_dictionary();
    doc.classes.add_or_update(DxfClass::new(CLASS, "CcTestObject"));
    let class_id = i32::from(doc.classes.get_by_name(CLASS).unwrap().class_number);
    for i in 0..OBJECTS {
        let handle = doc.allocate_handle();
        doc.named_objects_dictionary_mut().unwrap().insert(format!("Probe{i}"), handle);
        let mut object_ids = vec![ProxyObjectReference { kind: ProxyReferenceKind::HardPointer, handle: line }];
        if i == 1 {
            let first = doc.named_objects_dictionary().unwrap().get("Probe0").unwrap();
            object_ids.push(ProxyObjectReference { kind: ProxyReferenceKind::SoftPointer, handle: first });
        }
        doc.objects.insert(
            handle,
            ObjectType::ProxyObject(ProxyObject {
                handle,
                owner,
                proxy_id: 499,
                class_id,
                dxf_subclass: CLASS.into(),
                dwg_version: code,
                text_payload: if i == 1 && code >= 27 { ProxyPayload::from_bits(&[0xB0], 5) } else { Default::default() },
                payload: ProxyPayload::from_bits(&(i as u16).to_be_bytes(), 16),
                object_ids,
                ..Default::default()
            }),
        );
    }
    if v < Version::R2007 {
        return DwgWriter::write_to_vec(&doc).unwrap();
    }
    let owner = doc.ensure_subdictionary("ACAD_VISUALSTYLE");
    for i in 0..STYLES {
        let handle = doc.allocate_handle();
        let name = format!("ProbeStyle{i}");
        if let Some(ObjectType::Dictionary(dict)) = doc.objects.get_mut(&owner) {
            dict.insert(&name, handle);
        }
        doc.objects.insert(
            handle,
            ObjectType::VisualStyle(VisualStyle {
                handle,
                owner,
                description: name,
                face_lighting_model: 1,
                face_lighting_quality: 1,
                face_color_mode: 1,
                face_modifier: 3,
                edge_model: 2,
                edge_style: (i % 4) as i32,
                ..VisualStyle::new()
            }),
        );
    }
    if v == Version::R2007 {
        // Start with the codec's typed legacy properties, then give each style a
        // distinct non-default opacity so comparing only names cannot pass.
        use acadrust::objects::VisualStylePropertyValue::Double;
        doc = native(DwgWriter::write_to_vec(&doc).unwrap());
        for object in doc.objects.values_mut() {
            if let ObjectType::VisualStyle(s) = object
                && let Some(index) = s.description.strip_prefix("ProbeStyle")
            {
                s.properties[0].value = Double((index.parse::<f64>().unwrap() + 1.) / 32.);
            }
        }
    }
    DwgWriter::write_to_vec(&doc).unwrap()
}

fn native(bytes: Vec<u8>) -> CadDocument {
    DwgReader::from_stream(Cursor::new(bytes)).read().unwrap()
}

// Compare resolved targets, not numeric handles/class IDs, which can legitimately change.
fn check_proxies(doc: &CadDocument, v: Version) -> (usize, usize) {
    let class = |id| doc.classes.iter().find(|c| i32::from(c.class_number) == id).unwrap();
    let check_line = |ids: &[ProxyObjectReference]| {
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].kind, ProxyReferenceKind::HardPointer);
        assert!(matches!(doc.get_entity(ids[0].handle), Some(EntityType::Line(l)) if l.start == Vector3::ZERO && l.end == Vector3::new(10., 0., 0.)));
    };
    let root = doc.named_objects_dictionary().unwrap();
    let mut count = 0;
    for (h, o) in &doc.objects {
        let ObjectType::ProxyObject(p) = o else { continue };
        let c = class(p.class_id);
        assert_eq!((c.dxf_name.as_str(), c.cpp_class_name.as_str()), (CLASS, "CcTestObject"));
        assert_eq!(p.owner, root.handle);
        assert_eq!(p.payload.bit_count, 16);
        let i = u16::from_be_bytes(p.payload.data().try_into().unwrap());
        assert!(usize::from(i) < OBJECTS);
        assert_eq!(root.get(&format!("Probe{i}")), Some(*h));
        let text = if i == 1 && v >= Version::R2007 { ProxyPayload::from_bits(&[0xB0], 5) } else { ProxyPayload::default() };
        assert_eq!((p.text_payload.bit_count, p.text_payload.data()), (text.bit_count, text.data()));
        if i == 1 {
            assert_eq!(p.object_ids.len(), 2);
            assert_eq!(p.object_ids[1].kind, ProxyReferenceKind::SoftPointer);
            assert_eq!(Some(p.object_ids[1].handle), root.get("Probe0"));
            check_line(&p.object_ids[..1]);
        } else {
            check_line(&p.object_ids);
        }
        count += 1;
    }
    let mut entities = 0;
    for e in doc.entities() {
        let EntityType::Extended(e) = e else { continue };
        let ExtendedEntityData::Proxy(p) = &e.data else { continue };
        let c = class(p.class_id);
        assert_eq!((c.dxf_name.as_str(), c.cpp_class_name.as_str()), ("CC_PROBE_ENTITY", "CcTestEntity"));
        assert_eq!(p.payload.bit_count, 9);
        assert_eq!(p.payload.data(), [0xDE, 0x80]);
        if v >= Version::R2007 {
            assert_eq!(p.text_payload.bit_count, 3);
            assert_eq!(p.text_payload.data(), [0xC0]);
        }
        check_line(&p.object_ids);
        entities += 1;
    }
    (count, entities)
}

fn styles(doc: &CadDocument) -> BTreeMap<String, VisualStyle> {
    let mut out = BTreeMap::new();
    for o in doc.objects.values() {
        let ObjectType::VisualStyle(style) = o else { continue };
        if !style.description.starts_with("ProbeStyle") {
            continue;
        }
        let mut value = style.clone();
        assert_eq!(doc.get_subdictionary("ACAD_VISUALSTYLE"), Some(value.owner));
        assert!(matches!(doc.objects.get(&value.owner), Some(ObjectType::Dictionary(dict)) if dict.get(&value.description) == Some(value.handle)));
        value.owner = acadrust::Handle::NULL;
        value.handle = acadrust::Handle::NULL;
        assert!(out.insert(value.description.clone(), value).is_none());
    }
    out
}

fn check_edit(doc: &CadDocument, v: Version) {
    assert_eq!(doc.version, DxfVersion::from_version_string(v.code()));
    assert!(doc.entities().any(|e| matches!(e, EntityType::Line(l) if l.start == Vector3::new(0., 3., 0.) && l.end == Vector3::new(10., 3., 0.))));
}

// A: retain the native document, add a line and reopen two same-version writes.
fn native_control(bytes: &[u8], v: Version) -> BTreeMap<String, VisualStyle> {
    let mut doc = native(bytes.to_vec());
    let baseline = styles(&doc);
    assert_eq!(baseline.len(), if v >= Version::R2007 { STYLES } else { 0 });
    if v == Version::R2007 {
        for i in 0..STYLES {
            let style = &baseline[&format!("ProbeStyle{i}")];
            assert_eq!(style.properties[0].value, acadrust::objects::VisualStylePropertyValue::Double((i + 1) as f64 / 32.));
        }
    }
    assert_eq!(check_proxies(&doc, v), (OBJECTS, 1));
    let deps = doc.file_dependencies.clone();
    let summary = doc.summary_info.clone();
    if v >= Version::R2004 {
        assert_eq!(deps[0].file_name, "CC_probe_89.shx");
        assert_eq!(summary.custom_properties.len(), 2);
        assert_eq!(summary.title, "CC_title_89");
    }

    add_line(&mut doc, 3.);
    for _ in 0..2 {
        doc = native(DwgWriter::write_to_vec(&doc).unwrap());
        check_edit(&doc, v);
        assert_eq!(check_proxies(&doc, v), (OBJECTS, 1));
        assert_eq!(styles(&doc), baseline);
        assert_eq!(doc.file_dependencies, deps);
        assert_eq!(doc.summary_info, summary);
    }

    baseline
}

// B: use the same outbound R2000 tags before dwg_bridge's 2007 filter, but feed
// them to the raw codec instead of the shared writer and its other fixups.
fn unfiltered_control(drawing: &crate::Drawing, v: Version, baseline: &BTreeMap<String, VisualStyle>) {
    let mut tags = super::sections::tags_kept_for(drawing, Version::R2000, v, false, true, true, false).0;
    super::bridge_markers(&mut tags);
    let raw = craft_dxf::write_ascii(&tags).into_bytes();
    if v == Version::R2007 {
        // Isolate the shared bridge: even when it receives the old styles, does
        // it drop them independently of CADCraft's outbound filter?
        let (encoded, dropped) = craft_dwg::encode_kept_noted(&raw, v.code(), drawing.foreign.version.as_deref()).unwrap();
        assert!(dropped.is_empty());
        let bridged = native(encoded);
        assert_eq!(check_proxies(&bridged, v), (OBJECTS, 1));
        assert_eq!(&styles(&bridged), baseline);
        check_edit(&bridged, v);
        println!(
            "{v:?} shared writer before local filtering: proxies={:?} styles={} omitted={dropped:?}",
            check_proxies(&bridged, v),
            styles(&bridged).len()
        );
    }
    let mut mid = DxfReader::from_reader(Cursor::new(raw)).unwrap().read().unwrap();
    mid.version = DxfVersion::from_version_string(v.code());
    let unfiltered = native(DwgWriter::write_to_vec(&mid).unwrap());
    check_edit(&unfiltered, v);
    assert_eq!(check_proxies(&unfiltered, v), (OBJECTS, 1));
    assert_eq!(&styles(&unfiltered), baseline);
}

#[test]
fn compare_paths() {
    crate::dwg_worker::allow_in_process();
    for (v, code) in VERSIONS {
        let bytes = source(v, code);
        println!("checking {v:?}");
        let baseline = native_control(&bytes, v);
        let original = native(bytes.clone());
        let (mut drawing, dxf) = crate::read_source(&bytes, std::path::Path::new("probe.dwg")).unwrap();
        assert!(drawing.read_notes.is_empty());
        let incoming = craft_dxf::parse(&dxf.unwrap()).unwrap();
        let count = |name: &str| incoming.iter().filter(|t| t.code == 0 && t.str() == name).count();
        assert_eq!(count("ACAD_PROXY_OBJECT"), OBJECTS);
        assert_eq!(count("ACAD_PROXY_ENTITY"), 1);
        assert_eq!(count("VISUALSTYLE"), baseline.len());
        let objects = &drawing.foreign.objects;
        assert_eq!(objects.iter().filter(|o| o.kind == "ACAD_PROXY_OBJECT" && drawing.foreign.proxy_class(&o.tags) == Some(CLASS)).count(), OBJECTS);
        assert_eq!(objects.iter().filter(|o| o.kind == "VISUALSTYLE").count(), baseline.len());
        let point = |x| cadcraft_geom::Vec3::new(x, 3., 0.);
        drawing
            .add(&cadcraft_doc::Space::Model, Default::default(), cadcraft_doc::EntityKind::Line(cadcraft_doc::Line { a: point(0.), b: point(10.) }))
            .unwrap();
        unfiltered_control(&drawing, v, &baseline);

        // C: production must now keep all three categories, not just report their loss.
        let (outbound, local) = super::dwg_bridge(&drawing, v);
        let outbound = craft_dxf::parse(outbound.as_bytes()).unwrap();
        println!(
            "{v:?} CADCraft outgoing proxy objects={} styles={} omitted={local:?}",
            outbound.iter().filter(|t| t.code == 0 && t.str() == "ACAD_PROXY_OBJECT").count(),
            outbound.iter().filter(|t| t.code == 0 && t.str() == "VISUALSTYLE").count()
        );
        let opts = SaveOptions { version: Some(v), binary: false };
        let (out, loss) = crate::write_noted(&drawing, "probe.dwg", &opts).unwrap();
        let mut reopened = crate::read(&out, "probe.dwg").unwrap();
        let saved = native(out);
        check_edit(&saved, v);
        let (objects, entities) = check_proxies(&saved, v);
        let kept = styles(&saved);
        assert_eq!((objects, entities), (OBJECTS, 1), "{v:?}");
        assert_eq!(kept, baseline, "{v:?}");
        assert!(loss.is_empty(), "{v:?}: {loss:?}");
        assert_eq!(crate::dwg_compat_lost(&drawing, v), loss);

        // The first save can remap handles. Reopen its actual bytes through the
        // production importer before editing and checking all targets again.
        let point = |x| cadcraft_geom::Vec3::new(x, 6., 0.);
        reopened
            .add(&cadcraft_doc::Space::Model, Default::default(), cadcraft_doc::EntityKind::Line(cadcraft_doc::Line { a: point(0.), b: point(10.) }))
            .unwrap();
        let (second, omitted) = crate::write_noted(&reopened, "probe.dwg", &opts).unwrap();
        assert!(omitted.is_empty(), "{v:?}: {omitted:?}");
        let second = native(second);
        check_edit(&second, v);
        assert!(
            second.entities().any(|e| matches!(e, EntityType::Line(l) if l.start == Vector3::new(0., 6., 0.) && l.end == Vector3::new(10., 6., 0.)))
        );
        assert_eq!(check_proxies(&second, v), (OBJECTS, 1));
        assert_eq!(styles(&second), baseline);
        for pass in [&saved, &second] {
            assert_eq!(pass.summary_info, original.summary_info, "{v:?}");
            assert_eq!(pass.file_dependencies, original.file_dependencies, "{v:?}");
        }
        println!(
            "{v:?}: native and unfiltered proxies={OBJECTS}+1 styles={}; production proxies={objects}+{entities} styles={} omitted={loss:?}",
            baseline.len(),
            kept.len()
        );
        if v >= Version::R2004 {
            let has = |s: &str| incoming.iter().any(|t| t.str() == s);
            println!(
                "  read DXF: dependency={} title={} custom1={} custom2={}; model: title={:?} last custom={:?}; saved: deps={} title={:?} custom={}",
                has("CC_probe_89.shx"),
                has("CC_title_89"),
                has("CC_revision_89"),
                has("SecondValue"),
                drawing.header.get("TITLE"),
                drawing.header.get("CUSTOMPROPERTY"),
                saved.file_dependencies.len(),
                saved.summary_info.title,
                saved.summary_info.custom_properties.len()
            );
        }
    }
}
