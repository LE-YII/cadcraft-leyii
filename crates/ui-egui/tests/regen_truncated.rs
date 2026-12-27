//! This regression needs an unchanged font generation across several slow frames.
//! Keep it in its own process: font substitution tests deliberately invalidate
//! every canvas, which would legitimately rebuild the whole list before REGEN.

use cadcraft_geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services, framework};
use egui::{Pos2, Rect, pos2, vec2};

fn paint(app: &mut CadApp, ctx: &egui::Context) {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
        events: vec![egui::Event::PointerMoved(pos2(700.0, 450.0))],
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

/// REGEN and REGENALL build everything again, also when no object changed: a list cut at the block
/// limit then takes in what has room since an erase.
#[test]
fn regen_draws_what_an_erase_made_room_for() {
    use cadcraft_doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Insert, Line, Space};
    let mut d = Drawing::new_imperial();
    let line = |i: usize| EntityKind::Line(Line { a: Vec2::new(0.0, i as f64).to3(0.0), b: Vec2::new(9.0, i as f64).to3(0.0) });
    let copy = |block: &str, x: f64| EntityKind::Insert(Insert { block: block.into(), insert: Vec2::new(x, 0.0).to3(0.0), ..Insert::default() });
    // 1,100 lines, 1,100 times over: two of them are past the limit of 2,000,000.
    let mut handle = 0xF000_0000;
    for (name, of) in [("ROW", None), ("SHEET", Some("ROW"))] {
        let mut b = Block::new(name);
        for i in 0..1100 {
            handle += 1;
            let kind = of.map_or_else(|| line(i), |of| copy(of, 10.0 * i as f64));
            b.entities.push(Entity { handle: Handle(handle), common: Common::default(), kind });
        }
        d.blocks.insert(name.into(), std::sync::Arc::new(b));
    }
    for i in 0..2 {
        d.add(&Space::Model, Common::default(), copy("SHEET", 20_000.0 * f64::from(i))).unwrap();
    }
    let first = d.model.handles()[0].hex();
    let mut app = CadApp::new(cadcraft_engine::Session::new(), Services::default());
    app.session.open_drawing(d, "cut", None);
    app.session.zoom_extents().unwrap();
    let ctx = egui::Context::default();
    framework::install_headless(&ctx);
    paint(&mut app, &ctx);
    let listed = |app: &CadApp| app.canvas.list.as_ref().map(|l| (l.truncated, l.prims.len())).unwrap();
    let (cut, all) = listed(&app);
    assert!(cut);
    let whole = 1100 * 1100;
    assert!(all > whole && all < 2 * whole, "{all}");
    for regen in ["regen", "regenall"] {
        app.run("erase", serde_json::json!({ "handles": [first] })).unwrap();
        paint(&mut app, &ctx);
        assert_eq!(listed(&app), (true, all - whole), "the erase only takes out what it erased");
        app.run(regen, serde_json::json!({})).unwrap();
        paint(&mut app, &ctx);
        assert_eq!(listed(&app), (false, whole), "{regen}");
        assert!(app.session.undo().is_ok());
        app.run(regen, serde_json::json!({})).unwrap();
        paint(&mut app, &ctx);
        assert_eq!(listed(&app), (true, all));
    }
}
