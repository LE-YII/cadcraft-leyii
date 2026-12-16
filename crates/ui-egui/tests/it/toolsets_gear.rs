//! Common tools are customizable, and the complete dropdown never loses a command.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

/// A tool name that appears exactly once in the Drafting palette, so the accessibility tree can
/// be queried for it without running into a toolbar button of the same name.
const HIDDEN: &str = "Polyline";

/// The same tool as a command id, which is what the UI state stores.
const HIDDEN_CMD: &str = "pline";

fn harness() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.in_window_menu = false;
    app.integrated_titlebar = true;
    let mut harness =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 760.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(5);
    harness
}

#[test]
fn the_category_opens_its_commands_and_the_gear_controls_common_tools() {
    let mut harness = harness();
    let header = harness.get_by_label("Draw");
    let gear = harness.get_by_label("Draw options");
    assert!(gear.rect().width() < header.rect().width() / 2.0, "the gear is a target of its own");

    harness.get_by_label("Draw").click();
    harness.run_steps(5);
    assert!(harness.query_by_label("Revision Cloud").is_some(), "the category opens the complete command list");
    assert!(harness.state().ui.collapsed_groups.is_empty(), "the dropdown does not collapse common tools");
    harness.key_press(egui::Key::Escape);
    harness.run_steps(5);

    harness.get_by_label("Draw options").click();
    harness.run_steps(5);
    assert!(harness.query_by_role_and_label(egui::accesskit::Role::CheckBox, HIDDEN).is_some(), "the gear opens the category's tool list");
    assert!(harness.state().ui.collapsed_groups.is_empty(), "the gear itself must not collapse the category");
    harness.get_by_label("Show common tools").click();
    harness.run_steps(4);
    assert_eq!(harness.state().ui.collapsed_groups, ["Draw"]);
}

#[test]
fn the_options_menu_hides_a_tool_and_remembers_the_choice() {
    let mut harness = harness();
    assert!(harness.query_by_label(HIDDEN).is_some(), "common tools are visible outside");

    harness.get_by_label("Draw options").click();
    harness.run_steps(5);
    harness.get_by_role_and_label(egui::accesskit::Role::CheckBox, HIDDEN).click();
    harness.run_steps(5);

    assert_eq!(harness.state().ui.hidden_tools, vec![HIDDEN_CMD.to_string()], "the choice is kept in the UI state");
}

#[test]
fn a_hidden_tool_leaves_the_palette_and_show_all_puts_it_back() {
    let mut harness = harness();
    harness.state_mut().ui.hidden_tools.push(HIDDEN_CMD.to_string());
    harness.run_steps(5);
    assert!(harness.query_by_label(HIDDEN).is_none(), "a hidden tool leaves the palette");
    assert!(harness.query_by_label("Circle").is_some(), "the rest of the common tools stay");

    harness.get_by_label("Draw").click();
    harness.run_steps(4);
    assert!(
        harness.query_by_role_and_label(egui::accesskit::Role::Button, HIDDEN).is_some(),
        "a hidden common tool stays accessible in the dropdown"
    );
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);

    harness.get_by_label("Draw options").click();
    harness.run_steps(5);
    harness.get_by_label("Show All").click();
    harness.run_steps(5);

    assert!(harness.state().ui.hidden_tools.is_empty(), "Show all empties the list");
    assert!(harness.query_by_role_and_label(egui::accesskit::Role::Button, HIDDEN).is_some(), "the tool is back in the palette");
}
