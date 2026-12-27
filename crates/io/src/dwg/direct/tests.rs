use super::*;
use crate::{SaveOptions, Version, read, read_source, write, write_with};
use acadrust::{DwgReader, DwgWriter};
use cadcraft_doc::Space;
use std::{io::Cursor, path::Path};

fn sample(metric: bool) -> Drawing {
    let mut d = template(metric);
    d.layers.push(Layer { name: "建筑".into(), color: Color::Index(3), ..Default::default() });
    d.header.set_str("CLAYER", "建筑");
    for (i, k) in [
        EntityKind::Line(Line { a: Vec3::new(0.1, 2.0, 1.0), b: Vec3::new(3., 4., 5.) }),
        EntityKind::Point(Point { p: Vec3::new(-1., 0., 1.), angle: 0. }),
        EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 12.25 }),
        EntityKind::Arc(Arc { center: Vec3::new(4., 2., 3.), radius: 5., start: 0.123456789012345, end: 2.9 }),
        EntityKind::LwPolyline(LwPolyline {
            vertices: vec![PolyVertex::with_bulge(Vec2::ZERO, 0.25), PolyVertex::new(Vec2::new(1.25, 2.)), PolyVertex::new(Vec2::new(3., 0.))],
            closed: true,
            const_width: 0.5,
            elevation: 2.,
            plinegen: true,
        }),
    ]
    .into_iter()
    .enumerate()
    {
        let color = [Color::True(Rgb(16, 202, 99)), Color::Index(2), Color::ByBlock, Color::ByLayer, Color::Index(7)][i];
        d.add(&Space::Model, Common { layer: "建筑".into(), color, ..Default::default() }, k).unwrap();
    }
    d
}

fn direct_roundtrip(d: &Drawing) -> Drawing {
    let bytes = write(d, "native.dwg").unwrap();
    let (back, bridge) = read_source(&bytes, Path::new("native.dwg")).unwrap();
    assert!(bridge.is_none(), "native DWG must not generate DXF");
    assert_eq!(back.model, d.model);
    assert_eq!(back.layers, d.layers);
    assert_eq!(back.text_styles, d.text_styles);
    assert_eq!(back.linetypes, d.linetypes);
    assert_eq!(back.blocks, d.blocks);
    assert_eq!(back.layouts, d.layouts);
    assert_eq!(back.header, d.header);
    assert_eq!(write(&back, "again.dwg").unwrap(), bytes);
    back
}

#[test]
fn native_open_edit_resave_preserves_identity_and_order() {
    crate::dwg_worker::allow_in_process();
    for metric in [true, false] {
        let mut d = direct_roundtrip(&sample(metric));
        d.remove_entity(Handle(257)).unwrap();
        d.model.modify(Handle(256), |e| {
            e.common.color = Color::Index(4);
            if let EntityKind::Line(l) = &mut e.kind {
                l.b.x = 42.;
            }
        });
        let h = d.add(&Space::Model, Common::default(), EntityKind::Point(Point { p: Vec3::ZERO, angle: 0. })).unwrap();
        assert_eq!(h, Handle(261));
        direct_roundtrip(&d);
    }
}

#[test]
fn native_profile_rejects_unmodelled_changes_and_preserves_metadata() {
    crate::dwg_worker::allow_in_process();
    let d = sample(true);
    let bytes = write(&d, "native.dwg").unwrap();
    let mut doc = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
    assert_eq!(doc.header.insertion_units, 4);
    assert!(doc.dim_styles.get("ISO-25").is_some());
    doc.summary_info.title = "retain me".into();
    let other = DwgWriter::write_to_vec(&doc).unwrap();
    let (back, bridge) = read_source(&other, Path::new("custom.dwg")).unwrap();
    assert!(bridge.is_none());
    assert_eq!(back.foreign.dwg_source.as_ref(), other);
    let report = crate::roundtrip::corpus::check_bytes(&other, "custom.dwg", &Default::default());
    assert_eq!(report.dwg_reader, Some("native-source"));
    assert_eq!(report.routes.iter().find(|r| r.route == "dwg → dwg").unwrap().dwg_reopen_reader, Some("native-source"));
    assert!(report.routes.iter().filter(|r| r.route.ends_with("dxf")).all(|r| r.dwg_reopen_reader.is_none()));
    assert!(report.routes.iter().all(|route| route.ok()));
    assert!(model(&back).is_none());
    let saved = write(&back, "custom.dwg").unwrap();
    assert_eq!(DwgReader::from_stream(Cursor::new(saved)).read().unwrap().summary_info.title, "retain me");
    let mut changed = d.clone();
    changed.header.set_f64("LTSCALE", 2.5);
    assert!(model(&changed).is_some());
    assert_eq!(read(&write(&changed, "other.dwg").unwrap(), "other.dwg").unwrap().header.f64("LTSCALE", 0.), 2.5);
    let mut changed = d.clone();
    changed.model.modify(Handle(256), |e| e.common.thickness = 2.);
    assert!(model(&changed).is_none());
    let old = write_with(&d, "old.dwg", &SaveOptions { version: Some(Version::R2013), binary: false }).unwrap();
    assert!(old.starts_with(b"AC1027"));
    assert!(read_source(&old, Path::new("old.dwg")).unwrap().1.is_some());
    let unsupported = write_with(&changed, "thick.dwg", &SaveOptions { version: Some(Version::R2013), binary: false }).unwrap();
    assert!(read_source(&unsupported, Path::new("thick.dwg")).unwrap().1.is_some());
}

#[test]
fn dxf_remains_an_independent_exchange_format() {
    crate::dwg_worker::allow_in_process();
    let d = sample(false);
    let back = direct_roundtrip(&d);
    for binary in [true, false] {
        let options = SaveOptions { version: Some(Version::R2018), binary };
        let data = write_with(&back, "exchange.dxf", &options).unwrap();
        assert_eq!(data, write_with(&d, "exchange.dxf", &options).unwrap());
        assert_eq!(craft_dxf::is_binary(&data), binary);
        let imported = read(&data, "exchange.dxf").unwrap();
        assert_eq!(imported.model.len(), d.model.len());
        assert!(imported.foreign.dwg_source.is_empty() && imported.foreign.dwg_records.is_empty());
    }
}

#[test]
fn native_blank_layer_edits_and_independent_census() {
    use crate::roundtrip::corpus::{CorpusOptions, check_bytes};
    crate::dwg_worker::allow_in_process();
    let mut d = direct_roundtrip(&Drawing::new_metric());
    d.layers.push(Layer { name: "A".into(), color: Color::True(Rgb(20, 130, 220)), plot: false, ..Default::default() });
    d.add(&Space::Model, Common { layer: "A".into(), ..Default::default() }, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1., 0., 0.) }))
        .unwrap();
    let d = direct_roundtrip(&d);
    let report = check_bytes(&write(&d, "drawing.dwg").unwrap(), "drawing.dwg", &CorpusOptions::default());
    assert_eq!(report.dwg_reader, Some("native"));
    assert_eq!(report.file_census.unwrap().entities.get("LINE"), Some(&1));
    assert!(report.routes.iter().all(|route| route.ok()));
}

#[test]
fn native_projection_limits_and_bad_references_do_not_truncate() {
    crate::dwg_worker::allow_in_process();
    let mut db = model(&sample(false)).unwrap();
    db.current = db.layers.len();
    assert!(craft_dwg::direct::write(&db).unwrap().is_none());
    db.current = 0;
    db.objects[1].handle = db.objects[0].handle;
    assert!(craft_dwg::direct::write(&db).unwrap().is_none());
    db.objects[1].handle = 257;
    db.objects[0].geometry = Geometry::Primitive(Shape::Point([f64::NAN, 0., 0.]));
    assert!(craft_dwg::direct::write(&db).unwrap().is_none());
    let mut d = sample(true);
    d.layers.push(Layer::new(&"A".repeat(MAX_NAME + 1)));
    assert!(model(&d).is_none());
}

fn lettering(d: &mut Drawing) -> (Handle, Handle) {
    let t = Text {
        insert: Vec3::new(1.25, -2., 3.),
        align_pt: None,
        height: 2.5,
        value: "孔径 Ø8 ±0.1 𠀀".into(),
        rotation: 0.32,
        width_factor: 0.85,
        oblique: -0.12,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: true,
        upside_down: true,
    };
    let m = MText {
        insert: Vec3::new(-2., 4.5, 0.25),
        height: 1.25,
        width: 24.,
        attach: 5,
        rotation: -std::f64::consts::FRAC_PI_4,
        style: "Standard".into(),
        contents: r"说明：\P去毛刺\P保留  ^ 空格".into(),
        line_spacing: 1.5,
        line_spacing_exact: true,
        columns: None,
        background: None,
    };
    let c = Common { layer: d.header.str("CLAYER", "0"), color: Color::Index(4), ..Default::default() };
    (d.add(&Space::Model, c.clone(), EntityKind::Text(t)).unwrap(), d.add(&Space::Model, c, EntityKind::MText(m)).unwrap())
}

#[test]
fn native_text_records_and_edits_preserve_unicode_geometry_and_style() {
    crate::dwg_worker::allow_in_process();
    let mut d = sample(true);
    let (label, note) = lettering(&mut d);
    let mut d = direct_roundtrip(&d);
    let native = DwgReader::from_stream(Cursor::new(write(&d, "text.dwg").unwrap())).read().unwrap();
    let style = native.text_styles.get("Standard").unwrap();
    assert_eq!(native.header.current_text_style_handle, style.handle);
    assert_eq!(style.font_file, "txt");
    let get = |h: Handle| native.get_entity(acadrust::Handle::new(h.0)).unwrap();
    assert!(matches!(get(label), acadrust::EntityType::Text(t) if t.style == "Standard" && t.value == "孔径 Ø8 ±0.1 𠀀" && t.generation_flags == 6));
    assert!(
        matches!(get(note), acadrust::EntityType::MText(m) if m.style == "Standard" && m.value == r"说明：\P去毛刺\P保留  ^ 空格" && m.attachment_point as u8 == 5)
    );
    d.model.modify(label, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.value = "A".repeat(255);
            t.backwards = false;
        }
    });
    d.model.modify(note, |e| {
        if let EntityKind::MText(m) = &mut e.kind {
            m.contents = "图".repeat(8192);
            m.width = 0.;
            m.line_spacing_exact = false;
        }
    });
    direct_roundtrip(&d);
}

#[test]
fn native_paragraph_axes_and_attachments_are_stable_across_resaves() {
    crate::dwg_worker::allow_in_process();
    let mut d = template(false);
    let (_, note) = lettering(&mut d);
    for (i, degrees) in [0_f64, 15., 30., 45., 90., 135., 180., 270., -22.5].into_iter().enumerate() {
        let angle = degrees.to_radians();
        let mut kind = d.entity(note).unwrap().kind.clone();
        if let EntityKind::MText(m) = &mut kind {
            m.attach = i as u8 + 1;
            m.rotation = angle;
        }
        d.add(&Space::Model, Common::default(), kind).unwrap();
    }
    let bytes = write(&d, "axes.dwg").unwrap();
    let (back, bridge) = read_source(&bytes, Path::new("axes.dwg")).unwrap();
    assert!(bridge.is_none());
    assert_eq!(back.model.len(), d.model.len());
    for (a, b) in d.model.iter().zip(back.model.iter()).skip(2) {
        let (EntityKind::MText(a), EntityKind::MText(b)) = (&a.kind, &b.kind) else { panic!("expected MTEXT") };
        assert_eq!(a.attach, b.attach);
        assert!((a.rotation.sin() - b.rotation.sin()).abs() < 1e-14 && (a.rotation.cos() - b.rotation.cos()).abs() < 1e-14);
    }
    assert_eq!(write(&back, "again.dwg").unwrap(), bytes);
}

#[test]
fn complex_text_and_unsupported_lengths_opt_out_as_a_whole() {
    crate::dwg_worker::allow_in_process();
    let mut d = template(true);
    let (label, note) = lettering(&mut d);
    for contents in [r"{\C1;红色}".to_owned(), r"\S1/2;".into(), "a\0b".into(), "𠀀".repeat(4097)] {
        let mut other = d.clone();
        other.model.modify(note, |e| {
            if let EntityKind::MText(m) = &mut e.kind {
                m.contents = contents;
            }
        });
        assert!(model(&other).is_none());
    }
    let mut other = d.clone();
    other.model.modify(note, |e| {
        if let EntityKind::MText(m) = &mut e.kind {
            m.contents = r"{\C1;红色}".into();
        }
    });
    let (back, bridge) = read_source(&write(&other, "rich.dwg").unwrap(), Path::new("rich.dwg")).unwrap();
    assert!(bridge.is_some());
    assert!(matches!(&back.entity(note).unwrap().kind, EntityKind::MText(m) if m.contents == r"{\C1;红色}"));
    let mut other = d.clone();
    other.model.modify(label, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.halign = HAlign::Center;
            t.align_pt = Some(t.insert);
        }
    });
    assert!(model(&other).is_none());
    let mut other = d.clone();
    other.text_styles.by_name_mut("Standard").unwrap().annotative = true;
    assert!(model(&other).is_none());
    let mut frame = model(&d).unwrap();
    if let Geometry::MText(m) = &mut frame.objects[1].geometry {
        m.attach = 0;
    }
    assert!(craft_dwg::direct::write(&frame).unwrap().is_none());
    d.model.modify(label, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.value = "a".repeat(256);
        }
    });
    assert!(model(&d).is_none());
}

fn reference(name: &str, x: f64) -> EntityKind {
    EntityKind::Insert(Insert {
        block: name.into(),
        insert: Vec3::new(x, 2., 3.),
        scale: Vec3::new(-1.25, 2., 0.75),
        rotation: 0.34,
        ..Default::default()
    })
}

fn assembly() -> Drawing {
    let mut d = sample(true);
    let mut part = Block::new("孔位");
    part.description = "双层套件 Ø8".into();
    part.base = Vec3::new(-1., 2., 3.);
    part.units = 4;
    part.explodable = false;
    let (label, note) = lettering(&mut d);
    for h in [Handle(258), label, note, Handle(256)] {
        part.entities.push((*d.model.remove(h).unwrap()).clone());
    }
    let mut group = Block::new("Assembly");
    group.base = Vec3::new(1., -2., 0.);
    for x in [0., 9.] {
        group.entities.push(Entity { handle: d.new_handle(), common: Common::default(), kind: reference(&part.name, x) });
    }
    for x in [11., 20.] {
        d.add(&Space::Model, Common::default(), reference(&group.name, x)).unwrap();
    }
    for b in [part, group, Block::new("Unused")] {
        d.blocks.insert(b.name.clone(), std::sync::Arc::new(b));
    }
    d
}

#[test]
fn native_nested_blocks_preserve_owners_backlinks_and_entity_order() {
    crate::dwg_worker::allow_in_process();
    let mut d = direct_roundtrip(&assembly());
    let native = DwgReader::from_stream(Cursor::new(write(&d, "assembly.dwg").unwrap())).read().unwrap();
    let part = native.block_records.get("孔位").unwrap();
    let group = native.block_records.get("Assembly").unwrap();
    assert_eq!(part.insert_handles, group.entity_handles);
    assert_eq!(group.insert_handles.len(), 2);
    assert_ne!(part.handle, group.handle);
    for &h in &part.entity_handles {
        assert_eq!(native.get_entity(h).unwrap().common().owner_handle, part.handle);
    }
    let last = d.new_handle();
    let b = std::sync::Arc::make_mut(d.blocks.get_mut("孔位").unwrap());
    b.entities.push(Entity { handle: last, common: Common::default(), kind: EntityKind::Point(Point { p: Vec3::ZERO, angle: 0. }) });
    let mut back = direct_roundtrip(&d);
    assert!(back.new_handle().0 > last.0);
}

#[test]
fn native_block_admission_rejects_cycles_missing_definitions_and_handle_collisions() {
    crate::dwg_worker::allow_in_process();
    let d = assembly();
    let frame = || model(&d).unwrap();
    let rejected = |m: Model| assert!(craft_dwg::direct::write(&m).unwrap().is_none());
    let mut m = frame();
    m.blocks[0].objects[0].handle = m.objects[0].handle;
    rejected(m);
    for name in ["Missing", "Assembly", "*Model_Space"] {
        let mut m = frame();
        if let Geometry::Insert(r) = &mut m.blocks[0].objects[0].geometry {
            r.name = name.into();
        }
        rejected(m);
    }
    let mut m = frame();
    if let Geometry::Insert(r) = &mut m.blocks[0].objects[0].geometry {
        r.scale[0] = 0.;
    }
    rejected(m);
    let mut other = d.clone();
    std::sync::Arc::make_mut(other.blocks.get_mut("孔位").unwrap()).xref_path = Some("never-open.dwg".into());
    assert!(model(&other).is_none());
    let mut other = d.clone();
    std::sync::Arc::make_mut(other.blocks.get_mut("孔位").unwrap()).annotative = true;
    assert!(model(&other).is_none());
    let mut other = d.clone();
    let group = std::sync::Arc::make_mut(other.blocks.get_mut("Assembly").unwrap());
    let first = group.entities.iter().next().unwrap().handle;
    group.entities.modify(first, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.cols = 2;
            i.col_spacing = 12.;
        }
    });
    assert!(model(&other).is_none());
}

#[test]
fn native_blocks_share_limits_even_when_unreferenced() {
    crate::dwg_worker::allow_in_process();
    let mut d = template(false);
    for i in d.layers.len()..MAX_LAYERS {
        d.layers.push(Layer::new(&format!("L{i}")));
    }
    for i in 0..MAX_BLOCKS {
        let mut b = Block::new(&format!("B{i:02}"));
        b.scale_uniformly = true;
        d.blocks.insert(b.name.clone(), std::sync::Arc::new(b));
    }
    direct_roundtrip(&d);
    for i in 1..=8 {
        let h = d.new_handle();
        let b = std::sync::Arc::make_mut(d.blocks.get_mut(&format!("B{i:02}")).unwrap());
        b.entities.push(Entity { handle: h, common: Common::default(), kind: reference(&format!("B{:02}", i - 1), 0.) });
    }
    assert!(craft_dwg::direct::write(&model(&d).unwrap()).unwrap().is_none());
}

#[test]
fn native_blocks_bound_the_expanded_drawing_without_exploding_it() {
    crate::dwg_worker::allow_in_process();
    let mut d = assembly();
    for n in 0..50 {
        d.add(&Space::Model, Common::default(), reference("Assembly", f64::from(n))).unwrap();
    }
    // 52 groups × 2 parts × 8192 three-byte characters exceeds the 2 MiB limit.
    let mut frame = model(&d).unwrap();
    let Geometry::MText(t) = &mut frame.blocks[2].objects[2].geometry else { panic!("expected note") };
    t.contents = "图".repeat(8192);
    assert!(craft_dwg::direct::write(&frame).unwrap().is_none());
    let mut frame = model(&d).unwrap();
    frame.blocks[2].objects[2].geometry =
        Geometry::Polyline { vertices: vec![[0.; 5]; 500], closed: false, width: 0., elevation: 0., plinegen: false };
    assert!(craft_dwg::direct::write(&frame).unwrap().is_none());
}

fn tagged() -> Drawing {
    let mut d = template(true);
    d.layers.push(Layer::new("设备"));
    let mut b = Block::new("泵");
    let mut values = Vec::new();
    for (n, tag) in ["ID", "型号", "ZONE"].into_iter().enumerate() {
        let mut a = Attrib {
            tag: tag.into(),
            prompt: format!("请输入{tag}"),
            invisible: n == 2,
            constant: n == 1,
            multiline: None,
            modes: AttribModes { verify: n == 0, preset: n == 2, lock_position: n == 0, hidden: false, field_length: 0 },
            props: Default::default(),
            text: Text {
                insert: Vec3::new(1., n as f64 * 3., 0.),
                align_pt: None,
                height: 2.5,
                value: ["P-00", "离心泵", ""][n].into(),
                rotation: 0.,
                width_factor: 0.9,
                oblique: 0.12,
                style: "Standard".into(),
                halign: HAlign::Left,
                valign: VAlign::Baseline,
                backwards: false,
                upside_down: false,
            },
        };
        let common = Common { color: Color::Index(3), ..Default::default() };
        b.entities.push(Entity { handle: d.new_handle(), common, kind: EntityKind::AttDef(a.clone()) });
        if !a.constant {
            a.prompt.clear();
            a.modes = a.modes.for_reference();
            values.push(a);
        }
    }
    for (n, value) in ["P-01", "泵-02"].into_iter().enumerate() {
        let mut attribs = values.clone();
        attribs[0].text.value = value.into();
        let at = Vec3::new(12. * n as f64, 3., 0.);
        for a in &mut attribs {
            a.text.insert.x += at.x;
            a.text.insert.y += at.y;
        }
        let i = Insert { block: b.name.clone(), insert: at, attribs, ..Default::default() };
        d.add(&Space::Model, Common { layer: "设备".into(), ..Default::default() }, EntityKind::Insert(i)).unwrap();
    }
    d.blocks.insert(b.name.clone(), std::sync::Arc::new(b));
    d
}

#[test]
fn native_attributes_preserve_definition_values_modes_and_child_owners() {
    crate::dwg_worker::allow_in_process();
    let d = direct_roundtrip(&tagged());
    let native = DwgReader::from_stream(Cursor::new(write(&d, "pump.dwg").unwrap())).read().unwrap();
    let b = native.block_records.get("泵").unwrap();
    assert!(b.flags.has_attributes);
    assert_eq!(b.entity_handles.len(), 3);
    let mut children = std::collections::HashSet::new();
    for (h, value) in b.insert_handles.iter().zip(["P-01", "泵-02"]) {
        let acadrust::EntityType::Insert(i) = native.get_entity(*h).unwrap() else { panic!("expected INSERT") };
        assert_eq!(i.attributes.len(), 2);
        assert_eq!(i.attributes[0].value, value);
        assert_eq!(i.attributes[1].tag, "ZONE");
        assert!(i.attributes[1].flags.invisible);
        assert!(i.attributes[0].lock_position);
        assert!(children.insert(i.seqend_handle.unwrap()));
        for a in &i.attributes {
            assert_eq!(a.common.layer, "设备");
            assert_eq!(a.common.owner_handle, *h);
            assert!(children.insert(a.common.handle));
        }
    }
    assert_eq!(children.len(), 6);
}

#[test]
fn native_nested_attributes_do_not_flatten_or_reapply_the_parent_transform() {
    crate::dwg_worker::allow_in_process();
    let mut d = tagged();
    let mut group = Block::new("双泵组");
    group.base = Vec3::new(1., 2., 0.);
    group.entities = std::mem::take(&mut d.model);
    for x in [18., 52.] {
        d.add(&Space::Model, Common::default(), reference(&group.name, x)).unwrap();
    }
    d.blocks.insert(group.name.clone(), std::sync::Arc::new(group));
    let mut back = direct_roundtrip(&d);
    let group = std::sync::Arc::make_mut(back.blocks.get_mut("双泵组").unwrap());
    let first = group.entities.iter().next().unwrap().handle;
    group.entities.modify(first, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs[0].text.value = "更换 01".into();
            i.attribs[1].text.value = "A 区".into();
        }
    });
    direct_roundtrip(&back);
}

#[test]
fn native_attributes_decline_ambiguous_mismatched_and_excessive_records() {
    crate::dwg_worker::allow_in_process();
    let d = tagged();
    let frame = || model(&d).unwrap();
    let refused = |m: Model| assert!(craft_dwg::direct::write(&m).unwrap().is_none());
    let mut m = frame();
    let Geometry::AttDef(a) = &mut m.blocks[0].objects[1].geometry else { panic!("expected ATTDEF") };
    a.tag = "id".into(); // duplicates ID even though this definition is constant
    refused(m);
    let mut m = frame();
    let Geometry::Insert(r) = &mut m.objects[0].geometry else { panic!("expected INSERT") };
    r.attributes.swap(0, 1);
    refused(m);
    let mut m = frame();
    let Geometry::Insert(r) = &mut m.objects[0].geometry else { panic!("expected INSERT") };
    r.attributes.pop();
    refused(m);
    let mut m = frame();
    m.objects[1].handle = u64::from(u32::MAX) - 2; // no room for all children and terminators
    refused(m);
    let mut m = frame();
    let Geometry::Insert(r) = &mut m.objects[0].geometry else { panic!("expected INSERT") };
    r.attributes[0].text.height = f64::NAN;
    refused(m);
    let handle = d.model.iter().next().unwrap().handle;
    for change in 0..5 {
        let mut other = d.clone();
        other.model.modify(handle, |e| {
            let EntityKind::Insert(i) = &mut e.kind else { panic!("expected INSERT") };
            match change {
                0 => i.attribs[0].modes.hidden = true,
                1 => i.attribs[0].text.value = "𠀀".repeat(128),
                2 => i.attribs[0].props.layer = Some("0".into()),
                3 => i.attribs.resize(MAX_ATTRIBUTES + 1, i.attribs[0].clone()),
                _ => i.attribs[0].text.value = "line 1\nline 2".into(),
            }
        });
        assert!(model(&other).is_none());
    }
}

#[test]
fn source_backed_versions_preserve_settings_and_verified_edits() {
    crate::dwg_worker::allow_in_process();
    let mut d = sample(true);
    d.layers.push(Layer { name: "Hidden".into(), on: false, locked: true, frozen: true, vp_freeze_new: true, ..Default::default() });
    d.header.set_f64("LTSCALE", 3.25);
    d.header.set_f64("TEXTSIZE", 4.5);
    direct_roundtrip(&d);
    let bytes = write(&d, "native.dwg").unwrap();
    let mut doc = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
    doc.summary_info.title = "施工图".into();
    for version in [acadrust::DxfVersion::AC1032, acadrust::DxfVersion::AC1027, acadrust::DxfVersion::AC1024] {
        doc.version = version;
        let source = DwgWriter::write_to_vec(&doc).unwrap();
        let (mut back, bridge) = read_source(&source, Path::new("source.dwg")).unwrap();
        assert!(bridge.is_none(), "{version:?}");
        assert_eq!(back.foreign.dwg_source.as_ref(), source);
        assert_eq!(back.header.str("ACADVER", ""), version.as_str());
        assert_eq!(back.layers, d.layers);
        assert_eq!(back.model, d.model);
        assert_eq!(back.header.f64("LTSCALE", 0.), 3.25);
        assert_eq!(back.header.f64("TEXTSIZE", 0.), 4.5);
        assert_eq!(write(&back, "copy.dwg").unwrap(), source);
        back.header.set_f64("TEXTSIZE", 5.);
        back.layers[3].locked = false;
        back.model.modify(Handle(256), |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                l.b.x = 52.;
            }
        });
        let edited = write(&back, "edited.dwg").unwrap();
        let saved = DwgReader::from_stream(Cursor::new(&edited)).read().unwrap();
        assert_eq!(saved.version, version);
        assert_eq!(saved.summary_info, doc.summary_info);
        let (reopened, bridge) = read_source(&edited, Path::new("edited.dwg")).unwrap();
        assert!(bridge.is_none());
        assert_eq!(reopened.model, back.model);
        assert_eq!(reopened.layers, back.layers);
        assert_eq!(reopened.header, back.header);
        back.header.set_f64("CELTSCALE", 7.);
        let scaled = write(&back, "scaled.dwg").unwrap();
        assert_eq!(DwgReader::from_stream(Cursor::new(scaled)).read().unwrap().header.current_entity_linetype_scale, 7.);
        back.header.set_f64("PLINEWID", 7.);
        assert!(write(&back, "unsafe.dwg").is_err());
        let exchange = read(&write(&back, "export.dxf").unwrap(), "export.dxf").unwrap();
        assert!(exchange.foreign.dwg_records.is_empty() && exchange.foreign.dwg_source.is_empty());
    }
}

#[test]
fn native_read_is_not_authority_to_replace_unaccounted_source_bytes() {
    crate::dwg_worker::allow_in_process();
    let mut bytes = write(&sample(true), "original.dwg").unwrap();
    bytes.extend_from_slice(b"unknown trailing data");
    let (mut d, bridge) = read_source(&bytes, Path::new("external.dwg")).unwrap();
    assert!(bridge.is_none());
    assert!(!d.read_notes.is_empty());
    assert_eq!(d.foreign.dwg_source.as_ref(), bytes);
    assert_eq!(write(&d, "copy.dwg").unwrap(), bytes);
    assert!(write_with(&d, "version.dwg", &SaveOptions { version: Some(Version::R2013), binary: false }).is_err());
    d.remove_entity(Handle(256)).unwrap();
    let err = write(&d, "external.dwg").unwrap_err();
    assert!(err.to_string().contains("cannot verify reconstruction"), "{err}");
}

#[test]
fn unsupported_entity_properties_still_use_compatibility() {
    crate::dwg_worker::allow_in_process();
    let bytes = write(&sample(false), "simple.dwg").unwrap();
    let mut doc = DwgReader::from_stream(Cursor::new(&bytes)).read().unwrap();
    doc.get_entity_mut(acadrust::Handle::new(256)).unwrap().common_mut().transparency = acadrust::types::Transparency::Explicit(1);
    let other = DwgWriter::write_to_vec(&doc).unwrap();
    let (d, bridge) = read_source(&other, Path::new("override.dwg")).unwrap();
    assert!(bridge.is_some());
    assert!(d.entity(Handle(256)).is_some());
}

#[test]
fn native_named_styles_and_chinese_font_references_survive_edits() {
    crate::dwg_worker::allow_in_process();
    let mut d = sample(true);
    d.text_styles.push(TextStyle {
        name: "中文标注".into(),
        font: "simplex.shx".into(),
        big_font: "hztxt.shx".into(),
        height: 3.5,
        width_factor: 0.8,
        oblique: 0.13,
        backwards: true,
        upside_down: true,
        vertical: true,
        ..Default::default()
    });
    d.text_styles.push(TextStyle { name: "说明".into(), font: "宋体".into(), ..Default::default() });
    d.header.set_str("TEXTSTYLE", "中文标注");
    let (label, note) = lettering(&mut d);
    d.model.modify(label, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.style = "中文标注".into();
        }
    });
    d.model.modify(note, |e| {
        if let EntityKind::MText(t) = &mut e.kind {
            t.style = "说明".into();
        }
    });
    let mut back = direct_roundtrip(&d);
    let native = DwgReader::from_stream(Cursor::new(write(&back, "text.dwg").unwrap())).read().unwrap();
    let style = native.text_styles.get("中文标注").unwrap();
    assert_eq!(native.header.current_text_style_handle, style.handle);
    assert_eq!(style.font_file, "simplex.shx");
    assert_eq!(style.big_font_file, "hztxt.shx");
    assert_eq!(native.text_styles.get("说明").unwrap().font_file, "宋体");
    assert_eq!(native.dim_styles.get("ISO-25").unwrap().dimtxsty_handle, native.text_styles.get("Standard").unwrap().handle);
    back.text_styles.by_name_mut("Standard").unwrap().font = "simsun.ttf".into();
    back.text_styles.by_name_mut("中文标注").unwrap().width_factor = 1.15;
    back.header.set_str("TEXTSTYLE", "说明");
    direct_roundtrip(&back);
}

#[test]
fn native_attribute_styles_and_dangling_style_guards() {
    crate::dwg_worker::allow_in_process();
    let mut d = tagged();
    d.text_styles.push(TextStyle { name: "Equipment".into(), font: "simhei.ttf".into(), ..Default::default() });
    let block = std::sync::Arc::make_mut(d.blocks.get_mut("泵").unwrap());
    block.entities.modify(Handle(256), |e| {
        e.common.lineweight = Lineweight::Mm100(35);
        e.common.linetype = "Continuous".into();
        e.common.transparency = Transparency::Percent(40);
        if let EntityKind::AttDef(a) = &mut e.kind {
            a.text.style = "Equipment".into();
        }
    });
    let first = d.model.iter().next().unwrap().handle;
    d.model.modify(first, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs[0].text.style = "Equipment".into();
        }
    });
    let back = direct_roundtrip(&d);
    let mut frame = model(&back).unwrap();
    frame.styles.pop();
    assert!(craft_dwg::direct::write(&frame).unwrap().is_none());
    let mut other = d.clone();
    other.header.set_str("TEXTSTYLE", "missing");
    assert!(model(&other).is_none());
    let mut other = d.clone();
    other.text_styles.push(TextStyle { name: "EQUIPMENT".into(), ..Default::default() });
    assert!(model(&other).is_none());
    for font in ["../outside.shx", "", "bad\0.ttf", &"a".repeat(MAX_FONT + 1)] {
        let mut other = d.clone();
        other.text_styles.by_name_mut("Equipment").unwrap().font = font.into();
        assert!(model(&other).is_none());
    }
    let mut other = d.clone();
    other.model.modify(first, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs[0].text.style = "Missing".into();
        }
    });
    assert!(model(&other).is_none());
    for i in d.text_styles.len()..=MAX_STYLES {
        d.text_styles.push(TextStyle { name: format!("Text{i}"), ..Default::default() });
    }
    assert!(model(&d).is_none());
}

#[test]
fn native_simple_patterns_weights_opacity_and_visibility() {
    crate::dwg_worker::allow_in_process();
    let mut d = sample(false);
    d.linetypes.push(Linetype::simple("虚线", "短划", &[0.5, -0.25]));
    d.linetypes.push(Linetype::simple("CENTER", "中心线", &[1.25, -0.25, 0., -0.25]));
    d.header.set_str("CELTYPE", "CENTER");
    d.layers[2].linetype = "虚线".into();
    d.layers[2].lineweight = Lineweight::Mm100(35);
    d.layers[2].transparency = 40;
    for (i, name) in ["ByLayer", "ByBlock", "Continuous", "CENTER", "虚线"].into_iter().enumerate() {
        d.model.modify(Handle(256 + i as u64), |e| {
            e.common.linetype = name.into();
            e.common.lineweight = [Lineweight::ByLayer, Lineweight::ByBlock, Lineweight::Default, Lineweight::Mm100(0), Lineweight::Mm100(211)][i];
            e.common.transparency =
                [Transparency::ByLayer, Transparency::ByBlock, Transparency::Percent(0), Transparency::Percent(51), Transparency::Percent(90)][i];
            e.common.ltscale = 2.25;
            e.common.visible = i != 3;
        });
    }
    let mut back = direct_roundtrip(&d);
    back.layers[2].transparency = 31;
    back.linetypes.by_name_mut("CENTER").unwrap().pattern[0].length = 4.;
    direct_roundtrip(&back);
    let mut bad = d.clone();
    bad.linetypes.by_name_mut("CENTER").unwrap().pattern[1].text = Some("GAS".into());
    assert!(model(&bad).is_none());
    let mut bad = d.clone();
    bad.layers[2].linetype = "missing".into();
    assert!(model(&bad).is_none());
    let mut bad = d.clone();
    bad.model.modify(Handle(256), |e| e.common.lineweight = Lineweight::Mm100(17));
    assert!(model(&bad).is_none());
    let mut frame = model(&d).unwrap();
    frame.patterns[0].dashes = vec![0.; MAX_DASHES + 1];
    assert!(craft_dwg::direct::write(&frame).unwrap().is_none());
}

#[test]
fn native_fill_holes_patterns_and_rejections() {
    use cadcraft_doc::{Hatch, HatchLoop, library};
    crate::dwg_worker::allow_in_process();
    let mut d = sample(true);
    for solid in [true, false] {
        let h = Hatch {
            pattern: if solid { "SOLID" } else { "ANSI33" }.into(),
            solid,
            scale: if solid { 1. } else { 2. },
            angle: if solid { 0. } else { 0.25 },
            style: 1,
            elevation: 3.,
            origin: Vec2::ZERO,
            associative: false,
            gradient: None,
            background: None,
            pixel_size: None,
            pattern_lines: if solid { vec![] } else { library::drafting_pattern("ANSI33").unwrap().lines },
            loops: vec![
                HatchLoop {
                    vertices: vec![Vec2::ZERO, Vec2::new(20., 0.), Vec2::new(20., 20.), Vec2::new(0., 20.)]
                        .into_iter()
                        .map(PolyVertex::new)
                        .collect(),
                    outer: true,
                    boundary_flags: None,
                    sources: vec![],
                },
                HatchLoop {
                    vertices: vec![PolyVertex::with_bulge(Vec2::new(5., 10.), 1.), PolyVertex::with_bulge(Vec2::new(15., 10.), 1.)],
                    outer: false,
                    boundary_flags: None,
                    sources: vec![],
                },
            ],
        };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).unwrap();
    }
    direct_roundtrip(&d);
    let mut m = model(&d).unwrap();
    let Geometry::Hatch(f) = &mut m.objects.last_mut().unwrap().geometry else { panic!() };
    f.lines[0].offset[0] += 1.;
    assert!(!supported(&m));
    let bytes = craft_dwg::direct::write(&m).unwrap().unwrap();
    assert!(read_source(&bytes, Path::new("custom.dwg")).unwrap().1.is_some());
    let Geometry::Hatch(f) = &mut m.objects.last_mut().unwrap().geometry else { panic!() };
    f.paths[0].1[1][0] = f64::NAN;
    assert!(craft_dwg::direct::write(&m).unwrap().is_none());
    d.model.modify(Handle(261), |e| {
        if let EntityKind::Hatch(h) = &mut e.kind {
            h.associative = true;
        }
    });
    assert!(model(&d).is_none());
}

#[test]
fn native_dimensions_keep_definition_points_and_named_styles() {
    use cadcraft_doc::{DimKind, DimStyle, Dimension};
    crate::dwg_worker::allow_in_process();
    for metric in [true, false] {
        let mut d = sample(metric);
        let base = d.dim_styles.iter().last().unwrap().clone();
        d.dim_styles.push(DimStyle { name: "尺寸".into(), text_height: 3.5, arrow_size: 3., decimals: 1, scale: 2., ..base });
        d.header.set_str("DIMSTYLE", "尺寸");
        d.sync_dim_vars();
        for kind in [
            DimKind::Linear { rotation: 0.3 },
            DimKind::Aligned,
            DimKind::Radius,
            DimKind::Diameter,
            DimKind::Angular,
            DimKind::Angular3P,
            DimKind::Ordinate { x_type: true },
            DimKind::Ordinate { x_type: false },
            DimKind::ArcLength,
        ] {
            let radial = matches!(kind, DimKind::Radius | DimKind::Diameter);
            let a = Vec3::new(1., 2., 0.);
            let b = Vec3::new(4., 6., 0.);
            let dim = Dimension {
                kind,
                defpt: if radial { a } else { Vec3::new(3., 7., 0.) },
                p13: if radial { Vec3::ZERO } else { a },
                p14: if radial { Vec3::ZERO } else { b },
                p15: if radial { b } else { Vec3::ZERO },
                p16: if kind == DimKind::Angular { Vec3::new(1., 4., 0.) } else { Vec3::ZERO },
                text_mid: Vec3::new(4., 7., 0.),
                user_text_pos: true,
                text_rotation: 0.5,
                measurement: if kind == (DimKind::Ordinate { x_type: true }) { 2. } else { 5. },
                style: "尺寸".into(),
                text: "宽 <>".into(),
                block: None,
                insertion_point: Vec3::ZERO,
                overrides: Default::default(),
                assoc: vec![],
                marks: Default::default(),
            };
            d.add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
        }
        let back = direct_roundtrip(&d);
        assert_eq!(back.dim_styles, d.dim_styles);
        d.model.modify(Handle(261), |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.style = "missing".into();
            }
        });
        assert!(model(&d).is_none());
        d.model.modify(Handle(261), |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.style = "尺寸".into();
                dm.block = Some("*D1".into());
            }
        });
        assert!(model(&d).is_none());
        let mut display = Block::new("*D1");
        display.anonymous = true;
        display.entities.push(Entity {
            handle: d.new_handle(),
            common: Common::default(),
            kind: EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1., 1., 0.) }),
        });
        d.blocks.insert(display.name.clone(), std::sync::Arc::new(display));
        direct_roundtrip(&d);
        let mut renumbered = d.clone();
        let mut cache = renumbered.blocks.remove("*D1").unwrap();
        std::sync::Arc::make_mut(&mut cache).name = "*D42".into();
        renumbered.blocks.insert("*D42".into(), cache);
        renumbered.model.modify(Handle(261), |e| {
            if let EntityKind::Dimension(a) = &mut e.kind {
                a.block = Some("*D42".into());
            }
        });
        let data = write(&renumbered, "display.dwg").unwrap();
        let (back, bridge) = read_source(&data, Path::new("display.dwg")).unwrap();
        assert!(bridge.is_none());
        assert_eq!(back.blocks, d.blocks);
        assert_eq!(back.model, d.model);
        let line = d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(1., 2., 0.), b: Vec3::new(4., 6., 0.) })).unwrap();
        d.model.modify(Handle(262), |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                use cadcraft_doc::{AssocSnap, DimAssoc};
                dm.assoc = vec![
                    DimAssoc { point: "p13".into(), handle: line, snap: AssocSnap::Start },
                    DimAssoc { point: "p14".into(), handle: line, snap: AssocSnap::End },
                ];
            }
        });
        direct_roundtrip(&d);
        d.model.modify(line, |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                l.b.x += 1.;
            }
        });
        assert!(model(&d).is_none());
    }
}

#[test]
fn native_curves_keep_parameters_knots_weights_and_vertex_order() {
    use cadcraft_doc::{Ellipse, Polyline3d};
    use cadcraft_geom::Spline;
    crate::dwg_worker::allow_in_process();
    let mut d = sample(true);
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Ellipse(Ellipse { center: Vec3::new(1., 2., 3.), major: Vec3::new(6., 4., 0.), ratio: 0.25, start: 0.2, end: 4. }),
    )
    .unwrap();
    let mut s = Spline::from_control(vec![Vec2::ZERO, Vec2::new(1., 2.), Vec2::new(3., 4.), Vec2::new(6., 1.)], 2);
    s.weights = vec![1., 0.75, 2., 1.];
    d.add(&Space::Model, Common::default(), EntityKind::Spline(s.clone())).unwrap();
    d.add(
        &Space::Model,
        Common { layer: "建筑".into(), ..Default::default() },
        EntityKind::Polyline3d(Polyline3d { points: vec![Vec3::ZERO, Vec3::new(1., 2., 3.), Vec3::new(-4., 5., 6.)], closed: true }),
    )
    .unwrap();
    s.weights.clear();
    d.add(&Space::Model, Common::default(), EntityKind::Spline(s)).unwrap();
    direct_roundtrip(&d);
    let mut m = model(&d).unwrap();
    let Geometry::Curve(Curve::Spline { knots, .. }) = &mut m.objects.last_mut().unwrap().geometry else { panic!() };
    knots[2] = f64::INFINITY;
    assert!(craft_dwg::direct::write(&m).unwrap().is_none());
    d.add(&Space::Model, Common::default(), EntityKind::Spline(Spline::from_fit_points(&[Vec2::ZERO, Vec2::new(1., 1.), Vec2::new(3., 0.)])))
        .unwrap();
    direct_roundtrip(&d);
    d.model.modify(Handle(265), |e| {
        if let EntityKind::Spline(s) = &mut e.kind {
            s.control[0].x += 0.1;
        }
    });
    assert!(model(&d).is_none());
}

#[test]
fn native_layouts_keep_paper_owners_and_window_order() {
    use cadcraft_doc::{Layout, Viewport};
    crate::dwg_worker::allow_in_process();
    let mut d = sample(true);
    let mut l = Layout::new("详图", 3);
    l.page.paper = "ISO A4 (210.00 x 297.00 MM)".into();
    l.page.width_mm = 210.;
    l.page.height_mm = 297.;
    d.layouts.push(l);
    for (i, name) in ["Layout1", "Layout2", "详图"].into_iter().enumerate() {
        let sp = Space::Paper(name.into());
        let center = Vec3::new(30. + i as f64, 20., 0.);
        d.add(&sp, Common::default(), EntityKind::Circle(Circle { center, radius: 5. })).unwrap();
        let vp = Viewport {
            center,
            id: 2 + i as u32,
            width: 80.,
            height: 50.,
            view_height: 20.,
            view_center: Vec2::new(1., 2.),
            locked: i == 1,
            on: i != 2,
            twist: 0.25,
            ..Default::default()
        };
        d.add(&sp, Common::default(), EntityKind::Viewport(vp)).unwrap();
    }
    direct_roundtrip(&d);
    d.modify_entity(Handle(262), |e| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            v.clip = Some(Handle(261));
            v.frozen_layers = vec!["建筑".into(), "Defpoints".into()];
        }
    })
    .unwrap();
    direct_roundtrip(&d);
    d.modify_entity(Handle(262), |e| {
        if let EntityKind::Viewport(v) = &mut e.kind {
            v.clip = Some(Handle(263));
        }
    })
    .unwrap();
    assert!(model(&d).is_none());
}

#[test]
fn native_bare_source_low_handles_no_defpoints_and_custom_units() {
    use acadrust::{
        CadDocument, DxfVersion,
        entities::{EntityType, Line as NativeLine},
        types::{Vector2, Vector3},
    };
    crate::dwg_worker::allow_in_process();
    for version in [DxfVersion::AC1024, DxfVersion::AC1027, DxfVersion::AC1032] {
        let mut doc = CadDocument::with_version(version);
        doc.header.insertion_units = 6;
        doc.header.linear_unit_precision = 3;
        doc.header.angular_unit_format = 2;
        doc.header.angular_unit_precision = 4;
        doc.header.angle_direction = 1;
        doc.header.angle_base = 0.25;
        doc.header.linear_unit_format = 4;
        doc.header.fill_mode = false;
        doc.header.fillet_radius = 1.5;
        doc.header.mirror_text = true;
        doc.header.model_space_insertion_base = Vector3::new(1., 2., 3.);
        doc.header.model_space_limits_min = Vector2::new(-20., -10.);
        doc.header.model_space_limits_max = Vector2::new(800., 500.);
        let h = doc.add_entity(EntityType::Line(NativeLine::from_coords(0., 0., 0., 8., 3., 1.))).unwrap();
        let bytes = DwgWriter::write_to_vec(&doc).unwrap();
        let (mut d, bridge) = read_source(&bytes, Path::new("plain.dwg")).unwrap();
        assert!(bridge.is_none(), "{version:?} {h:?}");
        assert!(h.value() < 0x100);
        assert!(d.layer("Defpoints").is_none());
        assert_eq!(d.layouts.len(), 1);
        assert_eq!(d.foreign.dwg_source.as_ref(), bytes);
        assert!(model(&d).is_none());
        assert_eq!(d.header.i64("INSUNITS", 0), 6);
        assert_eq!(d.header.i64("LUPREC", 0), 3);
        assert_eq!(d.header.i64("AUNITS", 0), 2);
        assert_eq!(d.header.i64("AUPREC", 0), 4);
        assert_eq!(d.header.i64("LUNITS", 0), 4);
        assert_eq!(d.header.i64("FILLMODE", 1), 0);
        assert_eq!(d.header.f64("ANGBASE", 0.), 0.25);
        assert_eq!(d.header.f64("FILLETRAD", 0.), 1.5);
        assert_eq!(d.header.point("INSBASE"), Some(Vec3::new(1., 2., 3.)));
        assert_eq!(write(&d, "same.dwg").unwrap(), bytes);
        d.model.modify(Handle(h.value()), |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                l.b.x = 18.;
            }
        });
        let edited = write(&d, "changed.dwg").unwrap();
        assert!(edited.starts_with(version.as_str().as_bytes()));
        let (back, bridge) = read_source(&edited, Path::new("changed.dwg")).unwrap();
        assert!(bridge.is_none());
        assert_eq!(back.model, d.model);
        assert_eq!(back.header, d.header);
        let mut tail = bytes.clone();
        tail.extend_from_slice(b"protected suffix");
        let (mut protected, bridge) = read_source(&tail, Path::new("unverified.dwg")).unwrap();
        assert!(bridge.is_none());
        assert_eq!(write(&protected, "same.dwg").unwrap(), tail);
        protected.remove_entity(Handle(h.value())).unwrap();
        assert!(write(&protected, "unsafe.dwg").is_err());
    }
}

#[test]
fn native_associated_gradient_user_and_custom_fills() {
    use cadcraft_doc::{Gradient, Hatch, HatchLoop, library};
    crate::dwg_worker::allow_in_process();
    let mut d = sample(true);
    for (name, lines) in [
        ("SOLID", vec![]),
        ("_USER", library::user_defined_lines(true)),
        ("SHOP", vec![library::PatternLine { file: None, angle: 0., origin: (1., 2.), delta: (0., 3.), dashes: vec![2., -1.] }]),
    ] {
        let solid = name == "SOLID";
        let h = Hatch {
            pattern: name.into(),
            solid,
            scale: if solid { 1. } else { 2. },
            angle: if solid { 0.25 } else { 0. },
            style: 0,
            elevation: 0.,
            origin: Vec2::ZERO,
            associative: true,
            gradient: solid.then(|| Gradient {
                name: "CYLINDER".into(),
                color1: Color::True(Rgb(31, 60, 101)),
                color2: Color::Index(7),
                angle: 0.25,
                centered: false,
            }),
            background: None,
            pixel_size: None,
            pattern_lines: lines,
            loops: vec![HatchLoop {
                vertices: vec![PolyVertex::with_bulge(Vec2::new(-12.25, 0.), 1.), PolyVertex::with_bulge(Vec2::new(12.25, 0.), 1.)],
                outer: true,
                boundary_flags: None,
                sources: vec![Handle(258)],
            }],
        };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).unwrap();
        direct_roundtrip(&d);
    }
    d.model.modify(Handle(258), |e| {
        if let EntityKind::Circle(c) = &mut e.kind {
            c.radius = 1.;
        }
    });
    assert!(model(&d).is_none());
}

#[test]
fn native_mesh_indices_and_hidden_edges() {
    crate::dwg_worker::allow_in_process();
    let mut d = sample(true);
    let c = Vec3::new(1., 1., 3.);
    for last in [c, Vec3::new(0., 1., 2.)] {
        d.add(
            &Space::Model,
            Common::default(),
            EntityKind::Face3d(cadcraft_doc::Face3d { corners: [Vec3::ZERO, Vec3::new(1., 0., 1.), c, last], hidden_edges: 5 }),
        )
        .unwrap();
    }
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::PolyfaceMesh(cadcraft_doc::PolyfaceMesh {
            vertices: vec![Vec3::ZERO, Vec3::new(1., 0., 0.), Vec3::new(1., 1., 0.), Vec3::new(0., 1., 0.), Vec3::new(0., 0., 2.)],
            faces: vec![[1, -2, 3, 4], [-1, 2, 5, 0]],
        }),
    )
    .unwrap();
    direct_roundtrip(&d);
    let mut m = model(&d).unwrap();
    let Geometry::Curve(Curve::Mesh { faces, .. }) = &mut m.objects.last_mut().unwrap().geometry else { panic!() };
    faces[0][0] = i16::MIN;
    assert!(craft_dwg::direct::write(&m).unwrap().is_none());
}

#[test]
fn native_custom_plot_window_and_paper_units() {
    crate::dwg_worker::allow_in_process();
    let mut d = sample(true);
    let page = &mut d.layouts[0].page;
    page.paper = "ISO A3 (297.00 x 420.00 MM)".into();
    page.width_mm = 297.;
    page.height_mm = 420.;
    page.landscape = false;
    page.margins_mm = [6., 7., 8., 9.];
    page.lineweights = false;
    page.center = true;
    page.show_plot_styles = true;
    page.plot_style_table = "施工.ctb".into();
    page.plot_window = [1., 2., 101., 202.];
    page.plot_area = "window".into();
    page.scale = 0.25;
    let p = &mut d.layouts[1].page;
    p.paper_mm = Some(false);
    p.plot_area = "extents".into();
    p.scale_to_fit = true;
    direct_roundtrip(&d);
    d.layouts[0].page.plot_window[2] = 0.;
    assert!(model(&d).is_none());
}

#[test]
fn native_metric_source_with_standard_style_and_paper_entities() {
    use acadrust::{
        CadDocument,
        entities::{EntityType, Line as NativeLine},
    };
    crate::dwg_worker::allow_in_process();
    let mut doc = CadDocument::new();
    doc.header.measurement = 1;
    doc.header.insertion_units = 4;
    let h = doc.add_paper_space_entity(EntityType::Line(NativeLine::from_coords(0., 0., 0., 10., 0., 0.))).unwrap();
    let bytes = DwgWriter::write_to_vec(&doc).unwrap();
    let (mut d, bridge) = read_source(&bytes, Path::new("plain.dwg")).unwrap();
    assert!(bridge.is_none());
    assert_eq!(d.header.i64("MEASUREMENT", 0), 1);
    assert_eq!(d.header.str("DIMSTYLE", ""), "Standard");
    assert!(d.dim_style("ISO-25").is_none());
    d.modify_entity(Handle(h.value()), |e| {
        if let EntityKind::Line(l) = &mut e.kind {
            l.b.x = 12.;
        }
    })
    .unwrap();
    let changed = write(&d, "changed.dwg").unwrap();
    assert_ne!(changed, bytes);
    let (back, bridge) = read_source(&changed, Path::new("changed.dwg")).unwrap();
    assert!(bridge.is_none());
    assert_eq!(back.layouts, d.layouts);
    assert_eq!(back.header, d.header);
}

fn dictionary_free_plans(version: acadrust::DxfVersion, count: usize, plotted: bool) -> (Vec<u8>, acadrust::Handle) {
    use acadrust::{
        CadDocument,
        entities::{EntityType, Line as NativeLine, Viewport},
        objects::ObjectType,
        types::Vector3,
    };
    let mut doc = CadDocument::with_version(version);
    doc.header.measurement = 1;
    doc.header.insertion_units = 4;
    for n in 2..=count {
        doc.add_layout(&format!("Tab{n}")).unwrap();
    }
    if plotted {
        for o in doc.objects.values_mut() {
            if let ObjectType::Layout(l) = o
                && l.name != "Model"
            {
                l.paper_size = "ISO_A3".into();
                l.paper_width = 420.;
                l.paper_height = 297.;
                l.plot_flags.use_standard_scale = true;
                l.plot_paper_units = 1;
                l.plot_margin_bottom = 7.;
            }
        }
    }
    let tab = if count == 1 { "Layout1".to_owned() } else { format!("Tab{count}") };
    let h = doc.add_entity_to_layout(EntityType::Line(NativeLine::from_coords(0., 0., 0., 12., 6., 0.)), &tab).unwrap();
    if count > 1 {
        let mut view = Viewport::with_size(Vector3::new(120., 90., 0.), 80., 50.);
        view.id = 2;
        view.view_height = 40.;
        view.status.is_on = true;
        view.status.is_off = false;
        doc.add_entity_to_layout(EntityType::Viewport(Box::new(view)), &tab).unwrap();
        for e in doc.entities_mut() {
            e.common_mut().entity_mode = Some(0);
        }
    }
    let bytes = DwgWriter::write_to_vec(&doc).unwrap();
    (bytes, h)
}

#[test]
fn native_dictionary_free_profiles_preserve_paper_owners_and_plot_settings() {
    use acadrust::DxfVersion;
    crate::dwg_worker::allow_in_process();
    for (version, count, plotted) in [(DxfVersion::AC1024, 1, true), (DxfVersion::AC1027, 3, false), (DxfVersion::AC1032, 8, true)] {
        let (bytes, h) = dictionary_free_plans(version, count, plotted);
        let r = crate::read_detailed(&bytes, Path::new("plans.dwg"), &Default::default()).unwrap();
        assert_eq!(r.dwg_admission, Some("source-exact"), "{version:?} {count}");
        assert!(r.bridge.is_none());
        let mut d = r.drawing;
        assert_eq!(d.layouts.len(), count);
        assert_eq!(d.header.str("DIMSTYLE", ""), "Standard");
        assert!(d.layer("Defpoints").is_none());
        assert_eq!(d.layouts[count - 1].entities.len(), if count > 1 { 2 } else { 1 });
        assert_eq!(write(&d, "same.dwg").unwrap(), bytes);
        assert!(model(&d).is_none());
        let profile = if plotted { Profile::Paper } else { Profile::Plain };
        assert_eq!(Profile::from_marker(&d.foreign.dwg_records), Some(profile));
        let projection = project_model(&d, true).unwrap();
        assert!(craft_dwg::direct::write(&projection).unwrap().is_none());
        if plotted {
            assert_eq!(d.layouts[0].page.paper, "ISO A3");
            d.layouts[0].page.margins_mm[1] = 9.;
        } else {
            let mut wrong = d.clone();
            wrong.layouts[0].page.width_mm += 10.;
            assert!(write(&wrong, "unsafe.dwg").is_err());
        }
        d.modify_entity(Handle(h.value()), |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                l.b.x = 24.;
            }
        })
        .unwrap();
        let edited = write(&d, "edited.dwg").unwrap();
        assert_ne!(edited, bytes);
        assert!(edited.starts_with(version.as_str().as_bytes()));
        let back = crate::read_detailed(&edited, Path::new("edited.dwg"), &Default::default()).unwrap();
        assert_eq!(back.dwg_admission, Some("source-exact"));
        assert_eq!(back.drawing.layouts, d.layouts);
        assert_eq!(back.drawing.header, d.header);
        let mut wrong = d.clone();
        std::sync::Arc::make_mut(&mut wrong.foreign).dwg_records = if plotted { Profile::Plain } else { Profile::Paper }.marker().into();
        assert!(write(&wrong, "wrong.dwg").is_err());
    }
}

#[test]
fn native_admission_distinguishes_view_only_and_compatibility() {
    use crate::roundtrip::corpus::{CorpusOptions, CorpusReport, check_bytes};
    use acadrust::{CadDocument, DxfVersion, objects::ObjectType};
    crate::dwg_worker::allow_in_process();
    let opts = CorpusOptions { census: false, cross_format: false, probe_native_edit: true, ..Default::default() };
    let mut doc = CadDocument::with_version(DxfVersion::AC1027);
    let mut bytes = DwgWriter::write_to_vec(&doc).unwrap();
    let mut report = CorpusReport::default();
    assert!(!report.native_dwg_failures().is_empty());
    report.files.push(check_bytes(&bytes, "exact.dwg", &opts));
    assert!(report.native_dwg_failures().is_empty());
    assert_eq!(report.files[0].dwg_edit_probe, Some("ltscale-verified"));
    report.files[0].routes[0].dwg_reopen_version = Some("AC1032".into());
    assert_eq!(report.native_dwg_failures().len(), 1);
    report.files.clear();
    bytes.extend_from_slice(b"retained");
    let view = check_bytes(&bytes, "view.dwg", &opts);
    assert!(view.dwg_edit_probe.is_none());
    assert_eq!(view.dwg_reader, Some("native-source"));
    assert_eq!(view.dwg_admission, Some("source-view-only"));
    assert_eq!(view.routes[0].dwg_reopen_admission, view.dwg_admission);
    assert!(view.routes[0].lossless());
    report.files.push(view);
    for o in doc.objects.values_mut() {
        if let ObjectType::Layout(l) = o
            && l.name != "Model"
        {
            l.plot_printer_name = "sample-device".into();
        }
    }
    let bytes = DwgWriter::write_to_vec(&doc).unwrap();
    let fallback = check_bytes(&bytes, "printer.dwg", &opts);
    assert_eq!(fallback.dwg_reader, Some("compatibility"));
    assert_eq!(fallback.dwg_admission, Some("template"));
    assert!(fallback.open_notes.iter().all(|n| !n.contains("template")));
    report.files.push(fallback);
    // A configured and an unset page cannot be silently promoted to the same profile.
    let mut mixed = CadDocument::new();
    let h = mixed.add_layout("Other").unwrap();
    let ObjectType::Layout(l) = mixed.objects.get_mut(&h).unwrap() else { panic!("expected layout") };
    l.paper_size = "A4".into();
    l.paper_width = 210.;
    l.paper_height = 297.;
    let mixed = DwgWriter::write_to_vec(&mixed).unwrap();
    assert_eq!(check_bytes(&mixed, "mixed.dwg", &opts).dwg_admission, Some("template"));
    let legacy = DwgWriter::write_to_vec(&CadDocument::with_version(DxfVersion::AC1021)).unwrap();
    assert_eq!(check_bytes(&legacy, "2007.dwg", &opts).dwg_admission, Some("version"));
    assert_eq!(report.native_dwg_failures().len(), 2);
    assert!(report.to_markdown().contains("DWG admission: `template`"));
    assert!(report.to_json().contains("dwgReopenAdmission"));
}

mod database;
