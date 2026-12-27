//! Panel moves use the real app shell, retain commands, and survive a complete UI-state reload.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, UiState, docking::Panel, menus};
use craft_behavior::dock::{Action, Column, DockEdge, Layout, Node};
use egui::{Event, Modifiers, PointerButton, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

fn harness(state: Option<UiState>, width: f32, scale: f32) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.run("rectang", json!({"p1":[30,30],"p2":[170,110]})).unwrap();
    app.run("circle", json!({"center":[100,70],"radius":26})).unwrap();
    app.run("line", json!({"points":[[30,30],[170,110]]})).unwrap();
    app.run("view.set", json!({"center":[100,70],"height":220})).unwrap();
    if let Some(state) = state {
        app.ui = state;
    }
    app.ui.in_window_menu = false;
    app.integrated_titlebar = true;
    let mut harness = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(width, 760.0))
        .with_pixels_per_point(scale)
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(5);
    harness
}

fn drag(harness: &mut Harness<'_, CadApp>, from: egui::Pos2, to: egui::Pos2) {
    drag_holding(harness, from, to, Modifiers::NONE);
}

/// A drag with `modifiers` held from the press to the release.
fn drag_holding(harness: &mut Harness<'_, CadApp>, from: egui::Pos2, to: egui::Pos2, modifiers: Modifiers) {
    harness.event(Event::ModifiersChanged(modifiers));
    harness.event(Event::PointerMoved(from));
    harness.run_steps(2);
    harness.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers });
    harness.run_steps(2);
    for step in 1..=8 {
        harness.event(Event::PointerMoved(from.lerp(to, step as f32 / 8.0)));
        harness.run_steps(1);
    }
    harness.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers });
    harness.run_steps(4);
    harness.event(Event::ModifiersChanged(Modifiers::NONE));
}

/// The rect of the tab the dock drew for the panel named `label`.
fn tab(h: &Harness<'_, CadApp>, label: &str) -> Rect {
    h.get_by_role_and_label(egui::accesskit::Role::Tab, label).rect()
}

/// The columns of the dock on `side`, from the window edge inwards.
fn columns(layout: &Layout<Panel>, side: DockEdge) -> Vec<Column<Panel>> {
    let mut nodes: Vec<&Node<Panel>> = layout.root.iter().collect();
    while let Some(node) = nodes.pop() {
        match node {
            Node::Split { first, second, .. } => nodes.extend([&**first, &**second]),
            Node::Dock { side: s, columns, .. } if *s == side => return columns.clone(),
            _ => {}
        }
    }
    Vec::new()
}

/// The panels of each group of each column of the dock on `side`.
fn dock_panels(layout: &Layout<Panel>, side: DockEdge) -> Vec<Vec<Vec<Panel>>> {
    columns(layout, side).iter().map(|column| column.groups.iter().map(|group| group.panels.clone()).collect()).collect()
}

/// The tab groups outside the docks: the frames of the split tree.
fn frames(layout: &Layout<Panel>) -> Vec<Vec<Panel>> {
    let mut out = Vec::new();
    let mut nodes: Vec<&Node<Panel>> = layout.root.iter().collect();
    while let Some(node) = nodes.pop() {
        match node {
            Node::Split { first, second, .. } => nodes.extend([&**first, &**second]),
            Node::Tabs { panels, .. } => out.push(panels.clone()),
            Node::Stack { entries, .. } => out.push(entries.iter().map(|entry| entry.panel).collect()),
            _ => {}
        }
    }
    out
}

#[test]
fn default_layout_is_tool_sets_left_and_the_palettes_right_in_dock_columns() {
    use cadcraft_ui_egui::docking::{PALETTES_WIDTH, TOOL_SETS_WIDTH, default_workspace, validate};
    let workspace = default_workspace();
    validate(&workspace).unwrap();
    let layout = workspace.layout();
    assert!(workspace.hidden().is_empty() && layout.floating.is_empty());
    assert_eq!(frames(layout), [[Panel::Canvas]]);
    let start = columns(layout, DockEdge::Start);
    let end = columns(layout, DockEdge::End);
    assert_eq!(dock_panels(layout, DockEdge::Start), [[[Panel::ToolSets]]]);
    assert_eq!(dock_panels(layout, DockEdge::End), [vec![vec![Panel::Layers], vec![Panel::Properties]]]);
    assert_eq!((start[0].width, end[0].width), (Some(TOOL_SETS_WIDTH), Some(PALETTES_WIDTH)));
    assert!(start.iter().chain(&end).all(|column| !column.iconic));
    assert!(start.iter().chain(&end).flat_map(|column| &column.groups).all(|group| group.height.is_none() && !group.minimized));
    assert!(!layout.contains(&Panel::QuickCalc) && !layout.contains(&Panel::ExternalRefs));

    // Drawn: Tool Sets left of the drawing, Layers above Properties right of it, Layers at its
    // own height and Properties taking the rest of the column.
    let h = harness(None, 1280.0, 1.0);
    let drawing = h.state().canvas.rect.expect("the drawing view is drawn");
    let tools = tab(&h, "Tool Sets");
    let layers = tab(&h, "Layers");
    let properties = tab(&h, "Properties");
    assert!(tools.right() <= drawing.left() + 1.0, "{tools:?} {drawing:?}");
    assert!(layers.left() >= drawing.right() - 1.0 && properties.left() >= drawing.right() - 1.0, "{layers:?} {properties:?} {drawing:?}");
    // Layers keeps most of its own height above Properties.
    assert!(properties.top() - layers.bottom() > 200.0, "{layers:?} {properties:?}");
}

#[test]
fn text_style_manager_opens_as_a_native_panel() {
    let mut h = harness(None, 1280.0, 1.0);
    h.state_mut().run("ui.panel.textstyles", serde_json::Value::Null).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.docking.layout().contains(&Panel::TextStyles));
    assert!(h.state().ui.dialog.is_none());
    tab(&h, "Text Style Manager");
    h.state_mut().run("ui.dock", json!({"operation":"close","panel":"textStyles"})).unwrap();
    h.run_steps(4);
    assert!(!h.state().ui.docking.layout().contains(&Panel::TextStyles));
    h.state_mut().run("ui.panel.textstyles", serde_json::Value::Null).unwrap();
    h.run_steps(4);
    tab(&h, "Text Style Manager");
}

#[test]
fn a_palette_column_collapses_to_icons_beside_the_drawing() {
    let mut h = harness(None, 1280.0, 1.0);
    h.state_mut().run("ui.dock", json!({"action":{"SetIconic":{"panel":"layers","iconic":true}}})).unwrap();
    h.run_steps(4);
    assert!(columns(h.state().ui.docking.layout(), DockEdge::End)[0].iconic);
    let drawing = h.state().canvas.rect.unwrap();
    assert!(h.query_by_role_and_label(egui::accesskit::Role::Tab, "Layers").is_none(), "an iconic column shows no tabs");
    // The toolbar has a Properties button too: the icons are the ones right of the drawing.
    let icon = |label: &str| {
        h.query_all_by_label(label)
            .map(|node| node.rect())
            .find(|rect| rect.left() >= drawing.right() - 1.0)
            .unwrap_or_else(|| panic!("no {label} icon"))
    };
    let (layers, properties) = (icon("Layers"), icon("Properties"));
    assert!(layers.left() >= drawing.right() - 1.0 && layers.top() < properties.top(), "{layers:?} {properties:?}");
}

#[test]
fn real_panel_drag_float_close_reopen_and_full_workspace_reload() {
    let mut harness = harness(None, 1280.0, 1.0);
    let source = tab(&harness, "Layers").center();
    let target = tab(&harness, "Tool Sets").center();
    drag(&mut harness, source, target);
    let location = harness.state().ui.docking.layout().location(&Panel::Layers).unwrap();
    assert_eq!(location.anchor, Some(Panel::ToolSets));
    harness.state_mut().run("ui.dock", json!({"operation":"float", "panel":"layers", "rect":[400,250,300,350]})).unwrap();
    harness.run_steps(5);
    let rect = harness.state().ui.docking.layout().floating.iter().find(|group| group.contains(&Panel::Layers)).unwrap().rect;
    harness.get_by_label("Close Layers").click();
    harness.run_steps(4);
    assert!(!harness.state().ui.docking.layout().contains(&Panel::Layers));
    harness.state_mut().run("ui.toggle.palettes", json!({"on": false})).unwrap();
    harness.run_steps(3);
    harness.state_mut().run("ui.toggle.palettes", json!({"on": true})).unwrap();
    harness.run_steps(4);
    assert_eq!(harness.state().ui.docking.layout().floating.iter().find(|group| group.contains(&Panel::Layers)).unwrap().rect, rect);
    let saved = serde_json::to_string(&harness.state().ui).unwrap();
    let expected = serde_json::to_value(&harness.state().ui.docking).unwrap();
    let mut reloaded = self::harness(Some(serde_json::from_str(&saved).unwrap()), 1280.0, 1.0);
    assert_eq!(serde_json::to_value(&reloaded.state().ui.docking).unwrap(), expected);
    reloaded.state_mut().run("ui.dock", json!({"operation":"move", "panel":"layers", "target":"toolSets", "zone":"center"})).unwrap();
    reloaded.run_steps(4);
    reloaded.get_by_role_and_label(egui::accesskit::Role::Tab, "Tool Sets").click();
    reloaded.run_steps(3);
    reloaded.get_by_label("Line").click();
    reloaded.run_steps(3);
    assert_eq!(reloaded.state().session.running.as_ref().map(|command| command.id.as_str()), Some("line"));
}

#[test]
fn invalid_requests_leave_document_and_panel_layout_unchanged() {
    let mut harness = harness(None, 1000.0, 1.0);
    let before = serde_json::to_value(&harness.state().ui.docking).unwrap();
    let drawing = harness.state().session.doc().unwrap().clone();
    for params in [
        json!({"operation":"float", "panel":"canvas", "rect":[100,100,400,300]}),
        json!({"operation":"move", "panel":"toolSets", "target":"canvas", "zone":"center"}),
        json!({"operation":"float", "panel":"layers", "rect":[0,0,-1,200]}),
        json!({"operation":"move", "panel":"missing", "target":"canvas", "zone":"right"}),
        json!({"operation":"float", "panel":"layers", "rect":[1e39,0,300,200]}),
        json!({"operation":"resizeStack", "panel":"layers", "height":1e39}),
        json!({"operation":"resizeSplit", "path":[true,true,true,true,true,true,true,true], "size":{"Ratio":0.5}}),
        json!({"operation":"move", "panel":"layers", "target":"properties", "zone":"right", "before":null}),
        json!({"operation":"spin", "panel":"layers"}),
        json!({"action":{"Float":{"panel":"canvas","rect":[0,0,100,100]}}}),
        json!({"action":{"MovePanel":{"panel":"canvas","to":{"NewDock":{"side":"Start"}}}}}),
        json!({"action":{"Move":{"panel":"layers","anchor":"canvas","placement":{"Tab":{"before":null}}}}}),
        json!(null),
    ] {
        assert!(harness.state_mut().run("ui.dock", params.clone()).is_err(), "{params}");
        assert_eq!(serde_json::to_value(&harness.state().ui.docking).unwrap(), before);
        assert_eq!(harness.state().session.doc().unwrap(), &drawing);
    }
}

#[test]
fn docking_renders_default_float_and_redocked_at_normal_and_narrow_sizes() {
    for width in [900.0, 1280.0] {
        for scale in [1.0, 2.0] {
            let mut harness = harness(None, width, scale);
            for state in ["default", "floating", "redocked"] {
                if state == "floating" {
                    harness.state_mut().run("ui.dock", json!({"operation":"float", "panel":"layers", "rect":[160,100,300,380]})).unwrap();
                } else if state == "redocked" {
                    harness
                        .state_mut()
                        .run("ui.dock", json!({"operation":"move", "panel":"layers", "target":"properties", "zone":"center"}))
                        .unwrap();
                }
                harness.run_steps(5);
                harness.state().ui.docking.validate().unwrap();
                let content = harness.state().ui.docking.layout().panels();
                assert_eq!(content.len(), 4);
                assert!(content.contains(&&Panel::Canvas));
                if let Ok(directory) = std::env::var("CRAFT_UI_DOCKING_DIR") {
                    std::fs::create_dir_all(&directory).unwrap();
                    harness.render().unwrap().save(format!("{directory}/cad-{width}-{scale}-{state}.png")).unwrap();
                }
            }
        }
    }
}

#[test]
fn automation_reaches_column_and_group_resizes_tab_reorder_and_minimize_through_the_same_handler() {
    let mut h = harness(None, 1280.0, 1.0);
    let act = |h: &mut Harness<'_, CadApp>, action: Action<Panel>| {
        h.state_mut().run("ui.dock", json!({"action": serde_json::to_value(action).unwrap()})).unwrap();
    };
    act(&mut h, Action::resize_column(Panel::ToolSets, 280.0));
    act(&mut h, Action::resize_group(Panel::Layers, Some(160.0)));
    let layout = h.state().ui.docking.layout();
    assert_eq!(columns(layout, DockEdge::Start)[0].width, Some(280.0));
    assert_eq!(columns(layout, DockEdge::End)[0].groups[0].height, Some(160.0));
    h.state_mut().run("ui.dock", json!({"operation":"move","panel":"layers","target":"properties","zone":"center","before":null})).unwrap();
    assert_eq!(dock_panels(h.state().ui.docking.layout(), DockEdge::End), [[[Panel::Properties, Panel::Layers]]]);
    act(&mut h, Action::set_minimized(Panel::Layers, true));
    h.run_steps(4);
    assert!(columns(h.state().ui.docking.layout(), DockEdge::End)[0].groups[0].minimized);
    assert_eq!(columns(h.state().ui.docking.layout(), DockEdge::Start)[0].width, Some(280.0));
}

#[test]
fn grouped_restore_preserves_order_and_rectangle_in_both_close_orders_after_reload() {
    use cadcraft_ui_egui::docking::{default_workspace, permissions, reveal_panel};
    use craft_behavior::dock::DockPlacement;
    for order in [[Panel::Layers, Panel::Properties], [Panel::Properties, Panel::Layers]] {
        let mut workspace = default_workspace();
        let rect = Rect::from_min_size(egui::pos2(50.0, 60.0), vec2(320.0, 400.0));
        workspace.apply(Action::float(Panel::Layers, rect), false, permissions).unwrap();
        workspace.apply(Action::move_beside(Panel::Properties, Panel::Layers, DockPlacement::tab(Some(Panel::Layers))), false, permissions).unwrap();
        let expected: Vec<Panel> = workspace.layout().floating[0].panels().copied().collect();
        for panel in order {
            workspace.set_visible(panel, false, None, false, permissions).unwrap();
        }
        let saved = serde_json::to_string(&workspace).unwrap();
        workspace = serde_json::from_str(&saved).unwrap();
        reveal_panel(&mut workspace, Panel::Properties).unwrap();
        reveal_panel(&mut workspace, Panel::Layers).unwrap();
        assert_eq!(workspace.layout().floating.len(), 1);
        assert_eq!(workspace.layout().floating[0].panels().copied().collect::<Vec<_>>(), expected);
        assert_eq!(workspace.layout().floating[0].rect, rect);
    }
}

#[test]
fn palettes_off_and_on_reopen_a_floating_group_as_one_window() {
    let mut h = harness(None, 1280.0, 1.0);
    h.state_mut().run("ui.dock", json!({"operation":"float","panel":"layers","rect":[400,250,300,350]})).unwrap();
    h.state_mut().run("ui.dock", json!({"operation":"move","panel":"properties","target":"layers","zone":"center"})).unwrap();
    h.state_mut().run("ui.dock", json!({"operation":"close","panel":"properties"})).unwrap();
    h.state_mut().run("ui.toggle.palettes", json!({"on": false})).unwrap();
    h.run_steps(3);
    h.state_mut().run("ui.toggle.palettes", json!({"on": true})).unwrap();
    h.run_steps(3);
    let floating = &h.state().ui.docking.layout().floating;
    assert_eq!(floating.len(), 1, "{floating:?}");
    assert!(floating[0].contains(&Panel::Layers) && floating[0].contains(&Panel::Properties), "{floating:?}");
}

#[test]
fn palettes_off_and_on_restore_the_right_dock_column() {
    let mut h = harness(None, 1280.0, 1.0);
    let before = h.state().ui.docking.layout().clone();
    h.state_mut().run("ui.toggle.palettes", json!({"on": false})).unwrap();
    h.run_steps(3);
    assert!(!h.state().ui.docking.layout().contains(&Panel::Layers) && !h.state().ui.docking.layout().contains(&Panel::Properties));
    h.state_mut().run("ui.toggle.palettes", json!({"on": true})).unwrap();
    h.run_steps(3);
    let layout = h.state().ui.docking.layout();
    assert_eq!(dock_panels(layout, DockEdge::End), dock_panels(&before, DockEdge::End));
    assert_eq!(columns(layout, DockEdge::End)[0].width, columns(&before, DockEdge::End)[0].width);
}

#[test]
fn window_menu_reopens_closed_and_new_palettes_in_their_dock_groups() {
    use cadcraft_ui_egui::docking::{PALETTES_WIDTH, TOOL_SETS_WIDTH};
    let mut h = harness(None, 1280.0, 1.0);
    // A closed palette comes back where it was.
    h.state_mut().run("ui.dock", json!({"operation":"close","panel":"layers"})).unwrap();
    h.run_steps(3);
    menus::activate(h.state_mut(), "ui.panel.layers");
    h.run_steps(3);
    assert_eq!(dock_panels(h.state().ui.docking.layout(), DockEdge::End), [vec![vec![Panel::Layers], vec![Panel::Properties]]]);
    // Tool Sets turned off and on in the Window menu comes back in the left dock at its width.
    menus::activate(h.state_mut(), "ui.toggle.toolsets");
    h.run_steps(3);
    assert!(!h.state().ui.docking.layout().contains(&Panel::ToolSets));
    menus::activate(h.state_mut(), "ui.toggle.toolsets");
    h.run_steps(3);
    let layout = h.state().ui.docking.layout();
    assert_eq!(dock_panels(layout, DockEdge::Start), [[[Panel::ToolSets]]]);
    assert_eq!(columns(layout, DockEdge::Start)[0].width, Some(TOOL_SETS_WIDTH));
    // After Reset nothing has a recorded place: External References opens below Properties.
    h.state_mut().run("ui.dock.reset", json!({})).unwrap();
    h.state_mut().run("xref", serde_json::Value::Null).unwrap();
    h.run_steps(3);
    assert_eq!(
        dock_panels(h.state().ui.docking.layout(), DockEdge::End),
        [vec![vec![Panel::Layers], vec![Panel::Properties], vec![Panel::ExternalRefs]]]
    );
    // Tool Sets with no recorded place and no left dock makes one at its width.
    let mut workspace = cadcraft_ui_egui::docking::default_workspace();
    workspace.apply(Action::close(Panel::ToolSets), false, cadcraft_ui_egui::docking::permissions).unwrap();
    // Nothing records where Tool Sets was.
    let workspace = cadcraft_ui_egui::docking::Workspace::from_parts(workspace.layout().clone(), Vec::new(), workspace.floated().to_vec());
    h.state_mut().ui.docking = workspace;
    h.state_mut().ui.show_toolsets = false;
    menus::activate(h.state_mut(), "ui.toggle.toolsets");
    h.run_steps(3);
    let layout = h.state().ui.docking.layout();
    assert_eq!(dock_panels(layout, DockEdge::Start), [[[Panel::ToolSets]]]);
    assert_eq!(columns(layout, DockEdge::Start)[0].width, Some(TOOL_SETS_WIDTH));
    // With the palettes off, External References makes a new right dock at the palettes' width.
    h.state_mut().run("ui.dock.reset", json!({})).unwrap();
    h.state_mut().run("ui.toggle.palettes", json!({"on": false})).unwrap();
    h.run_steps(3);
    h.state_mut().run("xref", serde_json::Value::Null).unwrap();
    h.run_steps(3);
    let layout = h.state().ui.docking.layout();
    assert_eq!(dock_panels(layout, DockEdge::End), [[[Panel::ExternalRefs]]]);
    assert_eq!(columns(layout, DockEdge::End)[0].width, Some(PALETTES_WIDTH));
    assert_eq!(frames(layout), [[Panel::Canvas]]);
}

#[test]
fn explicit_properties_open_restores_closed_panel_and_activates_inactive_tab() {
    let mut harness = harness(None, 1000.0, 1.0);
    harness.state_mut().run("ui.dock", json!({"operation":"close","panel":"properties"})).unwrap();
    harness.state_mut().cmdline("PROPERTIES");
    assert!(harness.state().ui.docking.layout().contains(&Panel::Properties));
    harness.state_mut().run("ui.dock", json!({"operation":"float","panel":"layers","rect":[400,250,300,350]})).unwrap();
    harness.state_mut().run("ui.dock", json!({"operation":"move","panel":"properties","target":"layers","zone":"center"})).unwrap();
    harness.state_mut().run("ui.dock", json!({"operation":"activate","panel":"layers"})).unwrap();
    harness.state_mut().run("ui.panel.properties", json!({})).unwrap();
    harness.run_steps(3);
    let location = harness.state().ui.docking.layout().location(&Panel::Properties).unwrap();
    assert_eq!(location.anchor, Some(Panel::Layers));
    assert_eq!(harness.state().ui.docking.layout().panel_state(&Panel::Properties), craft_behavior::dock::PanelState::Front);
}

#[test]
fn middle_press_over_floating_panel_does_not_pan_drawing() {
    let mut harness = harness(None, 1280.0, 1.0);
    harness.state_mut().run("ui.dock", json!({"operation":"float","panel":"layers","rect":[400,250,300,350]})).unwrap();
    harness.run_steps(4);
    let before = harness.state().session.state().unwrap().view();
    let at = egui::pos2(450.0, 330.0);
    harness.event(Event::PointerMoved(at));
    harness.event(Event::PointerButton { pos: at, button: PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE });
    harness.run_steps(2);
    harness.event(Event::PointerMoved(at + egui::vec2(40.0, 25.0)));
    harness.run_steps(3);
    let after = harness.state().session.state().unwrap().view();
    assert_eq!(after.center, before.center);
    assert_eq!(after.height, before.height);
    harness.event(Event::PointerButton { pos: at, button: PointerButton::Middle, pressed: false, modifiers: Modifiers::NONE });
    harness.run_steps(2);
}

fn type_command(h: &mut Harness<'_, CadApp>, command: &str) {
    h.ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    h.event(Event::Text(command.into()));
    h.run_steps(1);
    assert_eq!(h.state().cmd.buffer, command);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().cmd.buffer.is_empty());
}

#[test]
fn properties_typed_in_rendered_command_line_reopens_and_selects_actual_workspace() {
    let mut h = harness(None, 1280.0, 1.0);
    h.state_mut().run("ui.dock", json!({"operation":"close","panel":"properties"})).unwrap();
    h.run_steps(3);
    let drawing = h.state().session.doc().unwrap().clone();
    let tools = h.state().ui.docking.layout().location(&Panel::ToolSets).unwrap();
    type_command(&mut h, "PROPERTIES");
    assert_eq!(dock_panels(h.state().ui.docking.layout(), DockEdge::End), [vec![vec![Panel::Layers], vec![Panel::Properties]]]);
    assert_eq!(h.state().ui.docking.layout().location(&Panel::ToolSets).unwrap(), tools);

    h.state_mut().run("ui.dock", json!({"operation":"float","panel":"layers","rect":[400,250,300,350]})).unwrap();
    h.state_mut().run("ui.dock", json!({"operation":"move","panel":"properties","target":"layers","zone":"center"})).unwrap();
    h.state_mut().run("ui.dock", json!({"operation":"activate","panel":"layers"})).unwrap();
    h.run_steps(3);
    type_command(&mut h, "PROPERTIES");
    assert!(h.state().ui.docking.layout().floating.iter().any(|group| group.contains(&Panel::Properties)));
    assert_eq!(h.state().ui.docking.layout().panel_state(&Panel::Properties), craft_behavior::dock::PanelState::Front);
    assert_eq!(h.state().session.doc().unwrap(), &drawing);
}

#[test]
fn reset_typed_in_canvas_preserves_authoritative_workspace_replacement() {
    let mut h = harness(None, 1280.0, 1.0);
    h.state_mut().run("ui.dock", json!({"operation":"float","panel":"layers","rect":[400,200,300,350]})).unwrap();
    h.run_steps(3);
    let drawing = h.state().session.doc().unwrap().clone();
    type_command(&mut h, "ui.dock.reset");
    let expected = cadcraft_ui_egui::docking::default_workspace();
    assert_eq!(h.state().ui.docking.layout(), expected.layout());
    assert_eq!(h.state().ui.docking.hidden(), expected.hidden());
    assert_eq!(h.state().session.doc().unwrap(), &drawing);
}

#[test]
fn collapsed_tool_sets_leave_a_visible_control_that_expands_them() {
    let mut h = harness(None, 1280.0, 1.0);
    h.get_by_label("Collapse Tool Sets").click();
    h.run_steps(4);
    assert!(!h.state().ui.show_toolsets);
    assert!(h.query_by_role_and_label(egui::accesskit::Role::Tab, "Tool Sets").is_none());
    h.get_by_label("Expand Tool Sets").click();
    h.run_steps(4);
    assert!(h.state().ui.show_toolsets);
    assert!(h.query_by_label("Expand Tool Sets").is_none());
    h.get_by_role_and_label(egui::accesskit::Role::Tab, "Tool Sets").click();
    h.run_steps(3);
    h.get_by_label("Line").click();
    h.run_steps(3);
    assert_eq!(h.state().session.running.as_ref().map(|command| command.id.as_str()), Some("line"));
    h.state_mut().session.cancel();
    // Window > Tool Sets (Cmd+3) stays the keyboard route back.
    h.get_by_label("Collapse Tool Sets").click();
    h.run_steps(4);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Num3);
    h.run_steps(4);
    assert!(h.state().ui.show_toolsets);
}

#[test]
fn palettes_dock_at_all_four_edges_and_float_over_the_center() {
    let mut h = harness(None, 1280.0, 1.0);
    let document = h.state().session.doc().unwrap().clone();
    let drawing = h.state().canvas.rect.expect("the drawing view is drawn");
    // The center floats, while the two horizontal edges split off a real row.
    for to in [drawing.center(), drawing.center_top() + vec2(0., 4.), drawing.center_bottom() - vec2(0., 4.)] {
        h.state_mut().run("ui.dock.reset", json!({})).unwrap();
        h.run_steps(3);
        let from = tab(&h, "Layers").center();
        drag(&mut h, from, to);
        let layout = h.state().ui.docking.layout();
        assert_eq!(dock_panels(layout, DockEdge::End), [[[Panel::Properties]]], "{to:?}");
        if to == drawing.center() {
            assert_eq!(frames(layout), [[Panel::Canvas]], "{to:?}: {:?}", layout.root);
            assert!(layout.floating.iter().any(|window| window.contains(&Panel::Layers)), "{to:?}: {layout:?}");
        } else {
            assert!(layout.floating.is_empty());
            assert!(frames(layout).contains(&vec![Panel::Layers]));
            let canvas = h.state().canvas.rect.unwrap();
            assert!(if to.y < drawing.center().y { canvas.top() > drawing.top() } else { canvas.bottom() < drawing.bottom() });
        }
    }
    // The left window edge, where Tool Sets docks: the drop leaves the drawing the only frame and Tool Sets in its
    // column. Whether the palette becomes a new outer column there is the dock's own edge-drop rule.
    h.state_mut().run("ui.dock.reset", json!({})).unwrap();
    h.run_steps(3);
    let from = tab(&h, "Layers").center();
    drag(&mut h, from, egui::pos2(3.0, drawing.center().y));
    let layout = h.state().ui.docking.layout();
    assert!(dock_panels(layout, DockEdge::Start).concat().concat().contains(&Panel::ToolSets), "{:?}", layout.root);
    assert_eq!(frames(layout), [[Panel::Canvas]]);
    // Without a left dock, the left window edge makes one.
    h.state_mut().run("ui.dock.reset", json!({})).unwrap();
    h.state_mut().run("ui.toggle.toolsets", json!({"on": false})).unwrap();
    h.run_steps(4);
    assert!(columns(h.state().ui.docking.layout(), DockEdge::Start).iter().all(|column| column.groups.is_empty()));
    let drawing = h.state().canvas.rect.unwrap();
    let from = tab(&h, "Layers").center();
    drag(&mut h, from, egui::pos2(drawing.left() + 3.0, drawing.center().y));
    let layout = h.state().ui.docking.layout();
    assert_eq!(dock_panels(layout, DockEdge::Start), [[[Panel::Layers]]], "{:?}", layout.root);
    assert_eq!(frames(layout), [[Panel::Canvas]]);
    assert_eq!(h.state().session.doc().unwrap(), &document);
}

/// The title bar of the floating window holding `panel`: its heading, above the tab row.
fn floating_title(h: &Harness<'_, CadApp>, panel: Panel) -> Rect {
    let window = h.state().ui.docking.layout().floating.iter().find(|window| window.contains(&panel)).expect("the panel floats").rect;
    h.query_all_by_role(egui::accesskit::Role::Heading)
        .map(|node| node.rect())
        .find(|rect| window.contains_rect(*rect))
        .expect("the window has a title bar")
}

#[test]
fn floating_palette_docks_when_dragged_by_its_title_bar() {
    // Issue #3021: a floating palette moved by its title bar onto a dock column docks there, as in AutoCAD; before,
    // only a drag on its tab docked and the title bar just moved it.
    let mut h = harness(None, 1280.0, 1.0);
    h.state_mut().run("ui.dock", json!({"operation":"float","panel":"properties","rect":[400,250,300,350]})).unwrap();
    h.run_steps(4);
    let document = h.state().session.doc().unwrap().clone();
    let title = floating_title(&h, Panel::Properties);
    let layers = tab(&h, "Layers");
    let to = egui::pos2(layers.center().x, layers.bottom() + 120.0);
    // Grab the title bar left of its close button.
    let from = egui::pos2(title.center().x - 40.0, title.center().y);
    drag(&mut h, from, to);
    let layout = h.state().ui.docking.layout();
    assert!(layout.floating.is_empty(), "{layout:?}");
    assert!(dock_panels(layout, DockEdge::End).concat().concat().contains(&Panel::Properties), "{:?}", layout.root);
    assert_eq!(frames(layout), [[Panel::Canvas]]);
    assert_eq!(h.state().session.doc().unwrap(), &document);

    // Ctrl/Cmd held at the release keeps the palette floating.
    h.state_mut().run("ui.dock", json!({"operation":"float","panel":"properties","rect":[400,250,300,350]})).unwrap();
    h.run_steps(4);
    let title = floating_title(&h, Panel::Properties);
    let from = egui::pos2(title.center().x - 40.0, title.center().y);
    let layers = tab(&h, "Layers");
    let to = egui::pos2(layers.center().x, layers.bottom() + 120.0);
    drag_holding(&mut h, from, to, Modifiers::COMMAND);
    let layout = h.state().ui.docking.layout();
    assert!(layout.floating.iter().any(|window| window.contains(&Panel::Properties)), "{layout:?}");
}

/// Every closable panel's tab has a visible close button, docked and floating, and it closes the panel; the drawing
/// has none.
#[test]
fn every_closable_panel_tab_has_a_close_button_that_closes_it() {
    let mut h = harness(None, 1280.0, 1.0);
    assert!(h.query_by_label("Close Tool Sets").is_some(), "docked tabs show a close button");
    assert!(h.query_by_label("Close Drawing").is_none(), "the drawing view is not a closable panel");
    // External References opens as a tab; its button sits beside the title, not over it.
    h.state_mut().run("ui.dock", json!({"operation":"open","panel":"externalReferences"})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.docking.layout().contains(&Panel::ExternalRefs));
    let close = h.get_by_label("Close External References").rect();
    let title = tab(&h, "External References");
    assert!(close.width() < title.width(), "the close button does not cover the panel title");
    h.get_by_label("Close External References").click();
    h.run_steps(4);
    assert!(!h.state().ui.docking.layout().contains(&Panel::ExternalRefs));
    h.get_by_label("Close Layers").click();
    h.run_steps(4);
    assert!(!h.state().ui.docking.layout().contains(&Panel::Layers));
    // Floating panels get the same button.
    h.state_mut().run("ui.dock", json!({"operation":"float","panel":"properties","rect":[400,250,300,350]})).unwrap();
    h.run_steps(4);
    h.get_by_label("Close Properties").click();
    h.run_steps(4);
    assert!(!h.state().ui.docking.layout().contains(&Panel::Properties));
}

#[test]
fn toolsets_layout_menu_docks_below_tabs_and_survives_hide_reload_and_left_return() {
    let mut h = harness(None, 1280.0, 1.0);
    let document = h.state().session.doc().unwrap().clone();
    h.get_by_label("Tool Sets layout").click();
    h.run_steps(3);
    h.get_by_label("Dock Below Drawing Tabs").click();
    h.run_steps(4);
    let tools = h.get_by_label("Line").rect();
    let drawing = h.state().canvas.rect.unwrap();
    assert!(tools.bottom() < drawing.top(), "Tool Sets must sit above the drawing: {tools:?} {drawing:?}");
    assert!(h.query_by_role_and_label(egui::accesskit::Role::Tab, "Tool Sets").is_none(), "the top toolbar has no title row");
    assert!(h.state().ui.docking.layout().floating.is_empty());
    assert!(h.query_by_label("Line").is_some());
    if let Ok(directory) = std::env::var("CRAFT_TOOLSETS_REVIEW_DIR") {
        std::fs::create_dir_all(&directory).unwrap();
        h.render().unwrap().save(format!("{directory}/toolsets-top.png")).unwrap();
    }
    h.state_mut().run("ui.toggle.toolsets", json!({"on":false})).unwrap();
    h.run_steps(3);
    let saved = serde_json::to_string(&h.state().ui).unwrap();
    let mut reloaded = harness(Some(serde_json::from_str(&saved).unwrap()), 1280.0, 1.0);
    reloaded.state_mut().run("ui.toggle.toolsets", json!({"on":true})).unwrap();
    reloaded.run_steps(4);
    assert!(reloaded.get_by_label("Line").rect().bottom() < reloaded.state().canvas.rect.unwrap().top());
    reloaded.state_mut().run("ui.toolsets.left", json!({})).unwrap();
    reloaded.run_steps(4);
    assert_eq!(dock_panels(reloaded.state().ui.docking.layout(), DockEdge::Start), [[[Panel::ToolSets]]]);
    assert_eq!(h.state().session.doc().unwrap(), &document);
    assert_eq!(reloaded.state().session.doc().unwrap(), &document);
}

#[test]
fn dragging_toolsets_to_the_top_edge_creates_a_toolbar_row() {
    let mut h = harness(None, 1280.0, 1.0);
    let document = h.state().session.doc().unwrap().clone();
    let from = h.get_by_label("Move Tool Sets").rect().center();
    let drawing = h.state().canvas.rect.unwrap();
    drag(&mut h, from, egui::pos2(drawing.center().x, drawing.top() + 3.0));
    assert!(h.state().ui.docking.layout().floating.is_empty(), "the top drop must dock instead of float");
    assert!(h.get_by_label("Line").rect().bottom() < h.state().canvas.rect.unwrap().top());
    assert_eq!(h.state().session.doc().unwrap(), &document);
    cadcraft_ui_egui::docking::validate(&h.state().ui.docking).unwrap();
    let from = h.get_by_label("Move Tool Sets").rect().center();
    let to = h.state().canvas.rect.unwrap().center();
    drag(&mut h, from, to);
    assert_eq!(h.state().ui.docking.layout().floating.len(), 1, "the compact grip must still undock the toolbar");
    assert_eq!(h.state().session.doc().unwrap(), &document);
}

#[test]
fn floating_toolsets_reflow_when_the_window_is_resized() {
    let mut h = harness(None, 1280.0, 1.0);
    h.state_mut().run("ui.dock", json!({"operation":"float", "panel":"toolSets", "rect":[80,100,840,330]})).unwrap();
    h.run_steps(5);
    let category = |h: &Harness<'_, CadApp>, label: &str| h.query_all_by_label(label).find(|node| node.rect().width() > 50.0).unwrap().rect();
    let draw = category(&h, "Draw");
    let hatch = category(&h, "Hatch");
    assert!((draw.top() - hatch.top()).abs() < 1.0 && hatch.left() > draw.right());
    if let Ok(directory) = std::env::var("CRAFT_TOOLSETS_REVIEW_DIR") {
        std::fs::create_dir_all(&directory).unwrap();
        h.render().unwrap().save(format!("{directory}/toolsets-floating-wide.png")).unwrap();
    }
    h.state_mut().run("ui.dock", json!({"operation":"moveFloating", "panel":"toolSets", "rect":[80,100,240,500]})).unwrap();
    h.run_steps(5);
    let draw = category(&h, "Draw");
    let hatch = category(&h, "Hatch");
    assert!(hatch.top() > draw.bottom(), "a resized floating window must restack its categories: {draw:?} {hatch:?}");
    if let Ok(directory) = std::env::var("CRAFT_TOOLSETS_REVIEW_DIR") {
        h.render().unwrap().save(format!("{directory}/toolsets-floating-narrow.png")).unwrap();
    }
}

#[test]
fn closing_floating_toolsets_frees_the_edge_and_remembers_the_window() {
    let mut h = harness(None, 1280.0, 1.0);
    h.get_by_label("Collapse Tool Sets").click();
    h.run_steps(4);
    h.get_by_label("Expand Tool Sets").click();
    h.run_steps(4);
    h.state_mut().run("ui.toolsets.float", json!({})).unwrap();
    h.run_steps(5);
    let left = h.state().canvas.rect.unwrap().left();
    let rect = h.state().ui.docking.layout().floating[0].rect;
    h.get_by_label("Close").click();
    h.run_steps(5);
    assert!(!h.state().ui.show_toolsets);
    assert!(h.query_by_label("Expand Tool Sets").is_none());
    assert_eq!(h.state().canvas.rect.unwrap().left(), left);
    let saved = serde_json::to_value(&h.state().ui).unwrap();
    let mut h = harness(Some(serde_json::from_value(saved).unwrap()), 1280.0, 1.0);
    assert!(h.query_by_label("Expand Tool Sets").is_none());
    assert!(!h.state().ui.docking.layout().contains(&Panel::ToolSets));
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Num3);
    h.run_steps(5);
    assert!(h.state().ui.show_toolsets);
    assert_eq!(h.state().ui.docking.layout().floating[0].rect, rect);
}

fn steps(h: &mut Harness<'_, CadApp>, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        h.state_mut().before_input(&ctx);
        h.run_steps(1);
    }
}

fn context_menu(h: &mut Harness<'_, CadApp>, pos: egui::Pos2) {
    h.event(Event::PointerMoved(pos));
    steps(h, 2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        steps(h, 3);
    }
}

#[test]
fn floating_window_menu_tracks_interface_language() {
    use cadcraft_ui_egui::i18n::Preference;
    let mut h = harness(None, 1280.0, 1.0);
    h.state_mut().run("ui.toolsets.float", json!({})).unwrap();
    for (lang, close, labels) in [
        (Preference::Chinese, "关闭", ["浮动面板", "停靠面板", "关闭面板", "关闭标签组", "浮动标签组"]),
        (Preference::English, "Close", ["Float", "Dock Panel", "Close", "Close Tab Group", "Float Tab Group"]),
    ] {
        h.state_mut().ui.interface_language = lang;
        steps(&mut h, 5);
        let before = h.ctx.cumulative_pass_nr();
        steps(&mut h, 2);
        assert_eq!(h.ctx.cumulative_pass_nr() - before, 2, "an idle floating window must not keep requesting extra passes");
        let pos = h.get_by_label(close).rect().center() - vec2(100.0, 0.0);
        context_menu(&mut h, pos);
        let before = h.ctx.cumulative_pass_nr();
        steps(&mut h, 2);
        assert_eq!(h.ctx.cumulative_pass_nr() - before, 2, "an open menu must settle");
        for text in labels {
            assert!(h.query_by_role_and_label(egui::accesskit::Role::MenuItem, text).is_some(), "missing {text}: {h:?}");
        }
        h.key_press(egui::Key::Escape);
        steps(&mut h, 3);
    }
}

#[test]
fn iconic_menu_tracks_interface_language() {
    use cadcraft_ui_egui::i18n::Preference;
    let mut h = harness(None, 1280.0, 1.0);
    h.state_mut().run("ui.dock", json!({"action":{"SetIconic":{"panel":"layers","iconic":true}}})).unwrap();
    for (lang, label, labels) in [
        (Preference::Chinese, "图层", ["关闭", "关闭标签组", "展开面板", "自动折叠图标面板"]),
        (Preference::English, "Layers", ["Close", "Close Tab Group", "Expand Panels", "Auto-Collapse Iconic Panels"]),
    ] {
        h.state_mut().ui.interface_language = lang;
        steps(&mut h, 5);
        let drawing = h.state().canvas.rect.unwrap();
        let pos = h.query_all_by_label(label).map(|node| node.rect()).find(|rect| rect.left() >= drawing.right() - 1.0).expect("panel icon").center();
        context_menu(&mut h, pos);
        for text in labels {
            assert!(h.query_all_by_label(text).next().is_some(), "missing {text}: {h:?}");
        }
        h.key_press(egui::Key::Escape);
        steps(&mut h, 3);
    }
}

#[test]
fn classic_bars_share_rows_reorder_float_redock_and_restore() {
    let mut h = harness(None, 1480., 1.);
    h.state_mut().ui.in_window_menu = true;
    let doc = h.state().session.doc().unwrap().clone();
    for id in ["ui.toggle.layerbar", "ui.toggle.stylebar", "ui.toggle.propertybar"] {
        h.state_mut().run(id, json!({"on":true})).unwrap();
    }
    h.run_steps(4);
    let layer = h.get_by_label("Move layer toolbar").rect().center();
    let style = h.get_by_label("Move style toolbar").rect().center();
    let props = h.get_by_label("Move property toolbar").rect().center();
    assert!(layer.x < style.x && props.y > style.y && layer.y == style.y);
    drag(&mut h, props, layer + vec2(22., 0.));
    let props = h.get_by_label("Move property toolbar").rect().center();
    assert!(props.x < h.get_by_label("Move layer toolbar").rect().center().x);
    let to = h.state().canvas.rect.unwrap().center();
    drag(&mut h, props, to);
    let floating = h.get_by_label("Move property toolbar").rect().center();
    assert!(floating.distance(to) < 5., "{floating:?} {to:?}");
    drag(&mut h, floating, egui::pos2(1476., 360.));
    assert!(h.get_by_label("Move property toolbar").rect().left() > 1200.);
    let from = h.get_by_label("Move style toolbar").rect().center();
    drag(&mut h, from, egui::pos2(700., 724.));
    assert!(h.get_by_label("Move style toolbar").rect().top() > 650.);
    let from = h.get_by_label("Move Tool Sets").rect().center();
    let to = h.get_by_label("Move layer toolbar").rect().center() + vec2(420., 0.);
    drag(&mut h, from, to);
    let grip = h.get_by_label("Move Tool Sets").rect();
    assert!(grip.left() > 180. && grip.top() < h.state().canvas.rect.unwrap().top(), "{grip:?}");
    assert!(!h.state().ui.docking.layout().contains(&Panel::ToolSets));
    if let Ok(dir) = std::env::var("CRAFT_TOOLSETS_REVIEW_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(format!("{dir}/custom-bars.png")).unwrap();
    }
    let expected = serde_json::to_value(&h.state().ui.toolbars).unwrap();
    h.state_mut().run("ui.toggle.toolsets", json!({"on":false})).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("Move Tool Sets").is_none());
    let ui = serde_json::from_value(serde_json::to_value(&h.state().ui).unwrap()).unwrap();
    let mut h = harness(Some(ui), 1480., 1.);
    h.state_mut().run("ui.toggle.toolsets", json!({"on":true})).unwrap();
    h.run_steps(4);
    assert_eq!(serde_json::to_value(&h.state().ui.toolbars).unwrap(), expected);
    assert!(h.get_by_label("Move Tool Sets").rect().left() > 180.);
    assert_eq!(h.state().session.doc().unwrap(), &doc);
    h.state_mut().run("ui.dock.reset", json!({})).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("Move layer toolbar").is_none());
    assert_eq!(dock_panels(h.state().ui.docking.layout(), DockEdge::Start), [[[Panel::ToolSets]]]);
}

#[test]
fn toolset_tab_can_be_dragged_between_menu_and_drawing_tabs() {
    let mut h = harness(None, 1450., 1.);
    h.state_mut().ui.in_window_menu = true;
    h.run_steps(4);
    let previous = h.state().canvas.rect.unwrap().top();
    let from = tab(&h, "Tool Sets").center();
    drag(&mut h, from, egui::pos2(580., previous - 26.));
    let grip = h.get_by_label("Move Tool Sets").rect();
    assert!(grip.top() < previous - 18., "{grip:?} {previous} {:?}", h.state().ui.toolbars);
    assert!(h.state().ui.docking.layout().floating.is_empty());
    let from = h.get_by_label("Move quick toolbar").rect().center();
    drag(&mut h, from, egui::pos2(720., grip.top() + 1.));
    let quick = h.get_by_label("Move quick toolbar").rect();
    assert!(quick.top() > 60. && quick.bottom() <= h.get_by_label("Move Tool Sets").rect().top());
}

#[test]
fn layer_toolbar_changes_defaults_or_the_selected_entity() {
    let mut h = harness(None, 1280., 1.);
    h.state_mut().run("ui.toggle.palettes", json!({"on":false})).unwrap();
    h.state_mut().run("ui.toggle.layerbar", json!({"on":true})).unwrap();
    for layer in ["WALL", "WINDOWS"] {
        h.state_mut().run("layer.new", json!({"name":layer})).unwrap();
    }
    h.run_steps(3);
    let choose = |h: &mut Harness<'_, CadApp>, layer: &str| {
        let pos = h.get_by_label("Move layer toolbar").rect().center() + vec2(125., 0.);
        h.event(Event::PointerMoved(pos));
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        h.get_by_label(layer).click();
        h.run_steps(3);
    };
    choose(&mut h, "WALL");
    assert_eq!(h.state().session.doc().unwrap().header.str("CLAYER", ""), "WALL");
    let circle = h.state_mut().run("circle", json!({"center":[100,70],"radius":8})).unwrap();
    h.state_mut().run("select", json!({"handles":[circle["handle"]]})).unwrap();
    h.run_steps(3);
    let id = h.state().session.selection()[0];
    choose(&mut h, "WINDOWS");
    let d = h.state().session.doc().unwrap();
    assert_eq!(d.header.str("CLAYER", ""), "WALL");
    assert_eq!(d.entity(id).unwrap().common.layer, "WINDOWS");
}

#[test]
fn classic_tools_menu_and_layer_switches_are_independent() {
    use egui::accesskit::Role;
    let mut h = harness(None, 1480., 1.);
    h.state_mut().ui.in_window_menu = true;
    h.state_mut().ui.show_palettes = false;
    h.state_mut().run("layer.new", json!({"name":"WALL"})).unwrap();
    h.run_steps(4);
    for (label, grip) in [("Layers", "Move layer toolbar"), ("Styles", "Move style toolbar"), ("Properties", "Move property toolbar")] {
        h.get_by_role_and_label(Role::Button, "Tools").click();
        h.run_steps(4);
        for item in ["Toolbars", "AutoCAD"] {
            h.get_by_role_and_label(Role::Button, item).hover();
            h.run_steps(4);
        }
        for name in ["Layers", "Styles", "Properties"] {
            h.get_by_role_and_label(Role::CheckBox, name);
        }
        h.get_by_role_and_label(Role::CheckBox, label).click();
        h.run_steps(4);
        assert!(h.query_by_label(grip).is_some());
    }
    if let Ok(dir) = std::env::var("CRAFT_TOOLSETS_REVIEW_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(format!("{dir}/classic-rows.png")).unwrap();
    }
    h.get_by_role_and_label(Role::ComboBox, "0").click();
    h.run_steps(4);
    for name in ["On/Off, WALL", "Freeze/Thaw, WALL", "Lock/Unlock, WALL"] {
        h.get_by_label(name).click();
        h.run_steps(3);
    }
    let d = h.state().session.doc().unwrap();
    let wall = d.layer("WALL").unwrap();
    assert!(!wall.on && wall.frozen && wall.locked);
    assert_eq!(d.header.str("CLAYER", ""), "0");
    h.get_by_label("Color, WALL").click();
    h.run_steps(3);
    assert!(h.query_by_label("Index Color").is_some());
}

#[test]
fn compact_style_and_property_controls_apply_the_chosen_values() {
    let mut h = harness(None, 1280., 1.);
    h.state_mut().ui.show_palettes = false;
    h.state_mut().run("style", json!({"name":"Notes","height":2.5})).unwrap();
    h.state_mut().run("style.current", json!({"name":"Standard"})).unwrap();
    for cmd in ["ui.toggle.stylebar", "ui.toggle.propertybar"] {
        h.state_mut().run(cmd, json!({"on":true})).unwrap();
    }
    h.run_steps(4);
    for (grip, offset, label) in [("Move style toolbar", 85., "Notes"), ("Move property toolbar", 460., "0.25 mm")] {
        let pos = h.get_by_label(grip).rect().center() + vec2(offset, 0.);
        h.event(Event::PointerMoved(pos));
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        h.get_by_label(label).scroll_to_me();
        h.run_steps(6);
        h.get_by_label(label).click();
        h.run_steps(3);
    }
    let header = &h.state().session.doc().unwrap().header;
    assert_eq!(header.str("TEXTSTYLE", ""), "Notes");
    assert_eq!(header.i64("CELWEIGHT", -1), 25);
}

#[test]
fn command_line_snaps_resizes_reopens_and_floats_without_drawing() {
    let mut h = harness(None, 1360., 1.);
    let doc = h.state().session.doc().unwrap().clone();
    let canvas = h.state().canvas.rect.unwrap();
    let grip = h.get_by_label("Move Command Line").rect().center();
    drag(&mut h, grip, egui::pos2(grip.x, canvas.bottom() + 8.));
    assert!(h.state().ui.command_line_docked);
    let docked = h.state().canvas.rect.unwrap();
    let input = h.state().cmd.ime_rect.unwrap().0;
    assert!(input.width() > 1300. && input.top() > docked.bottom(), "{input:?} {docked:?}");
    assert!((input.bottom() - canvas.bottom()).abs() <= 2.);
    if let Ok(dir) = std::env::var("CRAFT_CMDLINE_REVIEW_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        h.state_mut().ui.interface_language = cadcraft_ui_egui::i18n::Preference::Chinese;
        for line in ["Command: CUTCLIP", "*Cancel*", "Command: PASTECLIP"] {
            h.state_mut().session.echo(line.to_owned());
        }
        steps(&mut h, 4);
        h.render().unwrap().save(format!("{dir}/command-docked.png")).unwrap();
        h.state_mut().ui.interface_language = cadcraft_ui_egui::i18n::Preference::English;
        steps(&mut h, 4);
    }
    let top = docked.center_bottom() + vec2(0., 1.);
    drag(&mut h, top, top - vec2(0., 32.));
    assert_eq!(h.state().ui.history_lines, 5);
    assert!(h.state().canvas.rect.unwrap().bottom() < docked.bottom() - 30.);
    h.get_by_label("Close Command Line").click();
    h.run_steps(4);
    assert!(!h.state().ui.show_command_line);
    assert_eq!(h.state().canvas.rect.unwrap(), canvas);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Num9);
    h.run_steps(4);
    assert!(h.state().ui.show_command_line && h.state().ui.command_line_docked);
    h.key_press(egui::Key::F2);
    h.run_steps(3);
    assert!(h.state().cmd.expanded);
    h.key_press(egui::Key::F2);
    h.run_steps(3);
    let grip = h.get_by_label("Move Command Line").rect().center();
    drag(&mut h, grip, canvas.center());
    assert!(!h.state().ui.command_line_docked);
    assert_eq!(h.state().canvas.rect.unwrap(), canvas);
    let bar = h.state().cmd.ime_rect.unwrap().0;
    assert!((bar.center().y - canvas.center().y).abs() < 3.);
    let saved = serde_json::to_value(&h.state().ui).unwrap();
    let restored = harness(Some(serde_json::from_value(saved).unwrap()), 1360., 1.);
    assert_eq!(restored.state().cmd.ime_rect.unwrap().0, bar);
    drag(&mut h, bar.center(), canvas.center_bottom() - vec2(0., 3.));
    assert!(h.state().ui.command_line_docked);
    assert!(h.state().session.pending_window.is_none());
    assert_eq!(h.state().session.doc().unwrap(), &doc);
}
