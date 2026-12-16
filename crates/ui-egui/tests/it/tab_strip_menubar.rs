//! The blank strip right of the file tabs brings the menu bar back once "In-window Menu Bar" has
//! hidden it. Without it the toggle was a one-way door on Windows: the item that turns the bar
//! back on lives in the bar itself, and no shortcut is bound to it.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, chrome};
use egui::vec2;
use egui_kittest::Harness;

fn app() -> CadApp {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("new", serde_json::json!({})).unwrap();
    app.ui.start_tab = false;
    app
}

/// Run one frame with these events and return every piece of text the frame painted.
fn painted(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>, time: f64) -> String {
    fn collect(shape: &egui::Shape, text: &mut String) {
        match shape {
            egui::Shape::Text(s) => {
                text.push_str(s.galley.text());
                text.push('\n');
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, text)),
            _ => {}
        }
    }
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0))),
        time: Some(time),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.ui(ui));
    output.textures_delta.clear();
    let mut text = String::new();
    for s in &output.shapes {
        collect(&s.shape, &mut text);
    }
    text
}

/// A right-click on the empty part of the tab row opens a menu whose one item says what it does.
#[test]
fn right_clicking_the_blank_tab_strip_offers_show_menu_bar() {
    let mut app = app();
    app.ui.in_window_menu = false;
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    // The tab row sits below the toolbar; its blank part starts right of the last tab.
    let at = egui::pos2(700.0, 46.0);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };

    painted(&mut app, &ctx, vec![egui::Event::PointerMoved(at)], 0.1);
    painted(&mut app, &ctx, vec![button(true)], 0.2);
    painted(&mut app, &ctx, vec![button(false)], 0.25);
    let text = painted(&mut app, &ctx, Vec::new(), 0.3);

    assert!(text.contains("Show Menu Bar"), "the menu did not open; painted:\n{text}");
}

/// With the bar shown the strip offers nothing: that row belongs to the bar.
#[test]
fn no_menu_while_the_bar_is_shown() {
    let mut app = app();
    app.ui.in_window_menu = true;
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let at = egui::pos2(700.0, 46.0);
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };

    painted(&mut app, &ctx, vec![egui::Event::PointerMoved(at)], 0.1);
    painted(&mut app, &ctx, vec![button(true)], 0.2);
    painted(&mut app, &ctx, vec![button(false)], 0.25);
    let text = painted(&mut app, &ctx, Vec::new(), 0.3);

    assert!(!text.contains("Show Menu Bar"), "the strip menu must not appear while the bar shows:\n{text}");
}

/// The entry is offered exactly while the bar is hidden.
#[test]
fn the_strip_menu_follows_the_bar() {
    let mut a = app();
    a.ui.in_window_menu = true;
    assert!(!chrome::blank_strip_wanted(&a));
    a.ui.in_window_menu = false;
    assert!(chrome::blank_strip_wanted(&a));
}

/// The item runs the same command the Window menu does, and that command brings the bar back.
#[test]
fn the_command_restores_the_bar_and_the_strip_goes_away() {
    let mut a = app();
    a.ui.in_window_menu = false;
    a.run("ui.toggle.menubar", serde_json::json!({"on": true})).unwrap();
    assert!(a.ui.in_window_menu, "the bar is back");
    assert!(!chrome::blank_strip_wanted(&a), "and the strip menu is gone with it");
}

/// The label is translated: a Chinese interface must not offer an English item.
#[test]
fn the_item_label_is_translated() {
    cadcraft_ui_egui::i18n::with_language("zh", || {
        assert_eq!(cadcraft_ui_egui::i18n::t("Show Menu Bar"), "显示菜单栏");
    });
}

/// Drawing the app in either state must not panic.
#[test]
fn the_app_paints_in_both_states() {
    for hidden in [true, false] {
        let mut a = app();
        a.ui.in_window_menu = !hidden;
        let mut h =
            Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1200.0, 800.0)).build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(&ui.ctx().clone());
                    app.ui(ui);
                },
                a,
            );
        h.run_steps(3);
        assert_eq!(h.state().ui.in_window_menu, !hidden);
    }
}
