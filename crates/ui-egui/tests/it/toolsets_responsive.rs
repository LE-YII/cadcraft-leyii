//! Test actual category positions rather than repeating the layout's constants.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, palettes};
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

fn harness(width: f32) -> Harness<'static, CadApp> {
    let app = CadApp::new(Session::default(), Services::default());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            cadcraft_ui_egui::framework::install_headless(ctx);
            cadcraft_ui_egui::theme::install_fonts(ctx, "en");
        })
        .with_size(vec2(width, 1000.0))
        .build_ui_state(|ui, app: &mut CadApp| palettes::toolsets(app, ui), app);
    h.run_steps(5);
    h
}

#[test]
fn categories_reflow_with_the_panel_width_and_keep_their_commands() {
    let narrow = harness(220.0);
    let wide = harness(720.0);
    let draw = narrow.get_by_label("Draw").rect();
    let hatch = narrow.query_all_by_label("Hatch").find(|node| node.rect().width() > 50.0).unwrap().rect();
    assert!(hatch.top() > draw.bottom(), "narrow panel must stack categories: {draw:?} {hatch:?}");
    let draw = wide.get_by_label("Draw").rect();
    let hatch = wide.query_all_by_label("Hatch").find(|node| node.rect().width() > 50.0).unwrap().rect();
    assert!((draw.top() - hatch.top()).abs() < 1.0 && hatch.left() > draw.right(), "wide panel must share a row: {draw:?} {hatch:?}");
    for h in [&narrow, &wide] {
        assert!(h.query_by_label("Line").is_some());
        assert!(h.query_by_label("Construction Line").is_none(), "less common commands live in the dropdown");
    }
}

#[test]
fn saved_modeling_selection_restores_the_compact_2d_tools() {
    let mut h = harness(720.0);
    h.state_mut().ui.toolset_tab = "Modeling".into();
    h.run_steps(4);
    assert_eq!(h.state().ui.toolset_tab, "Drafting");
    assert!(h.query_by_label("Drafting").is_none());
    assert!(h.query_by_label("Modeling").is_none());
    assert!(h.query_by_label("Line").is_some());
    assert!(h.query_by_label("Move Tool Sets").is_some());
}

#[test]
fn dropdown_runs_a_secondary_command_and_escape_dismisses_it() {
    let mut h = harness(450.0);
    h.get_by_label("Draw").click();
    h.run_steps(4);
    assert!(h.query_by_label("Construction Line").is_some());
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.query_by_label("Construction Line").is_none());
    h.get_by_label("Draw").click();
    h.run_steps(4);
    h.get_by_label("Construction Line").click();
    h.run_steps(4);
    assert_eq!(h.state().session.running.as_ref().map(|command| command.id.as_str()), Some("xline"));
    assert!(h.query_by_label("Construction Line").is_none(), "selecting a command closes its dropdown");
}

#[test]
fn drafting_buttons_follow_command_availability_without_a_document() {
    let mut h = harness(450.0);
    h.state_mut().session.docs.clear();
    h.run_steps(4);
    assert!(h.get_by_label("Line").accesskit_node().is_disabled());
    h.get_by_label("Draw").click();
    h.run_steps(4);
    assert!(h.get_by_label("Construction Line").accesskit_node().is_disabled());
    assert!(h.state().session.running.is_none());
}
