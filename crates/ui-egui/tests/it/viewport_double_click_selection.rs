use cadcraft_doc::{Common, EntityKind, Space, Viewport};
use cadcraft_engine::Session;
use cadcraft_geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::vec2;
use egui_kittest::Harness;
use serde_json::json;

#[test]
fn double_click_viewport_does_not_leave_pending_window() {
    let mut session = Session::new();

    session.viewport_px = (1600.0, 1000.0);

    let paper = Space::Paper("Layout1".into());
    let vp = Viewport {
        id: 2,
        center: cadcraft_geom::Vec3::new(70.0, 60.0, 0.0),
        width: 100.0,
        height: 80.0,
        view_center: Vec2::new(500.0, 250.0),
        view_height: 500.0,
        ..Default::default()
    };
    session.doc_mut().unwrap().add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    session.execute("layout.set", &json!({"name": "Layout1"})).unwrap();

    session.execute("view.set", &json!({"center": [70.,60.], "height": 180.})).unwrap();
    let mut app = CadApp::new(session, Services::default());
    app.canvas.zoom_pending = false;

    let mut h = Harness::builder()
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 1000.0))
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);

    let paper_xf = h.state().canvas.xf.unwrap();
    let double_click = |h: &mut Harness<'_, CadApp>, pos| {
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(2);
        for _ in 0..2 {
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
                h.run_steps(1);
            }
        }
    };
    assert!(h.state().session.viewport_at(Vec2::new(70., 60.)).is_some());
    double_click(&mut h, paper_xf.to_screen(Vec2::new(70., 60.)));
    assert!(h.state().session.state().unwrap().mspace.is_some());
    assert!(h.state().canvas.list.is_some(), "paint the sheet on entry, not a frame later");
    assert_ne!(h.state().canvas.xf.unwrap().scale, paper_xf.scale);
    assert!(h.state().session.pending_window.is_none());

    h.run_steps(35); // Start a separate double-click sequence.
    assert!(h.state().session.viewport_at(Vec2::new(140., 60.)).is_none());
    double_click(&mut h, paper_xf.to_screen(Vec2::new(140., 60.)));
    assert!(h.state().session.state().unwrap().mspace.is_none());
    assert!(h.state().canvas.list.is_some(), "paint the sheet on exit");
    assert_eq!(h.state().canvas.xf.unwrap().scale, paper_xf.scale);
    assert!(!h.state().session.log.iter().any(|l| l.contains("no viewport at that point")));
    assert!(h.state().session.pending_window.is_none(), "double clicking a viewport must not leave a pending selection window");
}
