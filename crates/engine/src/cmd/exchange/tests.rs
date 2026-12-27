use super::import::import_drawing;
use super::publish::{book_work_fits, model_visits};
use super::set_pdf_import;
use crate::Session;
use crate::cmd::file::pdf::units_per_mm;
use crate::cmd::file::{base64_decode, base64_encode, deliver_file, install_test_io};
use crate::cmd::resolve_alias;
use cadcraft_doc::{Block, Circle, Common, Drawing, Entity, EntityKind, Handle, Insert, Layer, Line, Space};
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use serde_json::{Value, json};
use std::sync::Arc;

static DELIVERED: std::sync::Mutex<Vec<(String, String, usize)>> = std::sync::Mutex::new(Vec::new());

fn record(name: &str, mime: &str, bytes: &[u8], delivery: crate::cmd::file::Delivery) -> std::result::Result<(), String> {
    assert_eq!(delivery, crate::cmd::file::Delivery::Export);
    DELIVERED.lock().map_err(|e| e.to_string())?.push((name.into(), mime.into(), bytes.len()));
    Ok(())
}

#[test]
fn web_export_delivers_a_download_instead_of_writing_a_path() {
    deliver_file("export", "Drawing1.svg", b"<svg/>", Some(record)).unwrap();
    deliver_file("export", "dir/Plan.pdf", b"%PDF", Some(record)).unwrap();
    let got = DELIVERED.lock().unwrap().clone();
    assert_eq!(got, [("Drawing1.svg".to_string(), "image/svg+xml".to_string(), 6), ("Plan.pdf".to_string(), "application/pdf".to_string(), 4)]);
    let e = deliver_file("export", "a.svg", b"x", None).unwrap_err().to_string();
    assert!(e.contains("base64"), "{e}");
}

fn session() -> Session {
    let mut s = Session::new();
    s.cmdline("line 0,0 100,0").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("circle 50,25 20").unwrap();
    s
}

fn install_test_pdf() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        assert!(
            set_pdf_import(|bytes, opts| {
                let mut drawing = Drawing::new_metric();
                drawing.read_notes.push("PDF: 1 raster image was not imported".into());
                if bytes == b"%PDF-1.7 vector" {
                    let expected = json!({ "unit": 25.4 / 72.0, "page": 2, "text": false, "fills": true, "lineweights": false });
                    if *opts != expected {
                        return Err(format!("unexpected PDF options: {opts}"));
                    }
                    drawing.add(&Space::Model, Common::default(), line((1.0, 0.0), (3.0, 0.0))).unwrap();
                }
                Ok((drawing, 3))
            }),
            "a competing test installed a PDF reader"
        );
    });
}

#[test]
fn scanned_pdf_does_not_open_or_import_as_an_empty_drawing() {
    install_test_pdf();
    let p = json!({ "data": base64_encode(b"%PDF-1.7 synthetic scan"), "name": "scan.pdf" });
    let mut s = session();
    let before = (s.docs.len(), s.active, s.doc().unwrap().model.handles(), s.selection());
    for cmd in ["open", "import", "pdfimport"] {
        let error = s.execute(cmd, &p).unwrap_err().to_string();
        let page = if cmd == "open" { "PDF page 1" } else { "the selected PDF page" };
        assert!(
            error.contains(&format!("{page} has no editable vector content")) && error.contains("manual tracing") && error.contains("raster image"),
            "{error}"
        );
        assert_eq!((s.docs.len(), s.active, s.doc().unwrap().model.handles(), s.selection()), before, "{cmd}");
    }
}

#[test]
fn import_and_pdfimport_preserve_page_options_placement_and_undo() {
    install_test_pdf();
    let p = json!({ "data": base64_encode(b"%PDF-1.7 vector"), "name": "pages.pdf", "page": 2,
        "text": false, "fills": true, "lineweights": false, "at": [10, 0], "scale": 2 });
    for cmd in ["import", "pdfimport"] {
        let mut s = session();
        s.doc_mut().unwrap().header.set_i64("INSUNITS", 4);
        let before = s.doc().unwrap().model.handles();
        let r = s.execute(cmd, &p).unwrap();
        assert_eq!((r["page"].as_u64(), r["pages"].as_u64()), (Some(2), Some(3)));
        assert_eq!(r["warnings"], json!(["PDF: 1 raster image was not imported"]));
        let selected = s.selection();
        assert_eq!(selected.len(), 1);
        let EntityKind::Line(l) = &s.doc().unwrap().entity(selected[0]).unwrap().kind else { panic!("expected a line") };
        assert_eq!((l.a.x, l.b.x), (12.0, 16.0));
        s.execute("undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().model.handles(), before, "{cmd}");
    }
}

fn temp(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("cadcraft-exchange-{}-{name}", std::process::id()))
}

#[test]
fn export_writes_the_chosen_format_and_is_not_save_as() {
    install_test_io();
    let mut s = session();
    assert!(s.execute("export", &json!({})).is_err(), "a format or a path is required");
    assert!(s.execute("export", &json!({ "path": "x.txt" })).is_err());
    assert!(s.execute("export", &json!({ "format": "exe" })).is_err());
    let r = s.execute("export", &json!({ "format": ".SVG" })).unwrap();
    assert_eq!(r["format"], "svg");
    assert_eq!(base64_decode(r["data"].as_str().unwrap()).unwrap(), b"export.svg:2");
    let path = temp("out.png");
    let ps = path.to_string_lossy().to_string();
    let r = s.execute("export", &json!({ "path": ps })).unwrap();
    assert_eq!(r["format"], "png");
    assert_eq!(std::fs::read(&path).unwrap(), b"export.png:2");
    let _ = std::fs::remove_file(&path);
    let st = s.state().unwrap();
    assert!(st.path.is_none() && st.title == "Drawing1", "the drawing keeps its name");
    assert!(st.is_dirty(), "exporting does not save pending edits");
}

fn line(a: (f64, f64), b: (f64, f64)) -> EntityKind {
    EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })
}

fn block(name: &str, r: f64) -> Arc<Block> {
    let mut b = Block::new(name);
    b.entities.push(Entity::new(Handle(0x100), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: r })));
    Arc::new(b)
}

fn insert(name: &str) -> EntityKind {
    EntityKind::Insert(Insert {
        block: name.into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    })
}

#[test]
fn import_brings_objects_with_their_layers_and_blocks() {
    let mut src = Drawing::new_imperial();
    src.layers.push(Layer::new("WALLS"));
    src.blocks.insert("PART".into(), block("PART", 1.0));
    src.blocks.insert("NEW".into(), block("NEW", 2.0));
    src.blocks.insert("*U1".into(), block("*U1", 3.0));
    let walls = Common { layer: "WALLS".into(), ..Common::default() };
    src.add(&Space::Model, walls, line((0.0, 0.0), (10.0, 0.0))).unwrap();
    for b in ["PART", "NEW", "*U1"] {
        src.add(&Space::Model, Common::default(), insert(b)).unwrap();
    }

    let mut s = session();
    s.doc_mut().unwrap().blocks.insert("PART".into(), block("PART", 5.0));
    s.doc_mut().unwrap().blocks.insert("*U1".into(), block("*U1", 6.0));
    let r = import_drawing(&mut s, &src, Vec2::new(100.0, 0.0), 2.0, "parts.dxf").unwrap();
    assert_eq!(r["imported"], 4);
    assert_eq!(r["message"], "4 objects imported from parts.dxf");
    let d = s.doc().unwrap();
    assert_eq!(d.model.len(), 6);
    assert!(d.layer("WALLS").is_some());
    let mut handles: Vec<Handle> = d.model.handles();
    handles.sort();
    handles.dedup();
    assert_eq!(handles.len(), 6, "imported objects get handles of their own");
    let imported: Vec<&Entity> = d.model.iter().skip(2).map(|e| &**e).collect();
    match &imported[0].kind {
        EntityKind::Line(l) => {
            assert_eq!((l.a.x, l.b.x), (100.0, 120.0), "scaled about the origin, then moved");
            assert_eq!(imported[0].common.layer, "WALLS");
        }
        k => panic!("expected the line, got {k:?}"),
    }
    let names: Vec<String> = imported.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.block.clone()) } else { None }).collect();
    assert_eq!(names, ["PART", "NEW", "*U2"], "same-named blocks keep ours; generated ones get a new name");
    let radius = |n: &str| match d.block(n).and_then(|b| b.entities.iter().next().map(|e| e.kind.clone())) {
        Some(EntityKind::Circle(c)) => c.radius,
        _ => 0.0,
    };
    assert_eq!((radius("PART"), radius("NEW"), radius("*U1"), radius("*U2")), (5.0, 2.0, 6.0, 3.0));
    assert_eq!(s.selection().len(), 4);
    s.execute("undo", &json!({})).unwrap();

    // The JSON form checks its parameters before reading anything.
    install_test_io();
    for p in [json!({}), json!({ "data": "%%" }), json!({ "data": "", "scale": 0 }), json!({ "data": "", "at": "x" })] {
        assert!(s.execute("import", &p).is_err(), "{p}");
    }
}

/// IMPORT keeps the source's coordinates, so a drawing far from the view landed off screen
/// and left the canvas blank, with no sign of what was added (#2174). The view now moves to
/// the imported objects when none of them is in view, and stays when some of them are.
#[test]
fn import_brings_its_objects_into_view_when_none_of_them_is_in_it() {
    let from = |a: (f64, f64), b: (f64, f64)| {
        let mut src = Drawing::new_imperial();
        src.add(&Space::Model, Common::default(), line(a, b)).unwrap();
        src
    };
    let start = |twist: f64| {
        let mut s = session();
        s.viewport_px = (1500.0, 1000.0);
        s.state_mut().unwrap().set_view_quiet(crate::View { center: Vec2::new(50.0, 25.0), height: 60.0, twist });
        s
    };
    // Whether the view shows all of box `b`: both as they sit on the screen, turned by the
    // view's twist, the view over the 3:2 drawing area above.
    let shows = |s: &Session, b: Bounds2| {
        let v = s.state().unwrap().view();
        let c = v.center.rotate(v.twist);
        let half = Vec2::new(v.height * 1.5, v.height) * 0.5;
        Bounds2::new(c - half, c + half).contains_box(&Bounds2::from_points(b.corners().map(|p| p.rotate(v.twist))))
    };

    // Far from the view: the view moves to show all of it.
    let mut s = start(0.0);
    let far = Bounds2::new(Vec2::new(-3280.0, 6950.0), Vec2::new(-3215.0, 6963.0));
    let r = import_drawing(&mut s, &from((-3280.0, 6950.0), (-3215.0, 6963.0)), Vec2::ZERO, 1.0, "far.dxf").unwrap();
    assert_eq!(r["zoomed"], true);
    assert!(shows(&s, far), "the view {:?} shows {far:?}", s.state().unwrap().view());

    // Partly in view already: the view stays.
    let mut s = start(0.0);
    let before = s.state().unwrap().view();
    let r = import_drawing(&mut s, &from((90.0, 0.0), (900.0, 0.0)), Vec2::ZERO, 1.0, "near.dxf").unwrap();
    assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));

    // In view only as a turned view sees it: 35 above the centre is past the top of the
    // plain view (30 up), but a quarter turn lays it across, within 45 of the centre.
    let mut s = start(std::f64::consts::FRAC_PI_2);
    let before = s.state().unwrap().view();
    let r = import_drawing(&mut s, &from((50.0, 60.0), (50.0, 62.0)), Vec2::ZERO, 1.0, "turned.dxf").unwrap();
    assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));

    // Out of view as a turned view sees it: a line across, 75 below the centre, which the
    // quarter turn stands upright 75 to the side, past the 45 the view reaches. Taken
    // unturned, its length of 100 would reach into the view.
    let mut s = start(std::f64::consts::FRAC_PI_2);
    let r = import_drawing(&mut s, &from((0.0, -50.0), (100.0, -50.0)), Vec2::ZERO, 1.0, "across.dxf").unwrap();
    let across = Bounds2::new(Vec2::new(0.0, -50.0), Vec2::new(100.0, -50.0));
    assert_eq!(r["zoomed"], true);
    assert!(shows(&s, across), "the view {:?} shows {across:?}", s.state().unwrap().view());

    // One object on each side of the view: together their box covers it, but neither is in
    // it, so the view moves to show both.
    let mut s = start(0.0);
    let mut src = from((-1000.0, -1000.0), (-990.0, -990.0));
    src.add(&Space::Model, Common::default(), line((1000.0, 1000.0), (1010.0, 1010.0))).unwrap();
    let r = import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "apart.dxf").unwrap();
    let both = Bounds2::new(Vec2::new(-1000.0, -1000.0), Vec2::new(1010.0, 1010.0));
    assert_eq!(r["zoomed"], true);
    assert!(shows(&s, both), "the view {:?} shows {both:?}", s.state().unwrap().view());

    // A lone point far away, which has no size to fit, is centred at the same zoom.
    let mut s = start(0.0);
    let before = s.state().unwrap().view();
    let mut src = Drawing::new_imperial();
    let at = Vec2::new(-3000.0, 7000.0);
    let point = cadcraft_doc::Point { p: Vec3::new(at.x, at.y, 0.0), angle: 0.0 };
    src.add(&Space::Model, Common::default(), EntityKind::Point(point)).unwrap();
    let r = import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "point.dxf").unwrap();
    let v = s.state().unwrap().view();
    assert_eq!((r["zoomed"].as_bool(), v.center, v.height), (Some(true), at, before.height));

    // Objects on a frozen layer are not drawn, and ZOOM Extents leaves them out: the view
    // does not move to them.
    let mut s = start(0.0);
    let before = s.state().unwrap().view();
    let mut src = Drawing::new_imperial();
    let mut frozen = cadcraft_doc::Layer::new("FROZEN");
    frozen.frozen = true;
    src.layers.push(frozen);
    let on_frozen = Common { layer: "FROZEN".into(), ..Common::default() };
    src.add(&Space::Model, on_frozen, line((-3280.0, 6950.0), (-3215.0, 6963.0))).unwrap();
    let r = import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "frozen.dxf").unwrap();
    assert_eq!((r["imported"].as_u64(), r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(1), Some(false), before));

    // Objects out to the limits of a number, which no view can hold with a margin around
    // them, leave the view where it was, and the result says so.
    let mut s = start(0.0);
    let before = s.state().unwrap().view();
    let r = import_drawing(&mut s, &from((-f64::MAX, 1e300), (f64::MAX, 1e300)), Vec2::ZERO, 1.0, "huge.dxf").unwrap();
    assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));
    // The same in a view turned an eighth of a turn, and objects whose box with its margin
    // still fits in a number but whose corners, turned, don't: turning loses corners to the
    // overflow, and what is left is not the objects' box (review of #3792).
    let turned = [((-f64::MAX, 1e300), (f64::MAX, 1e300)), ((1.2e308, 1.3e308), (1.3e308, 1.3e308))].map(|(a, b)| {
        let mut s = start(std::f64::consts::FRAC_PI_4);
        let before = s.state().unwrap().view();
        let r = import_drawing(&mut s, &from(a, b), Vec2::ZERO, 1.0, "huge.dxf").unwrap();
        (r["zoomed"].as_bool(), s.state().unwrap().view() == before)
    });
    assert_eq!(turned, [(Some(false), true); 2]);
    // Objects whose box fits, on a canvas so narrow (1 pixel wide, 1000 high) that the view
    // holding their width would be taller than any number: the view is refused, stays, and
    // the result says so.
    let mut s = start(0.0);
    s.viewport_px = (1.0, 1000.0);
    let before = s.state().unwrap().view();
    let r = import_drawing(&mut s, &from((1e306, 0.0), (2e306, 0.0)), Vec2::ZERO, 1.0, "wide.dxf").unwrap();
    assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));

    // Through a layout viewport the view is the viewport's, which is part of the drawing.
    let mut s = start(0.0);
    s.execute("layout.new", &json!({ "name": "L" })).unwrap();
    s.execute("layout.set", &json!({ "name": "L" })).unwrap();
    s.execute("mspace", &json!({})).unwrap();
    let before = s.state().unwrap().view();
    let r = import_drawing(&mut s, &from((-3280.0, 6950.0), (-3215.0, 6963.0)), Vec2::ZERO, 1.0, "far.dxf").unwrap();
    assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));
}

/// A view turned an eighth of a turn covers a diamond of the world. A box beside the diamond
/// can still overlap the square that encloses the diamond, so judging by that square left such
/// an import off screen (review of #3792).
#[test]
fn import_beside_a_turned_view_is_brought_into_view() {
    // A square view of height 2 centred on (10, 5); the line's ends are given from that centre.
    let import = |a: (f64, f64), b: (f64, f64)| {
        let mut s = session();
        s.viewport_px = (1000.0, 1000.0);
        let v = crate::View { center: Vec2::new(10.0, 5.0), height: 2.0, twist: std::f64::consts::FRAC_PI_4 };
        s.state_mut().unwrap().set_view_quiet(v);
        let mut src = Drawing::new_imperial();
        src.add(&Space::Model, Common::default(), line((a.0 + 10.0, a.1 + 5.0), (b.0 + 10.0, b.1 + 5.0))).unwrap();
        let r = import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "turned.dxf").unwrap();
        (r["zoomed"].as_bool(), s.state().unwrap().view() != v)
    };
    // From its centre the view shows |x| + |y| <= 1.41 of the world, so it reaches x = 1.41
    // at most. A box from x = 1.6 is beside it, though the turned box's own enclosure on the
    // screen overlaps the view.
    assert_eq!(import((1.6, -1.0), (3.0, 1.0)), (Some(true), true));
    // A box from x = 1.2 holds (1.2, 0), inside the view near its corner: the view stays.
    assert_eq!(import((1.2, -0.2), (2.5, 0.2)), (Some(false), false));
    // A line across from (0, 1.2), inside the view: on the screen it runs up at an eighth of
    // a turn, and only its box turned with it there reaches the view.
    assert_eq!(import((0.0, 1.2), (3.0, 1.2)), (Some(false), false));
}

#[test]
fn preview_draws_the_sheet_as_it_plots() {
    let mut s = session();
    let r = s.execute("preview", &json!({ "width": 400 })).unwrap();
    assert_eq!((r["layout"].as_str(), r["width"].as_u64()), (Some("Model"), Some(400)));
    // Model space plots on ANSI A landscape in an imperial drawing.
    assert_eq!(r["height"], 309);
    let png = base64_decode(r["data"].as_str().unwrap()).unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    assert_eq!(png.get(16..24), Some(&[0, 0, 1, 144, 0, 0, 1, 53][..]), "IHDR is 400 x 309");
    let r = s.execute("preview", &json!({ "layout": "layout1", "paper": "A4", "landscape": true, "width": 600 })).unwrap();
    assert_eq!((r["layout"].as_str(), r["width"].as_u64(), r["height"].as_u64()), (Some("Layout1"), Some(600), Some(424)));
    assert_eq!(r["paper"], "ISO A4 (210.00 x 297.00 MM)");
    // The bare B5 is the ISO size it always was; the JIS sheet needs its explicit name, and the
    // Japanese postcards resolve by their names and their Japanese spelling.
    let r = s.execute("preview", &json!({ "layout": "layout1", "paper": "B5", "landscape": false, "width": 400 })).unwrap();
    assert_eq!(r["paper"], "ISO B5 (176.00 x 250.00 MM)");
    assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(400), Some(568)));
    let r = s.execute("preview", &json!({ "layout": "layout1", "paper": "B5 (JIS)", "landscape": false, "width": 400 })).unwrap();
    assert_eq!(r["paper"], "JIS B5 (182.00 x 257.00 MM)");
    assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(400), Some(565)));
    let r = s.execute("preview", &json!({ "layout": "layout1", "paper": "はがき", "landscape": false, "width": 200 })).unwrap();
    assert_eq!(r["paper"], "Japanese Postcard (100.00 x 148.00 MM)");
    assert_eq!(r["height"], 296);
    assert!(s.execute("preview", &json!({ "layout": "Nope" })).is_err());
    assert!(s.execute("preview", &json!({ "paper": "Nope" })).is_err());
    for p in [json!({ "scale": -1, "fit": false }), json!({ "scale": 1e-300, "fit": false }), json!({ "width": -5 }), json!({ "width": 1e30 })] {
        let _ = s.execute("preview", &p);
    }
}

#[test]
fn preview_applies_an_explicit_layout_scale() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("line", &json!({ "points": [[1.0, 1.0], [5.0, 1.0]] })).unwrap();
    let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
    let default = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
    assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false, "scale": 1 })), default, "scale 1 is the 1:1 default");
    assert_ne!(png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false, "scale": 0.5 })), default, "scale 0.5 is not 1:1");
}

/// A layout's saved page setup (plot window, scale to fit) shapes its preview by default, as
/// it shapes the PDF; `fit: false` still gives the plain 1:1 sheet (#2493).
#[test]
fn preview_uses_the_layouts_saved_page_setup_by_default() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("line", &json!({ "points": [[20.0, 5.0], [836.0, 589.0]] })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [0, 0, 0, 0] })).unwrap();
    let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
    let unsaved = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
    let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
    page.plot_area = "window".into();
    page.plot_window = [20.0, 5.0, 836.0, 589.0];
    page.scale_to_fit = true;
    let saved = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
    assert_ne!(saved, unsaved, "the saved window and scale to fit change the preview");
    assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false })), unsaved, "fit: false is the plain 1:1 sheet");
}

/// With a saved plot window the preview follows the page setup's centring (fitted or not) and an
/// explicit `scale` beats a saved scale to fit, as in the PDF.
/// A placed saved window shows only inside the printable area, as the PDF and PNG plots clip it:
/// geometry in the margin leaves the preview unchanged.
#[test]
fn preview_clips_a_saved_window_to_the_printable_area() {
    let build = |margin_line: bool| {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[0.0, 30.0], [100.0, 30.0]] })).unwrap();
        if margin_line {
            s.execute("line", &json!({ "points": [[-3.0, 0.0], [-3.0, 60.0]] })).unwrap();
        }
        s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.plot_area = "window".into();
        page.plot_window = [0.0, 0.0, 100.0, 60.0];
        page.scale_to_fit = true;
        page.center = true;
        s.execute("preview", &json!({ "layout": "Layout1", "width": 600 })).unwrap()["data"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(build(true), build(false), "a line in the margin is clipped away");
}

/// A saved window shows only what lies inside it, even where its shape leaves printable paper
/// beside it (#3087): the window (0,0)-(60,100) fitted on A4 landscape is 114 mm wide, and a
/// line 10 units left of it would land inside the printable area.
#[test]
fn preview_clips_a_saved_window_to_the_window() {
    let build = |outside_line: bool| {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[0.0, 50.0], [60.0, 50.0]] })).unwrap();
        if outside_line {
            s.execute("line", &json!({ "points": [[-10.0, 0.0], [-10.0, 100.0]] })).unwrap();
        }
        s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.plot_area = "window".into();
        page.plot_window = [0.0, 0.0, 60.0, 100.0];
        page.scale_to_fit = true;
        page.center = true;
        s.execute("preview", &json!({ "layout": "Layout1", "width": 600 })).unwrap()["data"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(build(true), build(false), "a line beside the window is clipped away");
}

/// With fit to paper off the preview of a saved window is cut to the window too (#3858): the
/// window (0,0)-(100,20) at 1:2 is 50 x 10 mm in the middle of the sheet, and a line 40 units
/// left of it and one 30 units above it would both land on printable paper.
#[test]
fn preview_clips_a_saved_window_at_a_fixed_scale() {
    let build = |outside_lines: bool| {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[0.0, 10.0], [100.0, 10.0]] })).unwrap();
        if outside_lines {
            s.execute("line", &json!({ "points": [[-40.0, 0.0], [-40.0, 60.0]] })).unwrap();
            s.execute("line", &json!({ "points": [[0.0, 50.0], [100.0, 50.0]] })).unwrap();
        }
        s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.plot_area = "window".into();
        page.plot_window = [0.0, 0.0, 100.0, 20.0];
        page.center = true;
        let call = json!({ "layout": "Layout1", "width": 600, "fit": false, "scale": 0.5 });
        s.execute("preview", &call).unwrap()["data"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(build(true), build(false), "lines beside and above the window are clipped away");
}

/// On a tall sheet the height cap makes the view scale and centre the sheet in the image; the
/// printable clip must follow it, so ink in the margin is still blanked.
#[test]
fn preview_clip_follows_the_view_when_the_height_cap_applies() {
    let build = |margin_line: bool| {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[0.0, 50.0], [100.0, 50.0]] })).unwrap();
        if margin_line {
            s.execute("line", &json!({ "points": [[-2.6, 0.0], [-2.6, 100.0]] })).unwrap();
        }
        s.execute("pagesetup", &json!({ "layout": "Layout1", "margins": [10, 10, 10, 10] })).unwrap();
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.width_mm = 210.0;
        page.height_mm = 1200.0;
        page.landscape = false;
        page.plot_area = "window".into();
        page.plot_window = [0.0, 0.0, 100.0, 100.0];
        page.scale_to_fit = true;
        page.center = true;
        s.execute("preview", &json!({ "layout": "Layout1", "width": 1000 })).unwrap()["data"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(build(true), build(false), "a line in the margin is clipped away on a tall sheet");
}

/// Hostile saved setups (a degenerate or far-away window, a scale of 0 or not finite) fall back
/// to the plain preview and never panic, and a layout with no saved setup previews exactly as
/// the plain 1:1 sheet does.
#[test]
fn preview_survives_hostile_saved_setups_and_default_is_unchanged() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("line", &json!({ "points": [[20.0, 5.0], [200.0, 100.0]] })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true })).unwrap();
    let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
    let call = json!({ "layout": "Layout1", "width": 200 });
    let plain = png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false }));
    assert_eq!(png(&mut s, call.clone()), plain, "no saved setup: the default preview is the plain sheet");
    let set = |s: &mut Session, window: [f64; 4], scale: f64, fit: bool| {
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.plot_area = "window".into();
        page.plot_window = window;
        page.scale = scale;
        page.scale_to_fit = fit;
    };
    let good = [0.0, 0.0, 100.0, 60.0];
    let (nan, inf) = (f64::NAN, f64::INFINITY);
    for window in [[5.0, 5.0, 5.0, 40.0], [5.0, 5.0, 40.0, 5.0], [nan, 0.0, 10.0, 10.0], [0.0, 0.0, inf, 10.0]] {
        set(&mut s, window, 1.0, true);
        assert_eq!(png(&mut s, call.clone()), plain, "{window:?}: a degenerate window changes nothing");
    }
    for scale in [0.0, -2.0, nan, inf] {
        set(&mut s, good, scale, false);
        let _ = png(&mut s, call.clone());
        set(&mut s, [5.0, 5.0, 5.0, 40.0], scale, false);
        assert_eq!(png(&mut s, call.clone()), plain, "{scale}: an unusable saved scale is ignored");
    }
    set(&mut s, [1e9, 1e9, 1e9 + 10.0, 1e9 + 10.0], 1.0, true);
    let _ = png(&mut s, call.clone());
    set(&mut s, [-1e300, -1e300, 1e300, 1e300], 1.0, true);
    let _ = png(&mut s, call.clone());
}

#[test]
fn preview_honours_saved_centering_and_an_explicit_scale() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("line", &json!({ "points": [[20.0, 5.0], [836.0, 589.0]] })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [0, 0, 0, 0] })).unwrap();
    let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
    page.plot_area = "window".into();
    page.plot_window = [20.0, 5.0, 400.0, 200.0];
    page.scale_to_fit = true;
    let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
    let set_center = |s: &mut Session, c: bool| s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page.center = c;
    set_center(&mut s, true);
    let centred = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
    set_center(&mut s, false);
    // The window is fitted by width, so only the other axis shows where it sits.
    let corner = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
    assert_ne!(corner, centred, "a saved centre: false puts the fitted window at the printable corner");
    let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
    page.center = true;
    let by_scale = png(&mut s, json!({ "layout": "Layout1", "width": 200, "scale": 0.5 }));
    assert_ne!(by_scale, centred, "an explicit scale is not the fitted plot");
    assert_eq!(by_scale, png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false, "scale": 0.5 })), "scale decides, not the saved fit");
}
#[test]
fn pdfbook_collects_frames_into_one_pdf_per_row() {
    install_test_io();
    let mut s = Session::new();
    // Row 1 (y = 0): A4, A3 landscape (drawn right to left); row 2 (y = 400): one A4; a stray rectangle.
    for c in ["pline 210,0 420,0 420,297 210,297 c", "pline 0,0 210,0 210,297 0,297 c", "pline 420,0 840,0 840,297 420,297 c"] {
        s.cmdline(c).unwrap();
        s.cmdline("").unwrap();
    }
    s.cmdline("pline 0,400 210,400 210,697 0,697 c").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("pline 0,900 50,900 50,950 0,950 c").unwrap();
    s.cmdline("").unwrap();
    // `a^b.pdf` names one book per row, both in the folder of the path.
    let dir = crate::temp_dir::TempDir::new("pdfbook");
    let r = s.execute("pdfbook", &json!({ "path": dir.path_str("a^b.pdf") }));
    let r = r.unwrap();
    let books = r["books"].as_array().unwrap();
    assert_eq!(books.len(), 2);
    assert_eq!(books[0]["pages"], 3);
    assert_eq!(books[1]["pages"], 1);
    let first = dir.join("a.pdf");
    let text = String::from_utf8(std::fs::read(&first).unwrap()).unwrap();
    let (a4, a3) = (text.find("ISO A4").unwrap(), text.find("ISO A3").unwrap());
    assert!(a4 < a3, "frames go left to right: {text}");
    assert!(text.contains("\"landscape\":true"));
    assert!(dir.join("b.pdf").is_file(), "the second row's book is written beside the first");
    // No frames: an error, not a panic.
    assert!(Session::new().execute("pdfbook", &json!({})).is_err());
}

#[test]
fn publish_rejects_colliding_file_names_before_writing_any_sheet() {
    install_test_io();
    let mut s = session();
    let dir = crate::temp_dir::TempDir::new("publish-conflict");
    for name in ["A+B", "A_B"] {
        s.execute("layout.new", &json!({"name": name, "viewport": false})).unwrap();
    }
    let previous = dir.file("book-A_B.pdf", b"existing output");
    for names in [json!(["Layout1", "A+B", "A_B"]), json!(["Layout1", "A_B", "a_b"])] {
        let err = s.execute("publish", &json!({"layouts": names, "path": dir.path_str("book.pdf")})).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("book-A_B.pdf") && msg.contains(names[1].as_str().unwrap()), "{msg}");
        assert!(!dir.join("book-Layout1.pdf").exists());
        assert_eq!(std::fs::read(&previous).unwrap(), b"existing output");
        let r = s.execute("publish", &json!({"layouts": names})).unwrap();
        assert_eq!(r["sheets"].as_array().unwrap().len(), 3);
    }
    let many = vec!["Missing"; 257];
    assert!(s.execute("publish", &json!({"layouts": many})).unwrap_err().to_string().contains("256"));
}

#[test]
fn publish_plots_every_sheet() {
    install_test_io();
    let mut s = session();
    let r = s.execute("publish", &json!({})).unwrap();
    let sheets: Vec<&str> = r["sheets"].as_array().unwrap().iter().filter_map(|x| x["layout"].as_str()).collect();
    assert_eq!(sheets, ["Model", "Layout1", "Layout2"]);
    let base = temp("set.pdf");
    let r = s.execute("publish", &json!({ "path": base.to_string_lossy(), "layouts": ["layout2", "MODEL"] })).unwrap();
    for (sheet, name) in r["sheets"].as_array().unwrap().iter().zip(["Layout2", "Model"]) {
        let path = temp(&format!("set-{name}.pdf"));
        assert_eq!(sheet["path"].as_str(), Some(path.to_string_lossy().as_ref()));
        let text = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
        assert!(text.starts_with("%PDF") && text.contains(if name == "Model" { "Model" } else { "Paper(\"Layout2\")" }));
        let _ = std::fs::remove_file(&path);
    }
    assert!(r["message"].as_str().unwrap().starts_with("Published 2 sheet(s)"));
    for p in [json!({ "layouts": [] }), json!({ "layouts": ["Nope"] }), json!({ "layouts": "Layout1" }), json!({ "layouts": [1] })] {
        assert!(s.execute("publish", &p).is_err(), "{p}");
    }
}

#[test]
fn attach_share_and_orbit_say_they_are_not_available_yet() {
    let mut s = session();
    for c in ["attach", "share", "3dorbit", "orbit"] {
        let e = s.execute(&resolve_alias(c), &Value::Null).unwrap_err().to_string();
        assert!(e.contains("not available yet"), "{c}: {e}");
    }
}

#[test]
fn a_book_is_bounded_by_pages_times_objects() {
    assert!(book_work_fits(1_000, 500_000));
    assert!(!book_work_fits(100_000, 100_000));
    assert!(!book_work_fits(usize::MAX, usize::MAX));
}

#[test]
fn a_huge_array_counts_the_copies_the_renderer_draws() {
    let visits = |rows: u32, cols: u32| {
        let mut d = Drawing::default();
        let mut b = Block::new("B");
        for n in 0..2 {
            b.entities.push(Entity::new(Handle(100 + n), EntityKind::Line(Line { a: Vec3::default(), b: Vec3::new(1.0, 0.0, 0.0) })));
        }
        d.blocks.insert(b.name.clone(), Arc::new(b));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "B".into(), rows, cols, ..Insert::default() })).unwrap();
        model_visits(&d)
    };
    assert!(visits(10_000, 10_000) > visits(1, 1));
    assert_eq!(visits(u32::MAX, u32::MAX), visits(10_000, 10_000));
}

#[test]
fn imported_array_source_follows_the_block_rename() {
    let mut src_block = Block::new("B");
    src_block.array = Some(cadcraft_doc::ArrayParams {
        source: "B".into(),
        kind: cadcraft_doc::ArrayKind::Rect(cadcraft_doc::RectArray {
            cols: 2,
            rows: 1,
            col_spacing: 5.0,
            row_spacing: 5.0,
            axis_angle: 0.0,
            row_elevation: 0.0,
        }),
        levels: 1,
        level_spacing: 0.0,
        replaced: Vec::new(),
        editing: None,
    });
    let mut src = Drawing::new_metric();
    src.blocks.insert("B".into(), std::sync::Arc::new(src_block));
    src.model.push(Entity::new(Handle(0x910), EntityKind::Insert(Insert { block: "B".into(), ..Default::default() })));
    let mut s = Session::new();
    let mut second = cadcraft_doc::Layout::new("Second", 2);
    second.block_name = Some("B".into());
    s.doc_mut().unwrap().layouts.push(second);
    import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "test.dxf").unwrap();
    let d = s.doc().unwrap();
    let copied = d.block("B1").expect("the renamed array block");
    assert_eq!(copied.array.as_ref().map(|a| a.source.as_str()), Some("B1"), "array source follows the rename");
}

#[test]
fn survey_units_convert_like_their_international_counterparts() {
    let per_mm = |insunits: i64| {
        let mut d = Drawing::new_metric();
        d.header.set_i64("INSUNITS", insunits);
        units_per_mm(&d)
    };
    // Survey feet, inches, yards and miles beside feet, inches, yards and miles.
    for (survey, international) in [(21, 2), (22, 1), (23, 10), (24, 3)] {
        let ratio = per_mm(survey) / per_mm(international);
        // The survey unit is two parts per million longer.
        assert!(ratio < 1.0 && ratio > 1.0 - 1e-5, "INSUNITS {survey}: {ratio}");
    }
}

#[test]
fn preview_places_saved_extents_by_the_centre_flag_and_the_plot_offset() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("line", &json!({ "points": [[0.0, 0.0], [100.0, 0.0]] })).unwrap();
    s.execute("line", &json!({ "points": [[0.0, 0.0], [0.0, 60.0]] })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
    let setup = |s: &mut Session, area: &str, center: bool, offset: [f64; 2]| {
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.plot_area = area.into();
        page.center = center;
        page.plot_offset = offset;
    };
    let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
    let call = json!({ "layout": "Layout1", "width": 300 });
    setup(&mut s, "layout", false, [0.0; 2]);
    let sheet = png(&mut s, call.clone());
    setup(&mut s, "extents", true, [0.0; 2]);
    let centred = png(&mut s, call.clone());
    setup(&mut s, "extents", false, [0.0; 2]);
    let corner = png(&mut s, call.clone());
    setup(&mut s, "extents", false, [20.0, 15.0]);
    let offset = png(&mut s, call.clone());
    assert_ne!(centred, sheet, "centred extents leave the sheet origin");
    assert_ne!(centred, corner, "the centre flag decides");
    assert_ne!(corner, offset, "the plot offset moves the extents");
    assert_ne!(corner, sheet, "the printable corner is not the sheet corner");
    setup(&mut s, "extents", true, [20.0, 15.0]);
    assert_eq!(png(&mut s, call.clone()), centred, "the plot offset is ignored while centred");
    assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "fit": false })), sheet, "fit: false is the plain sheet");
    // A scale that is no positive number is no scale: still the plain sheet, as in the PDF.
    for bad in [json!(null), json!(0), json!(-2), json!("1:2")] {
        let got = png(&mut s, json!({ "layout": "Layout1", "width": 300, "fit": false, "scale": bad }));
        assert_eq!(got, sheet, "fit: false with scale {bad}");
    }
    assert_ne!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "fit": false, "scale": 1 })), sheet, "an explicit scale 1 is placed");
}

#[test]
fn preview_takes_the_offset_as_a_pair_and_the_calls_centre_and_offset_over_the_saved_ones() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("line", &json!({ "points": [[0.0, 0.0], [100.0, 0.0]] })).unwrap();
    s.execute("line", &json!({ "points": [[0.0, 0.0], [0.0, 60.0]] })).unwrap();
    s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
    let setup = |s: &mut Session, center: bool, offset: [f64; 2]| {
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.plot_area = "extents".into();
        page.center = center;
        page.plot_offset = offset;
    };
    let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
    let call = json!({ "layout": "Layout1", "width": 300 });
    setup(&mut s, false, [0.0; 2]);
    let corner = png(&mut s, call.clone());
    // One bad value drops the whole pair, not that value only.
    setup(&mut s, false, [5.0, 1e12]);
    assert_eq!(png(&mut s, call.clone()), corner, "a pair with a bad value is no offset");
    setup(&mut s, false, [f64::NAN, 15.0]);
    assert_eq!(png(&mut s, call.clone()), corner);
    // The call's offset and centring beat the saved ones.
    setup(&mut s, false, [20.0, 15.0]);
    let saved = png(&mut s, call.clone());
    assert_ne!(saved, corner);
    assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "offset": [0, 0] })), corner, "the call's offset");
    setup(&mut s, true, [0.0; 2]);
    let centred = png(&mut s, call.clone());
    assert_eq!(
        png(&mut s, json!({ "layout": "Layout1", "width": 300, "center": false, "offset": [20, 15] })),
        saved,
        "the call's centring and offset"
    );
    setup(&mut s, false, [20.0, 15.0]);
    assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "center": true })), centred, "the call's centring");
    assert!(centred != saved && centred != corner, "centring moves the extents");
    // An offset alone beats the saved centring; `center: true` keeps it.
    setup(&mut s, true, [0.0; 2]);
    assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "offset": [20, 15] })), saved, "an offset without center");
    assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "center": true, "offset": [20, 15] })), centred, "center: true");
    // A malformed offset is refused as a plot refuses it.
    for bad in [json!([1]), json!([1, 2, 3]), json!([null, 0]), json!([100_001, 0]), json!(null), json!("1,2")] {
        let r = s.execute("preview", &json!({ "layout": "Layout1", "width": 300, "offset": bad }));
        assert!(r.is_err(), "offset {bad}");
    }
}

#[test]
fn publish_rejects_non_boolean_single_pdf_and_avoids_double_prefix() {
    let mut s = session();
    for bad_val in [json!("true"), json!(1)] {
        let err = s.execute("publish", &json!({ "layouts": ["Layout1"], "singlePdf": bad_val })).unwrap_err().to_string();
        assert!(err.contains("singlePdf"), "{err}");
    }
    let err = s.execute("publish", &json!({ "layouts": ["Layout1"], "singlePdf": true, "path": "" })).unwrap_err().to_string();
    assert!(err.starts_with("invalid parameters for `publish`: "), "expected publish BadParams error: {err}");
    assert!(!err.contains("`exportpdf`"), "should not mention exportpdf in publish error: {err}");
    assert_eq!(err.matches("invalid parameters for").count(), 1, "should not double-prefix BadParams error: {err}");
}
