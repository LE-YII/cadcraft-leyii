//! Cross-layer smoke matrix: one real fixture per variant, not an assertion about every
//! possible subtype. A new EntityKind cannot compile here until it has a row and a test.
use cadcraft_engine::doc::{self, Block, Common, Drawing, Entity, EntityKind, Space};
use cadcraft_engine::geom::{Bounds2, Mat3, PolyVertex, Vec2, Vec3};
use cadcraft_engine::{Session, render, select};
use serde_json::{Value, json};
use std::sync::Arc;

const O: Vec3 = Vec3::ZERO;
const X: Vec3 = Vec3::new(8., 0., 0.);
const Y: Vec3 = Vec3::new(0., 4., 0.);
const XY: Vec3 = Vec3::new(8., 4., 0.);

fn command(id: &str, params: Value) -> EntityKind {
    let mut s = Session::new();
    s.execute(id, &params).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.model.len(), 1, "{id}");
    d.model.iter().next().unwrap().kind.clone()
}

fn hatch() -> EntityKind {
    let mut s = Session::new();
    s.execute("circle", &json!({"center":[0,0],"radius":4})).unwrap();
    s.execute("hatch", &json!({"points":[[0,0]],"pattern":"SOLID","associative":false})).unwrap();
    s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().kind.clone()
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Finite,
    Infinite,
    Paper,
    // An unmodelled record with no picture is retained but neither displayed nor moved.
    Raw,
}

fn check(kind: EntityKind, expected: &str, mode: Mode) {
    assert_eq!(variant(&kind), expected, "fixture produced the wrong kind");
    let mut d = Drawing::new_metric();
    if matches!(kind, EntityKind::Insert(_)) {
        let mut block = Block::new("Part");
        block.entities.push(Entity::new(d.new_handle(), EntityKind::Line(doc::Line { a: O, b: X })));
        d.blocks.insert(block.name.clone(), Arc::new(block));
    }
    let space = if mode == Mode::Paper { Space::Paper("Layout1".into()) } else { Space::Model };
    let handle = d.add(&space, Common::default(), kind.clone()).unwrap();
    let visible = mode != Mode::Raw;
    let draw = |d: &Drawing| {
        let entity = d.entity(handle).unwrap();
        let list = render::build_entities(d, [entity.as_ref()], &render::Options::default());
        assert!(!list.truncated);
        assert_eq!(list.prims.iter().any(|p| p.handle == handle), visible, "render");
        assert!(list.verts.iter().chain(&list.tris).all(|p| p.is_finite()));
        if mode == Mode::Infinite {
            // Infinite primitives store a base point and a direction, not finite bounds.
            list.verts[0]
        } else {
            assert_eq!(!list.bounds.is_empty(), visible, "bounds");
            list.bounds.center()
        }
    };
    let selected = |d: &Drawing, at: Vec2| {
        let window = Bounds2::new(at, at).expand(100.);
        select::select_window(d, &space, window, true).contains(&handle)
    };
    let before = draw(&d);
    assert_eq!(selected(&d, Vec2::ZERO), visible, "selection at source");
    assert_eq!(kind.transforms(), visible);
    let delta = Vec2::new(400., 300.);
    d.modify_entity(handle, |e| e.kind.transform(&Mat3::translate(delta))).unwrap();
    let after = draw(&d);
    if visible {
        assert!(after.near(before + delta, 1e-6), "rendered anchor {before:?} -> {after:?}");
        assert!(selected(&d, delta), "not selectable after translation");
    } else {
        assert_eq!(d.entity(handle).unwrap().kind, kind);
    }
    assert!(!selected(&d, Vec2::ZERO), "stale selection after translation");

    // write_dxf always emits R2000, whose documented MULTILEADER fallback splits the
    // object. Test native kind/handle retention in a format that can represent it.
    let options = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2018), binary: false };
    let encoded = cadcraft_io::write_with(&d, "matrix.dxf", &options).unwrap();
    let restored = cadcraft_io::read_dxf(&encoded).unwrap();
    let entity = restored.space(&space).unwrap().iter().find(|e| e.handle == handle).expect("DXF lost handle or space");
    assert_eq!(variant(&entity.kind), expected, "DXF changed entity kind");
    draw(&restored);
    if let EntityKind::Unknown(raw) = &entity.kind {
        assert_eq!(raw.dxf_type, "CC_CUSTOM");
        assert!(raw.tags.iter().any(|t| t.code == 1 && t.value == "keep me"));
    } else {
        assert!(selected(&restored, delta), "DXF lost translated geometry");
    }
}

macro_rules! matrix {
    ($($kind:ident => $test:ident, $mode:ident, $fixture:expr;)*) => {
        // Do not use dxf_name(): POLYLINE is shared by Polyline3d and PolyfaceMesh.
        fn variant(kind: &EntityKind) -> &'static str {
            match kind { $(EntityKind::$kind(_) => stringify!($kind),)* }
        }
        $(#[test] fn $test() { check($fixture, stringify!($kind), Mode::$mode); })*
    };
}

matrix! {
    Line => line, Finite, EntityKind::Line(doc::Line { a: O, b: X });
    Point => point, Finite, EntityKind::Point(doc::Point { p: X, angle: 0. });
    Circle => circle, Finite, EntityKind::Circle(doc::Circle { center: O, radius: 3. });
    Arc => arc, Finite, EntityKind::Arc(doc::Arc { center: O, radius: 3., start: 0., end: 2. });
    Ellipse => ellipse, Finite, EntityKind::Ellipse(doc::Ellipse { center: O, major: X, ratio: 0.5, start: 0., end: std::f64::consts::TAU });
    LwPolyline => lw_polyline, Finite, command("pline", json!({"vertices":[[0,0],[8,0],[8,4]]}));
    Polyline3d => polyline_3d, Finite, EntityKind::Polyline3d(doc::Polyline3d { points: vec![O,X,XY], closed: false });
    Spline => spline, Finite, command("spline", json!({"control":[[0,0],[3,5],[5,2],[9,0]]}));
    Helix => helix, Finite, command("helix", json!({"center":[0,0],"baseRadius":3}));
    Ray => ray, Infinite, EntityKind::Ray(doc::RayLine { base: O, dir: Vec3::new(1.,0.,0.) });
    XLine => xline, Infinite, EntityKind::XLine(doc::RayLine { base: X, dir: Vec3::new(1.,0.,0.) });
    Text => text, Finite, command("text", json!({"at":[0,0],"text":"A","height":2}));
    MText => mtext, Finite, command("mtext", json!({"at":[0,0],"text":"NOTE","height":2}));
    AttDef => attdef, Finite, command("attdef", json!({"tag":"TAG","at":[0,0]}));
    Insert => insert, Finite, EntityKind::Insert(serde_json::from_value(json!({"block":"Part","insert":[2,1,0]})).unwrap());
    Dimension => dimension, Finite, command("dimlinear", json!({"p1":[0,0],"p2":[10,0],"at":[0,5]}));
    MLine => mline, Finite, command("mline", json!({"points":[[0,0],[10,0]]}));
    Leader => leader, Finite, command("leader", json!({"points":[[0,0],[8,4]]}));
    MLeader => mleader, Finite, command("mleader", json!({"points":[[0,0],[8,4]],"text":"A"}));
    Hatch => filled_hatch, Finite, hatch();
    Solid => solid, Finite, EntityKind::Solid(doc::Solid { corners: [O,X,Y,XY] });
    Trace => trace, Finite, EntityKind::Trace(doc::Solid { corners: [O,X,Y,XY] });
    Face3d => face_3d, Finite, EntityKind::Face3d(doc::Face3d { corners:[O,X,XY,Y], hidden_edges:0 });
    PolyfaceMesh => polyface_mesh, Finite, EntityKind::PolyfaceMesh(doc::PolyfaceMesh { vertices:vec![O,X,XY,Y], faces:vec![[1,2,3,4]] });
    Region => region, Finite, EntityKind::Region(doc::Region::from_loop([O,X,XY,Y].map(|p| PolyVertex::new(p.xy())).to_vec()));
    Viewport => viewport, Paper, EntityKind::Viewport(serde_json::from_value(json!({"center":[5,5,0],"width":8,"height":4,"viewCenter":[0,0],"viewHeight":4,"id":2})).unwrap());
    Image => image_frame, Finite, EntityKind::Image(serde_json::from_value(json!({"insert":[0,0,0],"u":[1,0,0],"v":[0,1,0],"size":[8,4],"path":"missing.png"})).unwrap());
    Wipeout => wipeout, Finite, EntityKind::Wipeout(doc::Wipeout { boundary: [O,X,XY,Y].map(|p| p.xy()).to_vec() });
    Table => table, Finite, command("table", json!({"at":[0,0],"rows":2,"cols":2}));
    Tolerance => tolerance, Finite, command("tolerance", json!({"at":[1,1],"symbol":"flatness","tol1":"0.1"}));
    Unknown => raw_record, Raw, EntityKind::Unknown(doc::Unknown { dxf_type: "CC_CUSTOM".into(), tags:vec![doc::RawTag {code:1, value:"keep me".into()}], graphics:vec![] });
}
