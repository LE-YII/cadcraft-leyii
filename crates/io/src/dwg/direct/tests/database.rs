use super::*;
use acadrust::{
    CadDocument, DxfVersion, Handle as Id,
    entities::{EntityType, Insert as Instance, Line as Segment},
    tables::{BlockRecord, LineType, LineTypeComplexContent, LineTypeComplexData, LineTypeElement},
    types::Vector3,
};

fn original(version: DxfVersion) -> CadDocument {
    let mut doc = CadDocument::with_version(version);
    doc.ensure_subdictionary("PROJECT_INFO");
    doc.header.polyline_width = 0.375;
    doc.header.point_display_mode = 35;
    doc.header.point_display_size = -3.;
    doc.header.current_entity_linetype_scale = 1.5;
    doc.summary_info.title = "Site plan".into();
    let mut style = acadrust::tables::TextStyle::new("Site");
    style.font_file = "txt.shx".into();
    style.handle = Id::new(0x410);
    style.xref_block_record_handle = doc.text_styles.handle();
    let mut pattern = LineType::new("FENCE");
    pattern.handle = Id::new(0x260);
    pattern.pattern_length = 5.;
    pattern.elements = vec![
        LineTypeElement { length: 3., complex: None },
        LineTypeElement {
            length: -2.,
            complex: Some(LineTypeComplexData {
                content: LineTypeComplexContent::Text { text: "X".into() },
                style_handle: style.handle,
                scale: 0.5,
                offset: [0., 0.25],
                ..Default::default()
            }),
        },
    ];
    let mut layer = acadrust::tables::Layer::new("Boundary");
    layer.handle = Id::new(0x320);
    layer.line_type = pattern.name.clone();
    doc.layers.add(layer).unwrap();
    doc.text_styles.add(style).unwrap();
    doc.line_types.add(pattern).unwrap();
    for id in [0xABC, 0x120, 0xD05] {
        let mut line = Segment::from_coords(0., 2., 0., 30., 10., 0.);
        line.common.handle = Id::new(id);
        line.common.layer = "Boundary".into();
        doc.add_entity(EntityType::Line(line)).unwrap();
    }
    doc
}
fn retained(data: &[u8]) -> Drawing {
    let (d, bridge) = read_source(data, Path::new("retained.dwg")).unwrap();
    assert!(bridge.is_none(), "{:?}", crate::roundtrip::corpus::check_bytes(data, "retained.dwg", &Default::default()).dwg_admission);
    assert!(Profile::from_marker(&d.foreign.dwg_records).unwrap().database());
    assert_eq!(d.foreign.dwg_source.as_ref(), data);
    assert_eq!(write(&d, "copy.dwg").unwrap(), data);
    d
}
fn decode(data: &[u8]) -> CadDocument {
    DwgReader::from_stream(Cursor::new(data)).read().unwrap()
}

#[test]
fn sparse_database_edits_keep_other_properties_tables_and_dictionary() {
    crate::dwg_worker::allow_in_process();
    for version in [DxfVersion::AC1024, DxfVersion::AC1027, DxfVersion::AC1032] {
        let data = DwgWriter::write_to_vec(&original(version)).unwrap();
        let old = decode(&data);
        let mut d = retained(&data);
        assert_eq!(d.header.i64("PDMODE", 0), 35);
        assert_eq!(d.header.f64("PDSIZE", 0.), -3.);
        assert_eq!(d.header.f64("CELTSCALE", 0.), 1.5);
        let dash = &d.linetype("FENCE").unwrap().pattern[1];
        assert_eq!(dash.text.as_deref(), Some("X"));
        assert_eq!(dash.style.as_deref(), Some("Site"));
        assert_eq!(dash.offset, Vec2::new(0., 0.25));
        d.header.set_i64("PDMODE", 66);
        d.header.set_i64("DIMDEC", 2);
        d.header.set_i64("DIMTIH", 0);
        d.header.set_i64("DIMTAD", 1);
        d.header.set_f64("DIMSCALE", 2.5);
        d.layers[1].locked = true;
        d.layers[1].color = Color::Index(2);
        d.text_styles[1].width_factor = 0.8;
        d.linetypes.last_mut().unwrap().pattern[0].length = 4.;
        d.model.modify(Handle(0xabc), |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                l.b.x = 75.;
            }
        });
        let data = write(&d, "patch.dwg").unwrap();
        let after = decode(&data);
        assert_eq!(after.version, version);
        assert_eq!(after.header.polyline_width, 0.375);
        assert_eq!(after.objects, old.objects);
        assert_eq!(after.block_records, old.block_records);
        assert_eq!(after.layers.get("Boundary").unwrap().handle, Id::new(0x320));
        assert_eq!(after.text_styles.get("Site").unwrap().handle, Id::new(0x410));
        assert_eq!(after.text_styles.get("Site").unwrap().xref_block_record_handle, after.text_styles.handle());
        assert_eq!(after.line_types.get("FENCE").unwrap().handle, Id::new(0x260));
        for id in [0x120, 0xd05] {
            assert_eq!(after.get_entity(Id::new(id)), old.get_entity(Id::new(id)));
        }
        let mut back = retained(&data);
        assert_eq!(back.model, d.model);
        assert_eq!(back.header, d.header);
        assert_eq!(back.layers, d.layers);
        assert_eq!(back.linetypes, d.linetypes);
        assert_eq!(back.text_styles, d.text_styles);
        back.header.set_f64("LTSCALE", 2.);
        assert_eq!(decode(&write(&back, "again.dwg").unwrap()).header.linetype_scale, 2.);
    }
}
#[test]
fn database_rejects_reparenting_unsupported_edits_and_unaccounted_bytes() {
    crate::dwg_worker::allow_in_process();
    let mut data = DwgWriter::write_to_vec(&original(DxfVersion::AC1027)).unwrap();
    let d = retained(&data);
    let mut changed = d.clone();
    let removed = changed.remove_entity(Handle(0x120)).unwrap();
    assert!(write(&changed, "removed.dwg").is_err());
    changed.layouts[0].entities.push((*removed).clone());
    assert!(write(&changed, "reparented.dwg").is_err());
    let mut changed = d.clone();
    changed.linetypes.last_mut().unwrap().pattern[1].text = Some("Y".into());
    assert!(write(&changed, "unsupported.dwg").is_err());
    assert!(write_with(&d, "version.dwg", &SaveOptions { version: Some(Version::R2018), binary: false }).is_err());
    let mut changed = d.clone();
    std::sync::Arc::make_mut(&mut changed.foreign).dwg_records = Profile::Plain.marker().into();
    changed.header.set_f64("TEXTSIZE", 9.);
    assert!(write(&changed, "forged.dwg").is_err());
    data.extend_from_slice(b"unmapped");
    let mut d = retained(&data);
    d.header.set_f64("TEXTSIZE", 9.);
    assert!(write(&d, "trailing.dwg").is_err());
}
#[test]
fn database_reattaches_out_of_order_attributes_by_tag_without_reallocating() {
    crate::dwg_worker::allow_in_process();
    let mut doc = decode(&write(&tagged(), "tags.dwg").unwrap());
    doc.ensure_subdictionary("Plant");
    let h = Id::new(259);
    let EntityType::Insert(i) = doc.get_entity_mut(h).unwrap() else { panic!() };
    i.attributes.swap(0, 1);
    i.attributes[0].common.handle = Id::new(0x170);
    i.attributes[1].common.handle = Id::new(0x271);
    i.seqend_handle = Some(Id::new(0x600));
    let data = DwgWriter::write_to_vec(&doc).unwrap();
    let mut d = retained(&data);
    d.model.modify(Handle(h.value()), |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            assert_eq!(i.attribs[1].tag, "ID");
            i.attribs[1].text.value = "P-88".into();
        }
    });
    let data = write(&d, "value.dwg").unwrap();
    let saved = decode(&data);
    let EntityType::Insert(i) = saved.get_entity(h).unwrap() else { panic!() };
    assert_eq!(i.attributes[1].value, "P-88");
    assert_eq!(i.attributes[0].common.handle, Id::new(0x170));
    assert_eq!(i.attributes[1].common.handle, Id::new(0x271));
    assert_eq!(i.attributes[1].common.owner_handle, h);
    assert_eq!(i.seqend_handle, Some(Id::new(0x600)));
    assert_eq!(retained(&data).model, d.model);
}
#[test]
fn database_static_anonymous_array_preserves_block_and_instance_identity() {
    crate::dwg_worker::allow_in_process();
    let mut doc = CadDocument::new();
    let mut b = BlockRecord::new("*U0");
    b.flags.anonymous = true;
    b.handle = Id::new(0x441);
    b.block_entity_handle = Id::new(0x561);
    b.block_end_handle = Id::new(0x602);
    let mut line = Segment::from_coords(0., 0., 0., 2., 1., 0.);
    line.common.owner_handle = b.handle;
    line.common.handle = Id::new(0x722);
    doc.block_records.add(b).unwrap();
    doc.add_entity(EntityType::Line(line)).unwrap();
    let mut i = Instance::new("*U0", Vector3::new(9., 8., 0.));
    i.common.handle = Id::new(0x841);
    i.column_count = 3;
    i.column_spacing = 10.;
    doc.add_entity(EntityType::Insert(i)).unwrap();
    let data = DwgWriter::write_to_vec(&doc).unwrap();
    let mut d = retained(&data);
    assert!(d.blocks["*U0"].anonymous);
    d.model.modify(Handle(0x841), |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            assert_eq!(i.cols, 3);
            i.insert.y = 11.;
            i.col_spacing = 12.;
        }
    });
    let saved = write(&d, "array.dwg").unwrap();
    assert_eq!(decode(&saved).block_records, decode(&data).block_records);
    assert_eq!(retained(&saved).model, d.model);
}
#[test]
fn layer_descriptions_and_native_minserts_roundtrip_without_dxf() {
    crate::dwg_worker::allow_in_process();
    let mut d = assembly();
    d.layers[0].description = "测量基准".into();
    let id = d.model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    d.model.modify(id, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.cols = 3;
            i.rows = 2;
            i.col_spacing = 6.;
            i.row_spacing = 4.;
        }
    });
    direct_roundtrip(&d);
}

#[test]
fn database_reference_guard_preserves_xrecord_and_blocks_target_edits() {
    use acadrust::objects::{ObjectType, XRecord};
    crate::dwg_worker::allow_in_process();
    let mut doc = original(DxfVersion::AC1032);
    let parent = doc.get_subdictionary("PROJECT_INFO").unwrap();
    let mut x = XRecord::new();
    x.owner = parent;
    x.handle = doc.allocate_handle();
    let h = x.handle;
    x.add_string(1, "Site perimeter");
    x.add_handle(330, Id::new(0x120));
    let Some(ObjectType::Dictionary(dict)) = doc.objects.get_mut(&parent) else { panic!() };
    dict.add_entry("Boundary", h);
    doc.objects.insert(h, ObjectType::XRecord(x));
    let data = DwgWriter::write_to_vec(&doc).unwrap();
    let mut d = retained(&data);
    d.model.modify(Handle(0xabc), |e| e.common.color = Color::Index(3));
    let edited = write(&d, "independent.dwg").unwrap();
    assert_eq!(decode(&data).objects.get(&h), decode(&edited).objects.get(&h));
    d.model.modify(Handle(0x120), |e| e.common.color = Color::Index(5));
    assert!(write(&d, "dependent.dwg").is_err());
}

#[test]
fn database_marker_cannot_switch_the_write_strategy_of_a_template() {
    crate::dwg_worker::allow_in_process();
    let mut doc = CadDocument::with_version(DxfVersion::AC1027);
    doc.add_entity(EntityType::Line(Segment::from_coords(0., 0., 0., 4., 5., 0.))).unwrap();
    let source = DwgWriter::write_to_vec(&doc).unwrap();
    let mut d = read(&source, "plain.dwg").unwrap();
    assert_eq!(d.foreign.dwg_records.as_ref(), Profile::Plain.marker());
    std::sync::Arc::make_mut(&mut d.foreign).dwg_records = Profile::DatabasePlain.marker().into();
    d.header.set_f64("LTSCALE", 2.);
    assert!(write(&d, "switch.dwg").is_err());
}
