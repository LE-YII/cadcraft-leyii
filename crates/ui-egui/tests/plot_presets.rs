//! Isolate the process-wide file hooks so no job reaches a physical printer or disk.
use cadcraft_engine::{
    Session,
    cmd::file::{IoHooks, set_io},
};
use cadcraft_ui_egui::{CadApp, Services};
use egui::accesskit::Role;
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::Value;

fn open(prefs: &str) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.load_prefs(prefs);
    app.start("plot");
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1280., 800.)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h
}

#[test]
fn saved_default_and_previous_plot_survive_restart_independently() {
    set_io(IoHooks {
        read: |_, _| Err("unexpected read".into()),
        write: |_, _| Err("unexpected write".into()),
        plot: Some(|_, _, p| {
            if p["landscape"] == false {
                return Err("failed output".into());
            }
            Ok(vec![1, 2, 3])
        }),
    });
    let mut h = open("{}");
    assert!(h.query_by_role_and_label(Role::ComboBox, "Layout").is_none());
    h.get_by_label("Portrait").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Save As...").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Name").type_text("A3 job");
    h.run_steps(3);
    h.get_by_label("Set as default").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Save").click();
    h.run_steps(3);
    h.get_by_label("Landscape").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.state().ui.dialog.is_none());
    let prefs = h.state().prefs_json();
    let saved: Value = serde_json::from_str(&prefs).unwrap();
    assert_eq!(saved["plotPresets"]["previous"]["page"]["landscape"], true);
    assert_eq!(saved["plotPresets"]["named"]["A3 job"]["page"]["landscape"], false);
    let mut h = open(&prefs);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Page setup").value().as_deref(), Some("A3 job (default)"));
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert_eq!(h.state().ui.dialog.as_deref(), Some("plot"));
    let after: Value = serde_json::from_str(&h.state().prefs_json()).unwrap();
    assert_eq!(saved["plotPresets"], after["plotPresets"]);
    h.get_by_role_and_label(Role::ComboBox, "Page setup").click();
    h.run_steps(3);
    h.get_by_label("<Previous plot>").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.state().ui.dialog.is_none());
}
