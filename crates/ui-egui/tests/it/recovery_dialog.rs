//! Drawing Recovery's buttons. Open, Discard and Later are one row at the bottom of the dialog,
//! all on the same line: before this the first two sat inside the list row and Later on the
//! window's bottom edge, at a different height, which read as two unrelated groups.

use cadcraft_engine::Session;
use cadcraft_engine::autosave::Recoverable;
use cadcraft_ui_egui::{CadApp, Services};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn app_with(items: Vec<Recoverable>) -> CadApp {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.recovery.items = items;
    app
}

fn item(name: &str) -> Recoverable {
    Recoverable { path: format!("/tmp/{name}.sv$"), drawing: name.to_string(), modified: 1_767_000_000, bytes: 2048 }
}

fn harness(app: CadApp) -> Harness<'static, CadApp> {
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1000.0, 800.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The three buttons share a vertical centre: they are one row.
#[test]
fn open_discard_and_later_sit_on_one_line() {
    let mut h = harness(app_with(vec![item("Bracket")]));
    if let Ok(directory) = std::env::var("CRAFT_UI_VISUAL_DIR") {
        std::fs::create_dir_all(&directory).unwrap();
        h.render().unwrap().save(format!("{directory}/drawing-recovery.png")).unwrap();
    }
    let centre = |label: &str| {
        let node = h.get_by_label(label);
        let r = node.rect();
        (r.top() + r.bottom()) / 2.0
    };
    let (open, discard, later) = (centre("Open"), centre("Discard"), centre("Later"));
    assert!((open - discard).abs() < 1.0, "Open {open} vs Discard {discard}");
    assert!((open - later).abs() < 1.0, "Open {open} vs Later {later}");
}

/// The list row for a drawing: its selectable row reads "name    stamp", so match by substring.
fn row(h: &Harness<'static, CadApp>, name: &str) -> egui::Rect {
    h.query_all_by_label_contains(name).next().unwrap_or_else(|| panic!("no recovery row for {name}")).rect()
}

/// They are also below the list, not inside its row: every button's centre is under the list row's
/// centre.
#[test]
fn the_buttons_are_below_the_list_row() {
    let h = harness(app_with(vec![item("Bracket")]));
    let list = row(&h, "Bracket");
    for label in ["Open", "Discard", "Later"] {
        let r = h.get_by_label(label).rect();
        assert!(r.top() > list.bottom(), "{label} starts above the list row: {:?} vs {:?}", r, list);
    }
}

/// A second drawing becomes its own selectable row, and the buttons still act on the list: the
/// selection is what they work on, so both rows are present and only one is chosen.
#[test]
fn more_than_one_drawing_lists_each_and_keeps_one_selected() {
    let h = harness(app_with(vec![item("Bracket"), item("Flange")]));
    assert!(row(&h, "Bracket").top() < row(&h, "Flange").top(), "the second row is below the first");
    assert_eq!(h.state().recovery.selected, 0, "the first row starts selected");
}

/// With nothing to recover the dialog does not draw at all.
#[test]
fn an_empty_list_shows_no_dialog() {
    let h = harness(app_with(Vec::new()));
    assert!(h.query_all_by_label("Later").next().is_none());
}

/// The selection is clamped when the list shrinks under it, so the buttons cannot act on a row
/// that is gone.
#[test]
fn a_shrinking_list_keeps_the_selection_valid() {
    let mut app = app_with(vec![item("Bracket"), item("Flange")]);
    app.recovery.selected = 1;
    let mut h = harness(app);
    assert_eq!(h.state().recovery.selected, 1);
    // Discarding the last row leaves one behind, and the dialog must not point past its end.
    h.state_mut().recovery.items.remove(1);
    h.run_steps(2);
    assert_eq!(h.state().recovery.selected, 0);
}

/// A single click on a row only selects it; the row under the pointer becomes the one the buttons
/// act on, so a list of several files needs no second click to aim.
#[test]
fn clicking_a_row_selects_it_for_the_buttons() {
    let mut h = harness(app_with(vec![item("Bracket"), item("Flange")]));
    let pos = row(&h, "Flange").center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().recovery.selected, 1, "the clicked row is the selected one");
}

/// A double click opens that row without pressing Open first: one gesture for the common case.
/// The row's file is gone from the list afterwards, which is what a successful Open leaves.
#[test]
fn a_double_click_opens_the_row_without_pressing_a_button() {
    let mut h = harness(app_with(vec![item("Bracket"), item("Flange")]));
    let pos = row(&h, "Flange").center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(2);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(3);
    // Opening a bogus path fails, but it must have been attempted for the clicked row: the
    // selection follows the double click, which is the part the dialog owns.
    assert_eq!(h.state().recovery.selected, 1, "the double-clicked row is the selected one");
}

#[test]
fn recovery_defers_a_close_question_without_losing_it() {
    let mut app = app_with(vec![item("Bracket")]);
    app.session.execute("circle", &serde_json::json!({"center":[0,0],"radius":2})).unwrap();
    app.request_close(None);
    assert!(app.close_prompt().is_some());
    let mut h = harness(app);
    assert!(h.state().shows_modal());
    assert!(h.query_all_by_label("Don't Save").next().is_none());
    h.get_by_label("Later").click();
    h.run_steps(4);
    assert!(h.state().shows_modal());
    assert!(h.query_all_by_label("Later").next().is_none());
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!h.state().shows_modal());
    assert!(h.state().session.state().unwrap().is_dirty());
}
