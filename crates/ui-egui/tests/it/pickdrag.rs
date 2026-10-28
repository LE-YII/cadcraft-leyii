//! OPTIONS checkbox and real pointer gestures share the saved PICKDRAG preference.
use cadcraft_engine::Session;
use cadcraft_engine::geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

fn harness() -> Harness<'static, CadApp> {
    harness_with_dt(0.25)
}

fn harness_with_dt(dt: f32) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.canvas.zoom_pending = false;
    app.session.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap();
    app.session.execute("view.set", &json!({"center":[5,0],"height":30})).unwrap();
    let mut h = Harness::builder().with_step_dt(dt).with_size(vec2(1600.0, 1000.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

#[test]
fn short_click_while_moving_latches_a_window_until_the_next_click() {
    for prompting in [false, true] {
        for pickdrag in [0, 2] {
            for held_frames in [0, 1, 4, 12] {
                let mut h = harness_with_dt(1.0 / 120.0);
                h.state_mut().run("options", json!({"PICKDRAG":pickdrag})).unwrap();
                if prompting {
                    h.state_mut().session.start("select").unwrap();
                }
                h.run_steps(2);
                let xf = h.state().canvas.xf.unwrap();
                let a = xf.to_screen(Vec2::new(-2.0, -2.0));
                let b = xf.to_screen(Vec2::new(12.0, 2.0));
                // The mouse was already moving before the down event, and keeps moving while
                // the button is briefly down, then continues after it is released.
                h.input_mut().events.extend([
                    Event::PointerMoved(a - vec2(50.0, 0.0)),
                    Event::PointerMoved(a),
                    Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
                    Event::PointerMoved(a + vec2(20.0, 0.0)),
                ]);
                if held_frames > 0 {
                    h.run_steps(held_frames);
                }
                h.input_mut().events.extend([
                    Event::PointerMoved(a + vec2(60.0, 10.0)),
                    Event::PointerButton { pos: a + vec2(60.0, 10.0), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
                    Event::PointerMoved(b),
                ]);
                h.run_steps(2);
                let pending = h.state().session.pending_window.expect("a moving short click must leave the window open");
                assert!(pending.corner.near(xf.to_world(a), 1e-5), "the corner is the down position, not where the hand moved");
                assert!(h.state().session.selection().is_empty());
                h.event(Event::PointerMoved(b + vec2(10.0, -10.0)));
                h.run_steps(60);
                assert!(h.state().session.pending_window.is_some(), "moving without a held button must keep the window open");
                // The second short click also moves beyond egui's click-distance limit.
                h.input_mut().events.extend([
                    Event::PointerMoved(b),
                    Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
                    Event::PointerMoved(b + vec2(40.0, 0.0)),
                    Event::PointerButton { pos: b + vec2(40.0, 0.0), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
                ]);
                h.run_steps(2);
                assert!(h.state().session.pending_window.is_none());
                assert_eq!(h.state().session.selection().len(), 1);
            }
        }
    }
}

#[test]
fn sustained_hold_still_finishes_a_drag_at_high_frame_rate() {
    for prompting in [false, true] {
        let mut h = harness_with_dt(1.0 / 120.0);
        if prompting {
            h.state_mut().session.start("select").unwrap();
        }
        h.run_steps(2);
        let xf = h.state().canvas.xf.unwrap();
        let a = xf.to_screen(Vec2::new(-2.0, -2.0));
        let b = xf.to_screen(Vec2::new(12.0, 2.0));
        h.input_mut().events.extend([
            Event::PointerMoved(a),
            Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
            Event::PointerMoved(b),
        ]);
        h.run_steps(30);
        assert!(h.state().session.pending_window.is_some(), "a sustained held drag must preview its window");
        assert!(h.state().session.selection().is_empty());
        h.input_mut().events.push(Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
        assert!(h.state().session.pending_window.is_none());
        assert_eq!(h.state().session.selection().len(), 1);
    }
}

fn button(h: &mut Harness<'_, CadApp>, p: Pos2, pressed: bool) {
    h.event(Event::PointerMoved(p));
    h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn drag(h: &mut Harness<'_, CadApp>, a: Pos2, b: Pos2) {
    button(h, a, true);
    for i in 1..=4 {
        h.event(Event::PointerMoved(a + (b - a) * (i as f32 / 4.0)));
        h.run_steps(1);
    }
    button(h, b, false);
    h.run_steps(2);
}

#[test]
fn selection_tab_checkbox_updates_and_persists_the_preference() {
    let mut h = harness();
    h.state_mut().ui.dialog = Some("options:selection".into());
    h.run_steps(3);
    h.get_by_label("Select using two clicks only").click();
    h.run_steps(2);
    assert!(!h.state().session.settings.pickdrag);
    let saved = h.state().profile_json();
    let mut restored = CadApp::new(Session::new(), Services::default());
    restored.load_profile(&saved);
    assert!(!restored.session.settings.pickdrag);
    if let Some(dir) = std::env::var_os("CADCRAFT_SELECTION_SHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join("selection-two-clicks.png")).unwrap();
    }
    h.get_by_label("Select using two clicks only").click();
    h.run_steps(2);
    assert!(h.state().session.settings.pickdrag);
}

#[test]
fn drag_is_disabled_but_two_clicks_still_complete_the_window() {
    for prompting in [false, true] {
        let mut h = harness();
        h.state_mut().run("options", json!({"PICKDRAG":0})).unwrap();
        if prompting {
            h.state_mut().session.start("select").unwrap();
        }
        h.run_steps(2);
        let xf = h.state().canvas.xf.unwrap();
        let a = xf.to_screen(Vec2::new(-2.0, -2.0));
        let b = xf.to_screen(Vec2::new(12.0, 2.0));
        drag(&mut h, a, b);
        assert!(h.state().session.selection().is_empty(), "drag must not complete selection");
        h.state_mut().session.cancel();
        h.state_mut().session.set_selection(Vec::new());
        if prompting {
            h.state_mut().session.start("select").unwrap();
        }
        h.run_steps(2);
        button(&mut h, a, true);
        button(&mut h, a, false);
        assert!(h.state().session.pending_window.is_some());
        // A held-button movement after the first click must not consume the second corner.
        drag(&mut h, a, b);
        assert!(h.state().session.pending_window.is_some());
        assert!(h.state().session.selection().is_empty());
        h.run_steps(30); // Separate deliberate clicks from egui's double-click interval.
        button(&mut h, b, true);
        button(&mut h, b, false);
        assert!(h.state().session.pending_window.is_none());
        assert_eq!(h.state().session.selection().len(), 1);
    }
}

#[test]
fn default_mode_keeps_drag_selection_available() {
    let mut h = harness();
    let xf = h.state().canvas.xf.unwrap();
    drag(&mut h, xf.to_screen(Vec2::new(-2.0, -2.0)), xf.to_screen(Vec2::new(12.0, 2.0)));
    assert!(h.state().session.pending_window.is_none());
    assert_eq!(h.state().session.selection().len(), 1);
}

#[test]
fn quick_click_then_movement_keeps_the_clicked_corner() {
    for prompting in [false, true] {
        for pickdrag in [0, 2] {
            let mut h = harness();
            h.state_mut().run("options", json!({"PICKDRAG":pickdrag})).unwrap();
            if prompting {
                h.state_mut().session.start("select").unwrap();
            }
            h.run_steps(2);
            let xf = h.state().canvas.xf.unwrap();
            let a = xf.to_screen(Vec2::new(-2.0, -2.0));
            let b = xf.to_screen(Vec2::new(12.0, 2.0));
            // A quick click and the following movement can arrive in the same render frame.
            h.input_mut().events.extend([
                Event::PointerMoved(a),
                Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
                Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
                Event::PointerMoved(b),
            ]);
            h.run_steps(2);
            let pending = h.state().session.pending_window.expect("the first click must open a window");
            assert!(pending.corner.near(xf.to_world(a), 1e-5), "the click must not move to the frame's final cursor: {pending:?}");
            assert!(h.state().session.selection().is_empty());
            h.run_steps(30);
            button(&mut h, b, true);
            button(&mut h, b, false);
            assert!(h.state().session.pending_window.is_none());
            assert_eq!(h.state().session.selection().len(), 1);
        }
    }
}

#[test]
fn short_press_latches_but_held_press_finishes_without_an_intermediate_moved_frame() {
    for prompting in [false, true] {
        for press_in_previous_frame in [false, true] {
            let mut h = harness();
            if prompting {
                h.state_mut().session.start("select").unwrap();
            }
            h.run_steps(2);
            let xf = h.state().canvas.xf.unwrap();
            let a = xf.to_screen(Vec2::new(-2.0, -2.0));
            let b = xf.to_screen(Vec2::new(12.0, 2.0));
            h.input_mut().events.extend([
                Event::PointerMoved(a),
                Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
            ]);
            if press_in_previous_frame {
                h.run_steps(1);
            }
            h.input_mut().events.extend([
                Event::PointerMoved(b),
                Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
            ]);
            h.run_steps(2);
            if press_in_previous_frame {
                assert!(h.state().session.pending_window.is_none(), "a sustained drag must complete selection");
                assert_eq!(h.state().session.selection().len(), 1);
            } else {
                let pending = h.state().session.pending_window.expect("a short press must leave the selection window open");
                assert!(pending.corner.near(xf.to_world(a), 1e-5));
                assert!(h.state().session.selection().is_empty());
            }
        }
    }
}

#[test]
fn sustained_drag_uses_release_position_before_the_next_movement() {
    let mut h = harness();
    let xf = h.state().canvas.xf.unwrap();
    let a = xf.to_screen(Vec2::new(-2.0, -2.0));
    let b = xf.to_screen(Vec2::new(12.0, 2.0));
    button(&mut h, a, true);
    // The button is held long enough to mean a drag, and the cursor has already returned to
    // the first corner when the release frame is drawn.
    h.input_mut().events.extend([
        Event::PointerMoved(b),
        Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        Event::PointerMoved(a),
    ]);
    h.run_steps(2);
    assert!(h.state().session.pending_window.is_none());
    assert_eq!(h.state().session.selection().len(), 1, "select the released rectangle, not the frame's final cursor");
}

#[test]
fn quick_object_pick_uses_the_clicked_object_before_movement() {
    let mut h = harness();
    let xf = h.state().canvas.xf.unwrap();
    let a = xf.to_screen(Vec2::new(5.0, 0.0));
    let b = xf.to_screen(Vec2::new(12.0, 2.0));
    h.input_mut().events.extend([
        Event::PointerMoved(a),
        Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
        Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        Event::PointerMoved(b),
    ]);
    h.run_steps(2);
    assert!(h.state().session.pending_window.is_none(), "a click on an object must not turn into a click on empty space");
    assert_eq!(h.state().session.selection().len(), 1);
}

#[test]
fn fast_drags_do_not_start_from_overlay_controls_or_outside_the_canvas() {
    let mut h = harness();
    let rect = h.state().canvas.rect.unwrap();
    let cube = cadcraft_ui_egui::viewcube::Layout::new(rect);
    let ucs = cadcraft_ui_egui::viewcube::ucs_arms(rect);
    for a in [cube.face.center(), cube.pill.center(), ucs[0].center(), rect.center_top() - vec2(0.0, 20.0)] {
        let b = rect.center();
        h.input_mut().events.extend([
            Event::PointerMoved(a),
            Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
            Event::PointerMoved(b),
        ]);
        h.run_steps(1);
        assert!(h.state().session.pending_window.is_none(), "a drag from a control must not start a canvas window: {a:?}");
        button(&mut h, b, false);
        assert!(h.state().session.selection().is_empty());
    }
}
