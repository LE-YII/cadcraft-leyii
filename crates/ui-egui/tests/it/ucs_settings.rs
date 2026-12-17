//! UC opens only the available UCS settings, sharing icon visibility with the existing menu.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::accesskit::{Role, Toggled};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

#[test]
fn uc_and_ucsman_open_the_settings_but_json_calls_do_not() {
    let mut app = CadApp::new(Session::default(), Services::default());
    for typed in ["UC", "ucsman", "uc", "UCSMAN"] {
        app.ui.dialog = None;
        assert_eq!(app.cmdline(typed), None);
        assert_eq!(app.ui.dialog.as_deref(), Some("ucsman"));
        assert!(app.session.running.is_none());
    }
    app.ui.dialog = None;
    menus::activate(&mut app, "ucsman");
    assert_eq!(app.ui.dialog.as_deref(), Some("ucsman"));
    for command in ["uc", "ucsman"] {
        app.ui.dialog = None;
        assert!(app.run(command, json!({})).is_err());
        assert!(app.ui.dialog.is_none());
    }
}

#[test]
fn checkbox_changes_the_icon_immediately_and_tracks_other_visibility_controls() {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.start("ucsman");
    let mut document = app.session.doc().unwrap().clone();
    document.header.set_i64("UCSICON", app.session.ucsicon_bits() & !1);
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    assert!(h.get_by_role_and_label(Role::Window, "UCS Settings").rect().height() < 200.0, "a single setting needs a compact dialog");
    assert_eq!(h.get_by_label("Show UCS Icon").accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_label("Show UCS Icon").click();
    h.run_steps(3);
    assert!(h.state().session.ucsicon_bits() & 1 == 0);
    h.state_mut().run("ui.toggle.ucsicon", json!({"on":true})).unwrap();
    h.run_steps(3);
    assert_eq!(h.get_by_label("Show UCS Icon").accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_label("Show UCS Icon").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_none());
    assert!(h.state().session.ucsicon_bits() & 1 == 0, "closing keeps the chosen visibility");
    h.state_mut().cmdline("UC");
    h.run_steps(3);
    assert_eq!(h.get_by_label("Show UCS Icon").accesskit_node().toggled(), Some(Toggled::False));
    for expected in [1, 0] {
        h.key_press(egui::Key::Space);
        h.run_steps(3);
        assert_eq!(h.state().session.ucsicon_bits() & 1, expected);
        assert_eq!(h.state().ui.dialog.as_deref(), Some("ucsman"));
        assert!(h.state().cmd.buffer.is_empty());
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_none());
    assert_eq!(h.state().session.doc().unwrap(), &document, "only UCSICON visibility should change");
}
