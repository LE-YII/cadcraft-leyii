//! OPTIONS: the dialog opens only when typed or chosen from the menu; the JSON form reads and sets
//! the preferences; the user profile survives a restart (`profile_json` → `load_profile`).

use cadcraft_engine::Session;
use cadcraft_ui_egui::theme::Tokens;
use cadcraft_ui_egui::{CadApp, Services, menus, options};
use egui::Color32;
use serde_json::{Value, json};

fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

fn painted_text(shapes: &[egui::epaint::ClippedShape]) -> String {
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
    let mut text = String::new();
    shapes.iter().for_each(|s| collect(&s.shape, &mut text));
    text
}

/// Two frames (windows fade in), returning the painted text of the last.
fn render(app: &mut CadApp, ctx: &egui::Context) -> String {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() };
    let mut text = String::new();
    for _ in 0..2 {
        app.logic(ctx);
        let mut output = ctx.run_ui(input.clone(), |ui| app.ui(ui));
        text = painted_text(&output.shapes);
        output.textures_delta.clear();
    }
    text
}

#[test]
fn typed_and_menu_open_the_dialog_json_never_does() {
    let mut a = app();
    menus::activate(&mut a, "options");
    assert_eq!(a.ui.dialog.as_deref(), Some("options"));
    for typed in ["OPTIONS", "op", "Preferences"] {
        a.ui.dialog = None;
        a.cmdline(typed);
        assert_eq!(a.ui.dialog.as_deref(), Some("options"), "{typed}");
    }
    a.ui.dialog = None;
    let all = a.run("options", json!({})).unwrap();
    assert!(a.ui.dialog.is_none(), "JSON calls never open dialogs");
    for key in ["theme", "saveFormat", "systemCursor", "modelBackground", "paperBackground", "snapMarkerSize", "OSMODE", "PICKBOX", "CURSORSIZE"] {
        assert!(all.get(key).is_some(), "{key} is reported");
    }
    a.cmdline(r#"options {"PICKBOX": 4}"#);
    assert!(a.ui.dialog.is_none());
    assert_eq!(a.session.settings.pickbox, 4.0);
    // Tools ▸ Options… is in the menu.
    let tools = menus::tree(&a).into_iter().find(|(m, _)| m == "Tools").map(|(_, e)| e).unwrap_or_default();
    assert!(tools.iter().any(|e| matches!(e, menus::Entry::Item { id, .. } if id == "options")));
}

#[test]
fn json_form_sets_interface_and_engine_preferences_all_or_nothing() {
    let mut a = app();
    let r = a
        .run(
            "options",
            json!({"theme": "light", "modelBackground": "#FFFFFF", "snapMarkerSize": 15, "systemCursor": true, "GRIPSIZE": 8, "PICKADD": 0}),
        )
        .unwrap();
    assert_eq!(r["theme"], "light");
    assert_eq!(r["modelBackground"], "#ffffff");
    assert_eq!(r["snapMarkerSize"], json!(15.0));
    assert_eq!(r["GRIPSIZE"], json!(8.0));
    assert_eq!(r["PICKADD"], json!(0));
    assert!(a.ui.system_cursor);

    // A bad interface value or engine name changes nothing.
    let before = a.run("options", json!({})).unwrap();
    for bad in [
        json!({"theme": "sepia", "PICKBOX": 9}),
        json!({"modelBackground": "#12345", "PICKBOX": 9}),
        json!({"modelBackground": 7}),
        json!({"snapMarkerSize": 400}),
        json!({"snapMarkerSize": f64::NAN}),
        json!({"historyLines": 99}),
        json!({"saveFormat": "dxf", "LUNITS": 4}),
        json!({"systemCursor": false, "PICKBOX": "big"}),
        json!("options"),
    ] {
        assert!(a.run("options", bad.clone()).is_err(), "{bad}");
        assert_eq!(a.run("options", json!({})).unwrap(), before, "{bad} changed nothing");
    }

    // null puts a colour back to the default; reset restores everything but the language.
    a.run("options", json!({"modelBackground": null, "interfaceLanguage": "uk"})).unwrap();
    assert_eq!(a.options.model_background, None);
    let r = a.run("options", json!({"reset": true})).unwrap();
    assert_eq!((r["theme"].clone(), r["GRIPSIZE"].clone(), r["snapMarkerSize"].clone()), (json!("dark"), json!(5.0), json!(11.0)));
    assert_eq!(r["interfaceLanguage"], "uk");
}

#[test]
fn profile_survives_a_restart_and_keeps_the_prefs_format() {
    let mut a = app();
    let prefs = a.prefs_json();
    a.run(
        "options",
        json!({"OSMODE": 7, "ORTHOMODE": 1, "AUTOSNAP": 37, "POLARANG": 45, "SNAPMODE": 1, "SNAPUNIT": [2, 2], "GRIDUNIT": [5, 5],
               "DYNMODE": 0, "DYNPIFORMAT": 1, "DYNPICOORDS": 1, "PICKBOX": 6, "APERTURE": 14, "GRIPSIZE": 9, "CURSORSIZE": 100,
               "PICKFIRST": 0, "PICKADD": 0, "QPMODE": 1, "systemCursor": true, "modelBackground": "#000000",
               "paperBackground": "#f0f0e8", "snapMarkerSize": 21}),
    )
    .unwrap();
    assert_eq!(a.prefs_json(), prefs, "the interface prefs keep their own key and format");
    let saved = a.profile_json();

    let mut b = app();
    b.load_profile(&saved);
    let (ra, rb) = (a.run("options", json!({})).unwrap(), b.run("options", json!({})).unwrap());
    assert_eq!(ra, rb);
    assert_eq!(rb["POLARANG"], json!(45.0));
    assert!(!b.session.settings.polarmode, "AUTOSNAP 37 is polar tracking off");
    assert!(b.ui.system_cursor);
}

#[test]
fn hostile_saved_profiles_are_ignored() {
    let defaults = app().run("options", json!({})).unwrap();
    for bad in [
        "".to_string(),
        "not json".into(),
        "[]".into(),
        r#"{"sysvars": "PICKBOX"}"#.into(),
        r#"{"sysvars": {"PICKBOX": "x", "LUNITS": 4, "FONTALT": "evil.ttf"}, "modelBackground": "red", "snapMarkerSize": -1}"#.into(),
        format!(r#"{{"sysvars": {{"PICKBOX": 5}}, "pad": "{}"}}"#, "x".repeat(options::MAX_PROFILE_BYTES)),
    ] {
        let mut b = app();
        b.load_profile(&bad);
        assert_eq!(b.run("options", json!({})).unwrap(), defaults, "{}", bad.get(..60).unwrap_or(&bad));
    }
}

#[test]
fn model_background_reaches_the_drawing_area_tokens() {
    let mut a = app();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let frame = |a: &mut CadApp| {
        let mut out = ctx.run_ui(Default::default(), |ui| a.ui(ui));
        out.textures_delta.clear();
    };
    frame(&mut a);
    assert_eq!(Tokens::get().canvas, Tokens::DARK.canvas);
    a.run("options", json!({"modelBackground": "#ffffff", "paperBackground": "#202020"})).unwrap();
    frame(&mut a);
    let t = Tokens::get();
    assert_eq!(t.canvas, Color32::WHITE);
    assert_eq!(t.paper, Color32::from_gray(0x20));
    assert!(cadcraft_ui_egui::theme::luminance(t.crosshair) < 0.5, "a dark crosshair on a white background");
    assert_ne!(t.grid_minor, Tokens::DARK.grid_minor);
    assert_eq!(t.chrome, Tokens::DARK.chrome, "the interface keeps its theme");
    a.run("options", json!({"reset": true})).unwrap();
    frame(&mut a);
    assert_eq!(Tokens::get(), Tokens::DARK);
}

#[test]
fn every_tab_renders() {
    let mut a = app();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    for (tab, label) in [
        ("paths", "Font search folders"),
        ("plot", "Plot transparency"),
        ("system", "Wheel zoom factor"),
        ("display", "Crosshair size"),
        ("files", "Save new drawings as"),
        ("drafting", "Object snap aperture"),
        ("selection", "Pickbox size"),
        ("preferences", "Interface language"),
        ("profiles", "Reset to Defaults"),
    ] {
        a.ui.dialog = Some(format!("options:{tab}"));
        let text = render(&mut a, &ctx);
        assert!(text.contains(label), "{tab}: {text}");
        assert!(text.contains("User Preferences"), "the tab row shows");
    }
    // Unknown tabs show the first one.
    a.ui.dialog = Some("options:nope".into());
    assert!(render(&mut a, &ctx).contains("Crosshair size"));
    assert_eq!(options::PROFILE_KEY, "cadcraft.profile");
    let _: Value = serde_json::from_str(&a.profile_json()).unwrap();
}

#[test]
fn switching_tabs_keeps_the_options_window_and_close_button_in_place() {
    use egui_kittest::{Harness, kittest::Queryable};

    for size in [egui::vec2(1600.0, 1000.0), egui::vec2(900.0, 460.0)] {
        let mut a = app();
        a.ui.dialog = Some("options:drafting".into());
        let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(size).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            a,
        );
        h.run_steps(5);
        let window = h.get_by_role_and_label(egui::accesskit::Role::Window, "Options").rect();
        let close = h.get_by_role_and_label(egui::accesskit::Role::Button, "Close").rect();
        for label in ["Selection", "Display", "Open and Save", "User Preferences", "Profiles", "Drafting"] {
            h.get_by_label(label).click();
            h.run_steps(4);
            let current = h.get_by_role_and_label(egui::accesskit::Role::Window, "Options").rect();
            assert!(
                (current.min - window.min).length() < 1.0 && (current.size() - window.size()).length() < 1.0,
                "{size:?}, {label}: {window:?} -> {current:?}"
            );
            assert_eq!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Close").rect(), close, "{label}: footer moved");
            assert!(current.bottom() <= size.y && current.top() >= 0.0, "dialog must fit the viewport: {current:?}");
        }
    }
}

#[test]
fn selection_highlight_settings_set_save_and_show_in_the_selection_tab() {
    let mut a = app();
    let r = a.run("options", json!({"selectionColor": "#FF8000", "SELECTIONEFFECT": 0, "SELECTIONPREVIEW": 1, "PREVIEWEFFECT": 1})).unwrap();
    assert_eq!((r["selectionColor"].clone(), r["SELECTIONEFFECT"].clone(), r["PREVIEWEFFECT"].clone()), (json!("#ff8000"), json!(0), json!(1)));
    // The colour reaches the drawing area's palette.
    cadcraft_ui_egui::theme::set_canvas(a.options.canvas());
    assert_eq!(Tokens::get().selection, Color32::from_rgb(0xff, 0x80, 0x00));
    for bad in [json!({"selectionColor": "orange"}), json!({"SELECTIONEFFECT": 3}), json!({"SELECTIONPREVIEW": 9})] {
        assert!(a.run("options", bad.clone()).is_err(), "{bad}");
    }

    let mut b = app();
    b.load_profile(&a.profile_json());
    assert_eq!(b.options.selection_color, Some(Color32::from_rgb(0xff, 0x80, 0x00)));
    assert_eq!((b.session.settings.selectioneffect, b.session.settings.selectionpreview, b.session.settings.previeweffect), (0, 1, 1));
    a.run("options", json!({"selectionColor": null})).unwrap();
    assert_eq!(a.options.selection_color, None);
    cadcraft_ui_egui::theme::set_canvas(cadcraft_ui_egui::theme::Canvas::default());

    // The Selection tab is laid out as AutoCAD's.
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    a.cmdline("options");
    a.ui.dialog = Some("options:selection".into());
    let text = render(&mut a, &ctx);
    for label in [
        "Selection modes",
        "Object grouping",
        "Selection effect color",
        "Grips",
        "Show grips",
        "Object selection limit for display of grips",
        "Selection preview",
        "When a command is active",
        "When no command is active",
        "Visual Effect Settings...",
    ] {
        assert!(text.contains(label), "{label} missing from:\n{text}");
    }
    // Session highlighting and the effects are in Visual Effect Settings, not on the tab.
    for label in ["Highlight selected objects", "Preview effect", "Dashed"] {
        assert!(!text.contains(label), "{label} offered");
    }
    // Visual Effect Settings: the preview and selection effects, the selection area and the
    // preview filter.
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_visual_effects"), true));
    let text = render(&mut a, &ctx);
    for label in [
        "Selection Preview Effect",
        "Dash",
        "Thicken",
        "Both",
        "Selected Objects Effect",
        "Dashed",
        "Selection color",
        "Selection Area Effect",
        "Indicate selection area",
        "Window selection color:",
        "Selection area opacity:",
        "Selection Preview Filter",
        "Objects on locked layers",
        "Hatches",
    ] {
        assert!(text.contains(label), "{label} missing from:\n{text}");
    }
}

/// Visual Effect Settings: each preview and selection effect choice sets its variable.
#[test]
fn the_visual_effect_choices_set_their_variables() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let mut a = app();
    a.cmdline("options");
    a.ui.dialog = Some("options:selection".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            a,
        );
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cc_options_visual_effects"), true));
    h.run_steps(2);
    h.get_by_label("Highlight selected objects").click();
    h.run_steps(2);
    assert!(!h.state().session.settings.highlight);
    assert!(cadcraft_engine::cmd::options::profile(&h.state().session).get("HIGHLIGHT").is_none());
    for (label, v) in [("Thicken", 1), ("Both", 2), ("Dash", 0)] {
        h.get_by_label(label).click();
        h.run_steps(2);
        assert_eq!(h.state().session.settings.previeweffect, v, "{label}");
    }
    for (label, v) in [("Dashed", 0), ("Selection color", 1), ("Dashed", 0)] {
        h.get_by_label(label).click();
        h.run_steps(2);
        assert_eq!(h.state().session.settings.selectioneffect, v, "{label}");
    }
}

#[test]
fn reset_brings_back_hidden_menu_bar_toolbar_and_status_bar() {
    // #1240: with the in-window menu bar, the toolbar and the status bar hidden, OPTIONS ▸ Reset
    // to Defaults (typed, or from the right-click menu) is the way back.
    let mut a = app();
    let d = cadcraft_ui_egui::UiState::default();
    a.ui.in_window_menu = !d.in_window_menu;
    a.ui.show_toolbar = false;
    a.ui.show_status_bar = false;
    a.ui.show_command_line = false;
    a.ui.show_palettes = false;
    a.run("options", json!({"reset": true})).unwrap();
    assert_eq!(a.ui.in_window_menu, d.in_window_menu);
    assert_eq!(a.ui.show_toolbar, d.show_toolbar);
    assert_eq!(a.ui.show_status_bar, d.show_status_bar);
    assert_eq!(a.ui.show_command_line, d.show_command_line);
    assert_eq!(a.ui.show_palettes, d.show_palettes);
}

#[test]
fn the_open_and_save_tab_sets_what_proxy_objects_become_through_the_options_command() {
    let mut a = app();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    a.ui.dialog = Some("options:files".into());
    let text = render(&mut a, &ctx);
    assert!(text.contains("Proxy objects of opened drawings") && text.contains("Stay as they were read"), "{text}");
    // The choice is the profile variable the OPTIONS JSON form sets, so a script does the same.
    a.run("options", json!({"PROXYOBJECTSIMPORT": 2})).unwrap();
    assert_eq!(a.session.settings.proxy_objects_import, 2);
    assert!(render(&mut a, &ctx).contains("Become blocks"));
    // It is kept with the profile.
    let mut b = app();
    b.load_profile(&a.profile_json());
    assert_eq!(b.session.settings.proxy_objects_import, 2);
    assert!(a.run("options", json!({"PROXYOBJECTSIMPORT": 3})).is_err(), "a value out of range is refused");
}

/// With the suite's `AI-MCP` flag the AI Agents tab is the shared Agents page (folders and the
/// closed-app choice, no switch of its own). A missing profile cannot grant local access.
#[test]
fn the_ai_agents_tab_shows_the_launchers_switch() {
    use cadcraft_ui_egui::agents::Agents;
    use craft_automation::agents::{AgentLink, AgentSwitch};
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let mut a = app();
    a.ui.dialog = Some("options:agents".into());
    a.agents = Agents::new(AgentLink::new(None, "CADCraft test"), AgentSwitch::fixed(false, true), None);
    let text = render(&mut a, &ctx);
    assert!(text.contains("This window cannot accept local AI connections") && !text.contains("Folder agents can save to"), "{text}");
    a.agents = Agents::new(AgentLink::new(None, "CADCraft test"), AgentSwitch::fixed(true, false), None);
    let text = render(&mut a, &ctx);
    for shown in ["Control Port", "Folder agents can open from", "Folder agents can save to", "is closed"] {
        assert!(text.contains(shown), "{shown}: {text}");
    }
    assert!(!text.contains("Allow Agent Control"), "the launcher's switch decides: {text}");
}

#[test]
fn layout_display_options_persist_and_do_not_change_the_drawing() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut a = app();
    a.ui.dialog = Some("options:display".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1280., 800.)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            a,
        );
    h.run_steps(4);
    for label in [
        "Display paper shadow",
        "Display paper background",
        "Display printable area",
        "Display Layout and Model tabs",
        "Create viewport in new layouts",
    ] {
        h.get_by_label(label).click();
        h.run_steps(3);
    }
    let mut b = app();
    b.load_profile(&h.state().profile_json());
    assert!(!b.options.show_paper_shadow && !b.options.show_paper_background && !b.options.show_printable_area && !b.options.show_layout_tabs);
    assert!(!b.session.settings.layout_create_viewport);
    assert!(!h.state().session.state().unwrap().is_dirty());
    assert!(b.run("options", json!({"showPaperShadow":true, "showPrintableArea": 0})).is_err());
    assert!(!b.options.show_paper_shadow);
    b.run("options", json!({"reset":true})).unwrap();
    assert!(b.options.show_paper_shadow && b.options.show_paper_background && b.options.show_printable_area && b.options.show_layout_tabs);
}

#[test]
fn display_detail_changes_the_on_screen_curve_not_the_drawing() {
    let mut a = app();
    a.run("circle", json!({"center":[0,0], "radius":10})).unwrap();
    a.run("view.set", json!({"center":[0,0], "height":30})).unwrap();
    a.canvas.zoom_pending = false;
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let revision = a.session.state().unwrap().revision;
    let vertices = [-1, 0, 1].map(|detail| {
        a.run("options", json!({"displayDetail":detail})).unwrap();
        // Force a cold list for each mode rather than race a background refinement.
        a.canvas.list = None;
        render(&mut a, &ctx);
        a.canvas.list.as_ref().unwrap().verts.len()
    });
    assert!(vertices[0] < vertices[1] && vertices[1] < vertices[2], "{vertices:?}");
    assert_eq!(a.session.state().unwrap().revision, revision);
    assert!(a.run("options", json!({"displayDetail":2})).is_err());
    let mut b = app();
    b.load_profile(&a.profile_json());
    assert_eq!(b.options.display_detail, 1);
}

#[test]
fn paper_shadow_switch_controls_painted_sheet_without_rebuilding_the_drawing() {
    let mut a = app();
    a.session.new_drawing(true);
    a.run("layout.set", json!({"name":"Layout1"})).unwrap();
    a.run("view.set", json!({"center": [100, 100], "height": 400})).unwrap();
    a.canvas.zoom_pending = false;
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    render(&mut a, &ctx);
    let revision = a.session.state().unwrap().revision;
    for (paper, shadow) in [(true, true), (true, false), (false, true), (true, true)] {
        a.run("options", json!({"showPaperShadow":shadow,"showPaperBackground":paper})).unwrap();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 1000.))), ..Default::default() };
        let out = ctx.run_ui(input, |ui| {
            a.logic(ui.ctx());
            a.ui(ui);
        });
        let painted =
            out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == Color32::from_black_alpha(110) && r.rect.width() > 100.));
        assert_eq!(painted, paper && shadow);
        assert_eq!(a.session.state().unwrap().revision, revision);
    }
}

#[test]
fn drafting_switches_preserve_polar_flags_and_named_profiles_skip_drawing_and_paths() {
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    let mut a = app();
    a.run("options", json!({"POLARMODE":7, "AUTOSNAP":37, "showPaperShadow":false})).unwrap();
    a.ui.dialog = Some("options:drafting".into());
    let mut h =
        Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1280., 800.)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            a,
        );
    h.run_steps(4);
    for label in ["Polar Tracking (F10)", "Object snap tracking (F11)"] {
        h.get_by_role_and_label(Role::CheckBox, label).click();
        h.run_steps(3);
    }
    h.get_by_label("Profiles").click();
    h.run_steps(3);
    let st = &h.state().session.settings;
    assert!(st.polarmode && st.otrack);
    assert_eq!(st.polar_flags, 7);
    h.get_by_role_and_label(Role::TextInput, "Profile name").focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Profile name").type_text("Paper");
    h.run_steps(2);
    h.get_by_label("Save current settings").click();
    h.run_steps(3);
    let mut prefs: Value = serde_json::from_str(&h.state().prefs_json()).unwrap();
    let preset = &mut prefs["optionProfiles"]["Paper"];
    assert_eq!(preset["showPaperShadow"], false);
    assert!(preset.get("GRIDUNIT").is_none() && preset.get("SAVEFILEPATH").is_none());
    preset["SNAPUNIT"] = json!([999, 999]);
    preset["reset"] = json!(true);
    let mut b = app();
    b.load_prefs(&prefs.to_string());
    b.ui.dialog = Some("options:profiles".into());
    let before = b.run("options", json!({})).unwrap();
    *h.state_mut() = b;
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "Paper").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_steps(3);
    let after = h.state_mut().run("options", json!({})).unwrap();
    assert_eq!(after["showPaperShadow"], false);
    assert_eq!(after["SNAPUNIT"], before["SNAPUNIT"]);
    assert_eq!(after["AUTOSNAP"], 61);
    assert!(!h.state().session.state().unwrap().is_dirty());
}
