use super::{layers_section, properties_section};
use crate::{CadApp, Services};
use cadcraft_engine::Session;
use egui::{Rect, Shape, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

fn texts(shape: &Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
    match shape {
        Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect(), clip)),
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, clip, out)),
        _ => {}
    }
}

#[test]
fn selected_entity_layer_menu_scrolls_to_its_last_layer() {
    let mut app = CadApp::new(Session::default(), Services::default());
    for i in 0..60 {
        app.run("layer.new", json!({ "name": format!("Property Layer {i:02}") })).unwrap();
    }
    app.run("layer.current", json!({ "name": "Property Layer 00" })).unwrap();
    let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    app.run("select", json!({ "handles": [line["handles"][0].clone()] })).unwrap();

    let shot_dir = std::env::var_os("CRAFT_UI_SUITE_SHOTS").map(std::path::PathBuf::from);
    let mut builder = Harness::builder().with_size(vec2(400.0, 600.0));
    if shot_dir.is_some() {
        builder = builder.wgpu();
    }
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            properties_section(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h.get_by_label("Property Layer 00").click();
    h.run_steps(3);
    let last = "Property Layer 59";
    h.get_by_label(last).scroll_to_me();
    h.run_steps(4);

    let mut painted = Vec::new();
    for shape in &h.output().shapes {
        texts(&shape.shape, shape.clip_rect, &mut painted);
    }
    let shown = painted.iter().find(|(text, _, _)| text == last).is_some_and(|(_, at, clip)| clip.contains_rect(*at));
    assert!(shown, "{last} was not scrolled into the visible layer menu: {painted:?}");
    if let Some(directory) = shot_dir {
        std::fs::create_dir_all(&directory).unwrap();
        h.render().unwrap().save(directory.join("cadcraft-properties-layer-menu.png")).unwrap();
    }
}

/// A drawing with 60 layers, "Many 00" current.
fn many_layers() -> CadApp {
    let mut app = CadApp::new(Session::default(), Services::default());
    for i in 0..60 {
        app.run("layer.new", json!({ "name": format!("Many {i:02}") })).unwrap();
    }
    app.run("layer.current", json!({ "name": "Many 00" })).unwrap();
    app
}

/// Opens the drop-down named `combo` in `section` on a short screen, scrolls its last layer into
/// view, and checks the layer is painted inside the list's visible area.
fn last_layer_scrolls_into_view(app: CadApp, section: fn(&mut CadApp, &mut egui::Ui), combo: &str) {
    let mut h = Harness::builder().with_size(vec2(400.0, 600.0)).build_ui_state(
        move |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            section(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h.get_by_label(combo).click();
    h.run_steps(3);
    let last = "Many 59";
    h.get_by_label(last).scroll_to_me();
    h.run_steps(4);
    let mut painted = Vec::new();
    for shape in &h.output().shapes {
        texts(&shape.shape, shape.clip_rect, &mut painted);
    }
    let shown = painted.iter().any(|(text, at, clip)| text == last && clip.contains_rect(*at) && at.bottom() <= 600.0);
    assert!(shown, "{last} can't be scrolled into the list opened from {combo}: {painted:?}");
}

#[test]
fn short_names_keep_the_layer_popup_as_wide_as_the_combo() {
    let mut app = CadApp::new(Session::default(), Services::default());
    for name in ["Center", "Hidden", "Outline", "Title"] {
        app.run("layer.new", json!({"name": name})).unwrap();
    }
    let shot_dir = std::env::var_os("CRAFT_UI_SUITE_SHOTS").map(std::path::PathBuf::from);
    let mut builder = Harness::builder().with_size(vec2(420., 220.));
    if shot_dir.is_some() {
        builder = builder.wgpu();
    }
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui_frame_begin(ui);
            super::layer_combo(ui, app.session.doc().unwrap(), "Outline", 360.);
        },
        app,
    );
    h.run_steps(4);
    let combo = h.get_by_label("Outline").rect();
    h.get_by_label("Outline").click();
    h.run_steps(4);
    let row = h.get_by_label("Center").rect();
    assert!((combo.right() - row.right()).abs() < 10., "{combo:?} {row:?}");
    if let Some(directory) = shot_dir {
        std::fs::create_dir_all(&directory).unwrap();
        h.render().unwrap().save(directory.join("cadcraft-current-layer.png")).unwrap();
        h.state_mut().ui.theme = crate::theme::ThemePref::Light;
        h.run_steps(4);
        h.render().unwrap().save(directory.join("cadcraft-current-layer-light.png")).unwrap();
    }
}

#[test]
fn layers_palette_current_layer_list_scrolls_to_its_last_layer() {
    // #3400: the list under the Layers palette's current layer ran off the bottom of the screen.
    let mut app = many_layers();
    app.ui.show_layer_list = false;
    last_layer_scrolls_into_view(app, layers_section, "Many 00");
}

#[test]
fn properties_current_layer_menu_scrolls_to_its_last_layer() {
    // #3400: with nothing selected, Properties > Layer sets the current layer from the same
    // kind of list.
    last_layer_scrolls_into_view(many_layers(), properties_section, "Many 00");
}

fn classic_layers(app: CadApp) -> Harness<'static, CadApp> {
    let mut builder = Harness::builder().with_size(vec2(420., 480.));
    if std::env::var_os("CRAFT_UI_SUITE_SHOTS").is_some() {
        builder = builder.wgpu();
    }
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui_frame_begin(ui);
            super::classic::show(app, ui, crate::toolbars::Bar::Layers, false);
            ui.add_space(360.);
            ui.label("Outside");
            crate::cmdline::keyboard(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    h.get_by_label("Many 00").click();
    h.run_steps(4);
    h
}

#[test]
fn layer_initial_cycles_in_display_order_and_commits_on_outside_click() {
    use egui::Key;
    let mut app = many_layers();
    for name in ["AXIS_TEXT", "axis", "ASHADE", "Beam", "WALL"] {
        app.run("layer.new", json!({"name": name})).unwrap();
    }
    let mut h = classic_layers(app);
    for (key, expected) in [
        (Key::A, "ASHADE"),
        (Key::A, "axis"),
        (Key::A, "AXIS_TEXT"),
        (Key::A, "ASHADE"),
        (Key::B, "Beam"),
        (Key::A, "ASHADE"),
        (Key::Z, "ASHADE"),
        (Key::W, "WALL"),
    ] {
        h.key_press(key);
        h.event(egui::Event::Text(key.name().to_ascii_lowercase()));
        h.run_steps(5);
        assert!(h.get_by_label(expected).is_focused(), "expected {expected} after {key:?}");
        assert_eq!(h.state().session.doc().unwrap().header.str("CLAYER", "0"), "Many 00");
        assert!(h.state().cmd.buffer.is_empty());
    }
    let mut painted = Vec::new();
    for shape in &h.output().shapes {
        texts(&shape.shape, shape.clip_rect, &mut painted);
    }
    assert!(painted.iter().any(|(text, at, clip)| text == "WALL" && clip.contains_rect(*at)));
    if let Some(dir) = std::env::var_os("CRAFT_UI_SUITE_SHOTS") {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(std::path::PathBuf::from(dir).join("layer-jump.png")).unwrap();
    }
    h.get_by_label("Outside").click();
    h.run_steps(4);
    assert_eq!(h.state().session.doc().unwrap().header.str("CLAYER", "0"), "WALL");
    assert!(!egui::Popup::is_any_open(&h.ctx));
}

#[test]
fn layer_initial_escape_resets_and_enter_confirms_without_moving_selection() {
    use egui::Key;
    let mut app = many_layers();
    let line = app.run("line", json!({"points":[[0,0],[10,0]]})).unwrap();
    app.run("select", json!({"handles":[line["handles"][0].clone()]})).unwrap();
    let id = app.session.selection()[0];
    let mut h = classic_layers(app);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::M);
    h.run_steps(3);
    for key in [Key::M, Key::M, Key::Escape] {
        h.key_press(key);
        h.run_steps(3);
    }
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert_eq!(h.state().session.doc().unwrap().header.str("CLAYER", "0"), "Many 00");
    h.get_by_label("Many 00").click();
    h.run_steps(4);
    for key in [Key::M, Key::ArrowDown, Key::Enter] {
        h.key_press(key);
        h.run_steps(3);
    }
    assert!(!egui::Popup::is_any_open(&h.ctx));
    let doc = h.state().session.doc().unwrap();
    assert_eq!(doc.header.str("CLAYER", "0"), "Many 01");
    assert_eq!(doc.entity(id).unwrap().common.layer, "Many 00");
}
