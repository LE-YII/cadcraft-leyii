//! Generic third-party object probes, not an implementation of any specific plug-in.
use super::*;
use acadrust::Handle;
use acadrust::classes::ProxyFlags;
use acadrust::objects::{RegisteredClassObject, XRecordEntry};
use acadrust::tables::AppId;
use acadrust::xdata::{ExtendedDataRecord, XDataValue};

const APP: &str = "CC_PLUGIN";
const KEY: &str = "CC_META";
const ENTITY: &str = "CC_PROBE_ENTITY";
const CUSTOM: &str = "CC_CUSTOM";

fn metadata(target: Handle) -> ExtendedDataRecord {
    ExtendedDataRecord {
        application_name: APP.into(),
        values: vec![
            XDataValue::String("opaque".into()),
            XDataValue::BinaryData(vec![0, 255, 1]),
            XDataValue::Integer32(34567),
            XDataValue::Handle(target),
        ],
    }
}

fn fixture(v: Version, code: i32) -> Vec<u8> {
    let mut doc = native(source(v, code));
    let mut app = AppId::new(APP);
    app.handle = doc.allocate_handle();
    doc.app_ids.add(app).unwrap();
    let target = doc.named_objects_dictionary().unwrap().get("Probe0").unwrap();
    let mut handles = Vec::new();
    for e in doc.entities_mut() {
        if let EntityType::Extended(e) = e
            && let ExtendedEntityData::Proxy(p) = &mut e.data
        {
            // Spans multiple DXF 310 groups. No graphics interpretation required.
            p.graphics = ProxyPayload::from_bytes(&(0..=255).collect::<Vec<u8>>());
        } else if !matches!(e, EntityType::Line(_)) {
            continue;
        }
        e.common_mut().extended_data.add_record(metadata(target));
        handles.push(e.common().handle);
    }
    doc.set_object_xdata_record(target, ExtendedDataRecord { application_name: APP.into(), values: vec![XDataValue::Integer16(83)] });
    for h in handles {
        doc.ensure_xrecord(h, KEY);
        let r = doc.xrecord_mut(h, KEY).unwrap();
        r.add_string(1, "private");
        r.add_int32(90, 12345);
        r.add_handle(340, target);
    }
    doc.classes.add_or_update(DxfClass::new(CUSTOM, "CcCustom"));
    for (index, name) in [CLASS, ENTITY, CUSTOM].into_iter().enumerate() {
        let c = doc.classes.get_mut_by_name(name).unwrap();
        c.application_name = APP.into();
        c.proxy_flags = ProxyFlags::CLONING_ALLOWED;
        if v >= Version::R2004 {
            c.dwg_version = code;
            c.maintenance_version = 3 + index as i32;
            c.unknown1 = 7;
            c.unknown2 = -13;
        }
    }

    let handle = doc.allocate_handle();
    doc.named_objects_dictionary_mut().unwrap().insert(CUSTOM, handle);
    doc.objects.insert(
        handle,
        ObjectType::RegisteredClass(RegisteredClassObject {
            handle,
            owner: doc.header.named_objects_dict_handle,
            dxf_name: CUSTOM.into(),
            cpp_class_name: "CcCustom".into(),
            payload: ProxyPayload::from_bits(&[0xba, 0x80], 9),
            object_ids: vec![ProxyObjectReference { kind: ProxyReferenceKind::HardPointer, handle: target }],
            ..Default::default()
        }),
    );
    DwgWriter::write_to_vec(&doc).unwrap()
}

// Compare logical targets, not numeric handles: the DXF writer can renumber them.
fn graph(doc: &CadDocument) {
    let root = doc.named_objects_dictionary().unwrap();
    let target = root.get("Probe0").unwrap();
    assert_eq!(doc.object_xdata(target).unwrap().get_record(APP).unwrap().values, [XDataValue::Integer16(83)]);
    let mut checked = (0, 0);
    for e in doc.entities() {
        if let EntityType::Extended(e) = e
            && let ExtendedEntityData::Proxy(p) = &e.data
        {
            assert_eq!(p.graphics.bit_count, 2048);
            assert_eq!(p.graphics.data(), (0..=255).collect::<Vec<u8>>());
            checked.0 += 1;
        } else if matches!(e, EntityType::Line(l) if l.start == Vector3::ZERO) {
            checked.1 += 1;
        } else {
            continue;
        }
        let common = e.common();
        assert_eq!(common.extended_data.get_record(APP), Some(&metadata(target)));
        let dict = common.xdictionary_handle.unwrap();
        assert_eq!(doc.object_owner(dict), Some(common.handle));
        let record = doc.xrecord(common.handle, KEY).unwrap();
        assert_eq!(record.owner, dict);
        assert_eq!(record.entries, [XRecordEntry::string(1, "private"), XRecordEntry::int32(90, 12345), XRecordEntry::handle(340, target)]);
    }
    assert_eq!(checked, (1, 1));
}

fn class_fields(doc: &CadDocument, version: i32) {
    for (index, name) in [CLASS, ENTITY, CUSTOM].into_iter().enumerate() {
        let c = doc.classes.get_by_name(name).unwrap();
        assert_eq!(c.application_name, APP);
        assert_eq!(c.proxy_flags, ProxyFlags::CLONING_ALLOWED);
        assert_eq!(c.is_an_entity, name == ENTITY);
        let expected = if version == 0 { [0; 4] } else { [version, 3 + index as i32, 7, -13] };
        assert_eq!([c.dwg_version, c.maintenance_version, c.unknown1, c.unknown2], expected, "{name}");
    }
}

fn raw(doc: &CadDocument) -> (&[u8], i64) {
    let root = doc.named_objects_dictionary().unwrap();
    let Some(ObjectType::Unknown { type_name, owner, raw_dwg_data: Some(data), raw_dwg_handle_bits, .. }) =
        doc.objects.get(&root.get(CUSTOM).unwrap())
    else {
        panic!("expected a native unmodelled application object")
    };
    assert_eq!(type_name, CUSTOM);
    assert_eq!(*owner, root.handle);
    assert!(!data.is_empty());
    (data, *raw_dwg_handle_bits)
}

fn bridged(doc: &CadDocument) {
    graph(doc);
    let root = doc.named_objects_dictionary().unwrap();
    let Some(ObjectType::ProxyObject(p)) = doc.objects.get(&root.get(CUSTOM).unwrap()) else { panic!("custom object missing") };
    assert_eq!(p.owner, root.handle);
    assert_eq!(doc.classes.iter().find(|c| i32::from(c.class_number) == p.class_id).unwrap().dxf_name, CUSTOM);
    assert_eq!(p.payload.bit_count, 9);
    assert_eq!(p.payload.data(), [0xba, 0x80]);
    assert_eq!(p.object_ids, [ProxyObjectReference { kind: ProxyReferenceKind::HardPointer, handle: root.get("Probe0").unwrap() }]);
}

#[test]
fn untouched_plugin_data_through_native_dxf_and_same_version_save() {
    crate::dwg_worker::allow_in_process();
    for (v, code) in VERSIONS {
        println!("checking plug-in graph {v:?}");
        let bytes = fixture(v, code);
        let original = native(bytes.clone());
        let version = if v >= Version::R2004 { code } else { 0 };
        class_fields(&original, version);
        graph(&original);
        let (mut drawing, dxf) = crate::read_source(&bytes, std::path::Path::new("probe.dwg")).unwrap();
        assert!(drawing.read_notes.is_empty(), "{:?}", drawing.read_notes);
        let check_dxf = |data: Vec<u8>| {
            let doc = DxfReader::from_reader(Cursor::new(data)).unwrap().read().unwrap();
            bridged(&doc);
            // The intermediate format does not carry these native class fields.
            class_fields(&doc, 0);
        };
        check_dxf(dxf.unwrap());
        let mut control = native(bytes);
        for edit in [false, true] {
            if edit {
                add_line(&mut control, 3.);
                let point = |x| cadcraft_geom::Vec3::new(x, 3., 0.);
                drawing
                    .add(
                        &cadcraft_doc::Space::Model,
                        Default::default(),
                        cadcraft_doc::EntityKind::Line(cadcraft_doc::Line { a: point(0.), b: point(10.) }),
                    )
                    .unwrap();
            }
            let direct = native(DwgWriter::write_to_vec(&control).unwrap());
            assert_eq!(raw(&direct), raw(&original));
            class_fields(&direct, version);
            graph(&direct);
            check_dxf(super::super::dwg_bridge(&drawing, v).0.into_bytes());
            let (out, loss) = crate::write_noted(&drawing, "probe.dwg", &SaveOptions { version: Some(v), binary: false }).unwrap();
            assert!(loss.is_empty());
            let saved = native(out);
            class_fields(&saved, version);
            graph(&saved);
            assert_eq!(raw(&saved), raw(&original));
            assert_eq!(saved.named_objects_dictionary().unwrap().get(CUSTOM), original.named_objects_dictionary().unwrap().get(CUSTOM));
            assert_eq!(check_proxies(&saved, v), (OBJECTS, 1));
            assert_eq!(styles(&saved), styles(&original));
            if edit {
                check_edit(&saved, v);
            }
        }
    }
}

// Force the same drawing down both DXF routes. A valid hard pointer and
// multi-chunk data must pass even in the presence of a different bad entity.
fn opaque_entities(version: DxfVersion, broken: bool) -> Vec<u8> {
    use acadrust::entities::{EntityCommon, RegisteredClassEntityData};
    let mut doc = CadDocument::with_version(version);
    let target = add_line(&mut doc, 0.);
    doc.classes.add_or_update(DxfClass::new_entity("CC_NATIVE", "CcNative"));
    for i in 0..2 {
        let handle = if broken && i == 1 { Handle::new(0x1fff) } else { target };
        doc.add_entity(EntityType::Extended(Box::new(ExtendedEntity {
            common: EntityCommon { graphic_data: Some(vec![0xab; 170]), ..Default::default() },
            data: ExtendedEntityData::RegisteredClass(RegisteredClassEntityData {
                dxf_name: "CC_NATIVE".into(),
                cpp_class_name: "CcNative".into(),
                payload: ProxyPayload::from_bits(&[0xf5; 256], 2045),
                object_ids: vec![ProxyObjectReference { kind: ProxyReferenceKind::HardPointer, handle }],
                ..Default::default()
            }),
        })))
        .unwrap();
    }
    DwgWriter::write_to_vec(&doc).unwrap()
}

#[test]
fn validate_native_plugin_bodies_in_both_ascii_and_binary_bridges() {
    crate::dwg_worker::allow_in_process();
    for (v, _) in VERSIONS {
        for broken in [false, true] {
            let bytes = opaque_entities(DxfVersion::from_version_string(v.code()), broken);
            let ascii = craft_dwg::decode_with_records(&bytes, craft_dwg::Limits::DEFAULT).unwrap();
            let limits = craft_dwg::Limits { max_dxf_bytes: ascii.bytes.len() * 9 / 10, ..craft_dwg::Limits::DEFAULT };
            let binary = craft_dwg::decode_with_records(&bytes, limits).unwrap();
            assert!(!craft_dxf::is_binary(&ascii.bytes) && craft_dxf::is_binary(&binary.bytes));
            for data in [ascii, binary] {
                let blocked = data.notes.iter().any(|n| n.contains("DWG output is blocked"));
                assert_eq!(blocked, broken, "{v:?} {:?}", data.notes);
                let parsed = DxfReader::from_reader(Cursor::new(data.bytes)).unwrap().read().unwrap();
                let mut sizes = Vec::new();
                for e in parsed.entities() {
                    if let EntityType::Extended(e) = e
                        && let ExtendedEntityData::Proxy(p) = &e.data
                    {
                        assert_eq!(p.graphics.data(), [0xab; 170]);
                        sizes.push((p.payload.bit_count, p.object_ids.len()));
                    }
                }
                sizes.sort_unstable();
                assert_eq!(sizes, [if broken { (0, 0) } else { (2045, 1) }, (2045, 1)]);
            }
        }
    }
}

fn plugin_records(doc: &CadDocument) -> Vec<(Handle, i16, i64, Vec<u8>)> {
    let mut result = doc
        .entities()
        .filter_map(|e| match e {
            EntityType::Unknown(u) => Some((u.common.handle, u.dwg_type_code, u.dwg_handle_bits, u.raw_dwg_data.clone().unwrap())),
            _ => None,
        })
        .collect::<Vec<_>>();
    result.sort_by_key(|e| e.0.value());
    assert_eq!(result.len(), 2);
    result
}

#[test]
fn native_merge_add_move_delete_and_protect_private_references() {
    use cadcraft_doc::{EntityKind, Line as Segment, Space};
    use cadcraft_geom::Vec3;
    crate::dwg_worker::allow_in_process();
    for (v, _) in VERSIONS {
        println!("native {v:?}");
        let bytes = opaque_entities(DxfVersion::from_version_string(v.code()), false);
        let records = plugin_records(&native(bytes.clone()));
        let mut d = crate::read(&bytes, "a.dwg").unwrap();
        assert_eq!(&*d.foreign.dwg_source, bytes);
        let write = |d: &cadcraft_doc::Drawing| crate::write_with(d, "a.dwg", &SaveOptions { version: Some(v), binary: false });
        assert_eq!(write(&d).unwrap(), bytes);
        let linked = d.model.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().handle;
        let mut bad = d.clone();
        bad.model.remove(linked).unwrap();
        assert!(write(&bad).unwrap_err().to_string().contains("linked"));
        let seg = |y| EntityKind::Line(Segment { a: Vec3::new(0., y, 0.), b: Vec3::new(8., y, 0.) });
        let h = d.add(&Space::Model, Default::default(), seg(12.)).unwrap();
        let bytes = write(&d).unwrap();
        let first = native(bytes.clone());
        assert_eq!(plugin_records(&first), records);
        assert!(matches!(first.get_entity(Handle::new(h.0)),Some(EntityType::Line(l)) if l.start.y==12.));
        let mut d = crate::read(&bytes, "a.dwg").unwrap();
        let mut moved = (**d.model.get(h).unwrap()).clone();
        moved.kind = seg(15.);
        assert!(d.model.replace(moved));
        let second = native(write(&d).unwrap());
        assert_eq!(plugin_records(&second), records);
        assert!(matches!(second.get_entity(Handle::new(h.0)),Some(EntityType::Line(l)) if l.start.y==15.));
        d.model.remove(h).unwrap();
        let third = native(write(&d).unwrap());
        assert_eq!(plugin_records(&third), records);
        assert!(third.get_entity(Handle::new(h.0)).is_none());
    }
}

#[test]
fn native_merge_preserves_xrecord_encoding_and_reactors() {
    use cadcraft_doc::{EntityKind, Point, Space};
    crate::dwg_worker::allow_in_process();
    let mut original = native(opaque_entities(DxfVersion::AC1032, false));
    let owner = add_line(&mut original, 23.);
    let linked = add_line(&mut original, 24.);
    original.ensure_xrecord(owner, KEY);
    let record = original.xrecord_mut(owner, KEY).unwrap();
    record.reactors.extend([record.owner, linked]);
    // Code 290 accepts any nonzero byte. A rebuild would normalize 0xff to 1.
    record.raw_data = vec![0x22, 0x01, 0xff];
    record.entries_complete = false;
    let bytes = DwgWriter::write_to_vec(&original).unwrap();
    let before = native(bytes.clone());
    let x = before.xrecord(owner, KEY).unwrap();
    assert!(x.entries_complete && x.raw_dwg_data.is_some());
    assert_eq!(x.raw_data, [0x22, 0x01, 0xff]);
    assert_eq!(x.reactors, [x.owner, linked]);
    let mut d = crate::read(&bytes, "a.dwg").unwrap();
    d.add(&Space::Model, Default::default(), EntityKind::Point(Point { p: cadcraft_geom::Vec3::ZERO, angle: 0. })).unwrap();
    let saved = native(crate::write(&d, "a.dwg").unwrap());
    assert_eq!(saved.xrecord(owner, KEY), Some(x));
    assert_eq!(plugin_records(&saved), plugin_records(&before));
    d.model.remove(cadcraft_doc::Handle(linked.value())).unwrap();
    assert!(crate::write(&d, "a.dwg").unwrap_err().to_string().contains("linked"));
}

#[test]
fn native_edits_stay_in_their_existing_block_and_paper_space() {
    use acadrust::tables::BlockRecord;
    use cadcraft_doc::{Circle, Entity, EntityKind, Point, Space};
    use cadcraft_geom::Vec3;
    crate::dwg_worker::allow_in_process();
    for (v, _) in VERSIONS {
        println!("spaces {v:?}");
        let mut doc = native(opaque_entities(DxfVersion::from_version_string(v.code()), false));
        let mut block = BlockRecord::new("WING");
        block.handle = doc.allocate_handle();
        let owner = block.handle;
        doc.block_records.add(block).unwrap();
        let mut line = Line::from_points(Vector3::new(0., 10., 0.), Vector3::new(2., 10., 0.));
        line.common.owner_handle = owner;
        let original = doc.add_entity(EntityType::Line(line)).unwrap();
        doc.add_layout("Sheet").unwrap();
        let paper =
            doc.add_entity_to_layout(EntityType::Line(Line::from_points(Vector3::new(0., 8., 0.), Vector3::new(2., 8., 0.))), "Sheet").unwrap();
        let bytes = DwgWriter::write_to_vec(&doc).unwrap();
        let records = plugin_records(&native(bytes.clone()));
        let mut drawing = crate::read(&bytes, "spaces.dwg").unwrap();
        let h = drawing.new_handle();
        let block = std::sync::Arc::make_mut(drawing.blocks.get_mut("WING").unwrap());
        assert!(block.entities.remove(cadcraft_doc::Handle(original.value())).is_some());
        block.entities.push(Entity::new(h, EntityKind::Circle(Circle { center: Vec3::new(1., 2., 0.), radius: 4. })));
        let sheet = Space::Paper("Sheet".into());
        let hp = drawing.add(&sheet, Default::default(), EntityKind::Point(Point { p: Vec3::new(3., 4., 0.), angle: 0. })).unwrap();
        let store = drawing.space_mut(&sheet).unwrap();
        let mut moved = (**store.get(cadcraft_doc::Handle(paper.value())).unwrap()).clone();
        let EntityKind::Line(ref mut l) = moved.kind else { panic!("missing line") };
        l.b.x = 6.;
        store.replace(moved);
        let out = crate::write(&drawing, "spaces.dwg").unwrap();
        let saved = native(out.clone());
        assert_eq!(plugin_records(&saved), records);
        assert!(saved.get_entity(original).is_none());
        assert!(saved.entities_in_block("WING").any(|e| matches!(e,EntityType::Circle(c) if c.common.handle.value()==h.0 && c.radius==4.)));
        let reopened = crate::read(&out, "spaces.dwg").unwrap();
        let store = reopened.space(&sheet).unwrap();
        assert!(matches!(&store.get(hp).unwrap().kind,EntityKind::Point(p) if p.p.x==3.));
        assert!(matches!(&store.get(cadcraft_doc::Handle(paper.value())).unwrap().kind,EntityKind::Line(l) if l.b.x==6.));
    }
}

#[test]
fn mixed_edits_are_atomic_and_the_cache_preserves_the_native_base() {
    use cadcraft_doc::{EntityKind, Space};
    use cadcraft_geom::Vec3;
    crate::dwg_worker::allow_in_process();
    let bytes = opaque_entities(DxfVersion::AC1032, false);
    let ctrl = crate::ReadControl::new();
    let first = crate::read_desktop(&bytes, "original.dwg", &ctrl).unwrap();
    let mut d = crate::read_desktop(&bytes, "original.dwg", &ctrl).unwrap();
    assert_eq!(first.foreign.dwg_source.as_ref(), bytes);
    assert_eq!(d.foreign.dwg_source.as_ref(), bytes);
    let plugin = d.model.iter().find(|e| matches!(e.kind, EntityKind::Unknown(_))).unwrap().handle;
    let arc = EntityKind::Arc(cadcraft_doc::Arc { center: Vec3::new(2., 4., 0.), radius: 3., start: 0.25, end: 1.5 });
    let h = d.add(&Space::Model, Default::default(), arc).unwrap();
    let out = crate::write(&d, "merge.dwg").unwrap();
    let saved = native(out);
    assert_eq!(plugin_records(&saved), plugin_records(&native(bytes.clone())));
    assert!(matches!(saved.get_entity(Handle::new(h.0)),Some(EntityType::Arc(a)) if a.start_angle==0.25 && a.end_angle==1.5));
    let mut bad = d.clone();
    bad.model.remove(plugin).unwrap();
    assert!(crate::write(&bad, "merge.dwg").is_err());
    let mut bad = d.clone();
    bad.header.set_str("CLAYER", "UNSUPPORTED");
    assert!(crate::write(&bad, "merge.dwg").is_err());
    let mut bad = d.clone();
    std::sync::Arc::make_mut(&mut bad.foreign).dwg_records = Default::default();
    assert!(crate::write(&bad, "merge.dwg").is_err());
    let mut bad = d.clone();
    std::sync::Arc::make_mut(&mut bad.foreign).dwg_source = Default::default();
    assert!(crate::write(&bad, "merge.dwg").is_err());
    assert_eq!(crate::write(&first, "merge.dwg").unwrap(), bytes);
}

#[test]
fn desktop_bulk_proxy_text_matches_full_bridge_and_survives_save() {
    use cadcraft_doc::read_control::ReadControl;
    use craft_dwg::direct::{Opened, desktop};
    crate::dwg_worker::allow_in_process();
    let mut doc = native(source(Version::R2013, 31));
    let mut app = AppId::new(APP);
    app.handle = doc.allocate_handle();
    doc.app_ids.add(app).unwrap();
    for i in 0..OBJECTS {
        let h = doc.named_objects_dictionary().unwrap().get(&format!("Probe{i}")).unwrap();
        if i == 2 {
            let ObjectType::ProxyObject(p) = doc.objects.get_mut(&h).unwrap() else { panic!("expected proxy") };
            // Non-byte-aligned streams straddling a 127-byte DXF chunk.
            p.payload = ProxyPayload::from_bits(&[0xAA; 127], 1015);
            p.text_payload = ProxyPayload::from_bits(&[0xB0], 5);
        }
        let values = match i {
            0 => vec![XDataValue::Integer16(17)],
            1 => vec![XDataValue::String("keep^caret".into())],
            _ => vec![XDataValue::String(format!("中文 {i} ")), XDataValue::String(String::new())],
        };
        doc.set_object_xdata_record(h, ExtendedDataRecord { application_name: APP.into(), values });
    }
    let bytes = DwgWriter::write_to_vec(&doc).unwrap();
    let Opened::Compatibility(view) = desktop::open(&bytes).unwrap() else { panic!("expected compatibility route") };
    let (tail, _) = desktop::split_runs(&view.bytes).unwrap();
    let (dxf, text) = desktop::split(tail).unwrap();
    let records = desktop::index(&text, usize::MAX).unwrap();
    assert_eq!(records.len(), OBJECTS - 2);
    assert!(records.iter().any(|r| r.bits == 1015 && r.string_bits == 5 && r.body.len() == 128));
    let mut oversized = text.clone();
    oversized[14..18].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(desktop::index(&oversized, usize::MAX).is_none());
    let groups = records.iter().map(|r| r.groups + r.body.len().div_ceil(127)).sum::<usize>();
    assert!(desktop::index(&text, groups - 1).is_none());
    assert!(desktop::index(&text[..text.len() - 1], groups).is_none());
    assert!(desktop::index(&[text.as_slice(), text.as_slice()].concat(), usize::MAX).is_none());
    assert!(desktop::split(&tail[..tail.len() - dxf.len() - 1]).is_err());
    let mut invalid = text.clone();
    *invalid.last_mut().unwrap() = 0xff;
    assert!(desktop::index(&invalid, groups).unwrap().last().unwrap().visit(|_, _| {}).is_none());
    let ctrl = ReadControl::new();
    let mut empty = crate::Drawing::new_imperial();
    assert!(crate::desktop_read::attach_proxy_text(&mut empty, &text, 0, &ctrl).is_err());
    let reference = crate::read(&bytes, "reference.dwg").unwrap();
    assert!(crate::read_bridge(&view.bytes, &ctrl).unwrap().foreign.objects == reference.foreign.objects);
    let first = crate::read_desktop(&bytes, "first.dwg", &ctrl).unwrap();
    assert!(reference == first);
    assert!(first == crate::read_desktop(&bytes, "again.dwg", &ctrl).unwrap());
    let sample =
        |d: &crate::Drawing| d.foreign.objects.iter().flat_map(|o| &o.tags).filter(|r| r.code == 1000 && r.value.starts_with("中文 ")).count();
    assert_eq!(sample(&first), OBJECTS - 2);
    let saved = crate::write(&first, "copy.dwg").unwrap();
    assert_eq!(sample(&crate::read(&saved, "copy.dwg").unwrap()), OBJECTS - 2);
}

#[test]
fn desktop_linear_runs_skip_dxf_keep_order_and_survive_edit() {
    use cadcraft_doc::{EntityKind, read_control::ReadControl};
    use craft_dwg::direct::{Opened, desktop};
    crate::dwg_worker::allow_in_process();
    let mut doc = native(source(Version::R2013, 31));
    add_line(&mut doc, 11.);
    let line = add_line(&mut doc, 12.);
    use acadrust::{
        entities::{Arc, Circle, Insert, LwPolyline, LwVertex},
        tables::{BlockRecord, Layer},
        types::Color,
    };
    let mut layer = Layer::new("测试层");
    layer.handle = doc.allocate_handle();
    doc.layers.add(layer).unwrap();
    let mut block = BlockRecord::new("TEST_WING");
    block.handle = doc.allocate_handle();
    let owner = block.handle;
    doc.block_records.add(block).unwrap();
    let mut circle = Circle::from_coords(2., 3., 1., 2.);
    circle.common.owner_handle = owner;
    let circle = doc.add_entity(EntityType::Circle(circle)).unwrap();
    let mut arc = Arc::from_coords(5., 6., 0., 4., 0.4, 1.3);
    arc.common.color = Color::Index(4);
    arc.common.layer = "测试层".into();
    arc.common.linetype = "ByBlock".into();
    let arc = doc.add_entity(EntityType::Arc(arc)).unwrap();
    let mut pl = LwPolyline::new();
    pl.vertices = vec![LwVertex::from_coords(2., 1.), LwVertex::from_coords(3., 4.), LwVertex::from_coords(1., 5.)];
    pl.is_closed = true;
    pl.vertices[0].bulge = 0.25;
    pl.vertices[1].start_width = 0.5;
    let pl = doc.add_entity(EntityType::LwPolyline(pl)).unwrap();
    let ins =
        doc.add_entity(EntityType::Insert(Insert::new("TEST_WING", Vector3::new(8., 9., 0.)).with_rotation(0.7).with_scale(2., 3., 1.))).unwrap();
    let mut special = Line::from_points(Vector3::new(0., 13., 0.), Vector3::new(5., 13., 0.));
    special.thickness = 2.;
    let kept = doc.add_entity(EntityType::Line(special)).unwrap();
    let mut point = 0;
    for i in 1..=4 {
        point = doc.add_entity(EntityType::Point(acadrust::entities::Point::from_coords(f64::from(i), 3., 7.))).unwrap().value();
    }
    let bytes = DwgWriter::write_to_vec(&doc).unwrap();
    let Opened::Compatibility(view) = desktop::open(&bytes).unwrap() else { panic!("expected compatibility route") };
    let (tail, runs) = desktop::split_runs(&view.bytes).unwrap();
    let (dxf, _) = desktop::split(tail).unwrap();
    let tags = craft_dxf::parse(&dxf).unwrap();
    let present =
        |id: u64| tags.iter().any(|t| t.code == 5 && t.str_ref().and_then(cadcraft_doc::Handle::parse_hex) == Some(cadcraft_doc::Handle(id)));
    assert!(present(kept.value()));
    for id in [line.value(), point, arc.value(), circle.value(), pl.value(), ins.value()] {
        assert!(runs.iter().any(|r| r.items.iter().any(|item| item.handle == id)), "{id:X}");
        assert!(!present(id));
    }
    let ctrl = ReadControl::new();
    let mut bad = view.bytes.clone();
    let header = b"\0DWG-G2".len() + 4;
    assert!(desktop::split_runs(&bad[..bad.len() - tail.len()]).is_err());
    let last = bad.len() - tail.len();
    bad[last - 8..last].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(desktop::split_runs(&bad).is_err());
    let mut bad = view.bytes.clone();
    bad[header..header + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(crate::read_bridge(&bad, &ctrl).is_err());
    let reference = crate::read(&bytes, "standard.dwg").unwrap();
    let mut first = crate::read_desktop(&bytes, "first.dwg", &ctrl).unwrap();
    assert!(first == reference);
    assert!(crate::read_bridge(&view.bytes, &ctrl).is_ok());
    assert!(crate::read_desktop(&bytes, "again.dwg", &ctrl).unwrap() == reference);
    assert!(first.model.modify(cadcraft_doc::Handle(line.value()), |e| {
        let EntityKind::Line(l) = &mut e.kind else { panic!("expected line") };
        l.b.x = 123.25;
    }));
    assert!(first.model.modify(cadcraft_doc::Handle(point), |e| {
        let EntityKind::Point(p) = &mut e.kind else { panic!("expected point") };
        p.p.z = 456.75;
    }));
    let saved = crate::write(&first, "edited.dwg").unwrap();
    let back = crate::read(&saved, "edited.dwg").unwrap();
    assert!(back.model.iter().any(|e| matches!(&e.kind,EntityKind::Line(l) if l.b.x==123.25)));
    assert!(back.model.iter().any(|e| matches!(&e.kind,EntityKind::Point(p) if p.p.z==456.75)));
}
