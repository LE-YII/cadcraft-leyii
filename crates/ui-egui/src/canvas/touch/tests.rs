use super::*;
use cadcraft_engine::Session;
use cadcraft_geom::Vec2;
use egui::{TouchPhase::*, pos2, vec2};

fn frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<Event>) {
    let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 900.))), events, ..Default::default() };
    app.raw_input_hook(ctx, &mut raw);
    app.before_input(ctx);
    ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    })
    .textures_delta
    .clear();
}

fn setup(mut app: CadApp) -> (CadApp, egui::Context, Pos2) {
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let center = app.canvas.rect.unwrap().center();
    (app, ctx, center)
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
}

fn touch(id: u64, phase: TouchPhase, pos: Pos2) -> Event {
    Event::Touch { device_id: TouchDeviceId(1), id: TouchId(id), phase, pos, force: None }
}

fn down(at: Pos2) -> Vec<Event> {
    vec![touch(1, Start, at), Event::PointerMoved(at), button(at, true)]
}

#[test]
fn only_the_last_finger_ends_the_refinement_delay() {
    let mut g = Gesture::default();
    let key = |n| (TouchDeviceId(1), TouchId(n));
    g.contact(key(1), Start, pos2(10., 10.));
    g.contact(key(2), Start, pos2(20., 10.));
    g.contact(key(1), End, pos2(5., 10.));
    assert!(!g.take_release());
    g.contact(key(2), End, pos2(20., 10.));
    assert!(g.take_release());
    assert!(!g.take_release());
    g.contact(key(1), Start, pos2(10., 10.));
    g.contact(key(1), Cancel, pos2(10., 10.));
    g.contact(key(2), Start, pos2(20., 10.));
    assert!(!g.take_release());
}

#[test]
fn moving_midpoint_stays_anchored_through_finger_changes() {
    let (mut app, ctx, c) = setup(CadApp::new(Session::new(), crate::Services::default()));
    let view = app.session.state().unwrap().view();
    app.session.state_mut().unwrap().set_view_quiet(cadcraft_engine::View { twist: 0.6, ..view });
    frame(&mut app, &ctx, down(c));
    let a = c + vec2(40., -20.);
    frame(&mut app, &ctx, vec![touch(1, Move, a), Event::PointerMoved(a)]);
    let one = app.canvas.xf.unwrap();
    assert!(one.to_screen(view.center).distance(a) < 0.01);
    let b = a + vec2(100., 0.);
    frame(&mut app, &ctx, vec![touch(2, Start, b)]);
    assert_eq!(one.center, app.canvas.xf.unwrap().center);
    let anchor = one.to_world(a.lerp(b, 0.5));
    let left = a + vec2(-20., 35.);
    let right = left + vec2(200., 0.);
    frame(&mut app, &ctx, vec![touch(1, Move, left), Event::PointerMoved(left), touch(2, Move, right)]);
    let two = app.canvas.xf.unwrap();
    assert_eq!(two.scale, one.scale * 2.);
    assert!(two.to_screen(anchor).distance(left.lerp(right, 0.5)) < 0.01);
    frame(&mut app, &ctx, vec![touch(1, End, left), button(left, false), Event::PointerGone]);
    assert_eq!(two.center, app.canvas.xf.unwrap().center);
    let last = right + vec2(15., 30.);
    frame(&mut app, &ctx, vec![touch(2, Move, last), Event::PointerMoved(last), touch(2, End, last), button(last, false), Event::PointerGone]);
    let end = app.canvas.xf.unwrap();
    assert!(end.to_screen(two.to_world(right)).distance(last) < 0.01);
    assert_eq!(end.scale, two.scale);
    assert!(!app.canvas.touch.active());
    assert!(app.session.pending_window.is_none());
}

#[test]
fn touch_neither_selects_nor_places_a_line_point_but_mouse_still_does() {
    let (mut app, ctx, c) = setup(CadApp::new(Session::new(), crate::Services::default()));
    let center = app.canvas.xf.unwrap().center;
    app.run("line", serde_json::json!({"points":[[center.x-1.,center.y],[center.x+1.,center.y]]})).unwrap();
    let doc = app.session.state().unwrap().doc.clone();
    frame(&mut app, &ctx, down(c));
    frame(&mut app, &ctx, vec![touch(1, End, c), button(c, false), Event::PointerGone]);
    assert!(app.session.selection().is_empty());
    assert!(app.session.pending_window.is_none());
    app.session.start("line").unwrap();
    app.session.input(cadcraft_engine::Input::Point(Vec2::ZERO)).unwrap();
    let at = c + vec2(60., 80.);
    frame(&mut app, &ctx, down(c));
    frame(&mut app, &ctx, vec![touch(1, Move, at), Event::PointerMoved(at)]);
    frame(&mut app, &ctx, vec![touch(1, End, at), button(at, false), Event::PointerGone]);
    assert_eq!(app.session.active_command_id(), Some("line"));
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.state().unwrap().doc));
    frame(&mut app, &ctx, vec![Event::PointerMoved(c), button(c, true)]);
    frame(&mut app, &ctx, vec![button(c, false)]);
    assert_eq!(app.session.doc().unwrap().model.iter().count(), 2);
}

#[test]
fn navigation_in_unlocked_mspace_only_moves_the_sheet() {
    let (mut app, _, _, _, viewport) = crate::canvas::tests::lines_in_two_viewports();
    app.session.execute("mspace", &serde_json::json!({"handle": viewport})).unwrap();
    let (mut app, ctx, c) = setup(app);
    let st = app.session.state().unwrap();
    let doc = st.doc.clone();
    let sheet = st.paper_view();
    let undo = st.undo.len();
    assert!(!st.active_viewport().unwrap().1.locked);
    let end = c + vec2(55., 35.);
    let mut batch = down(c);
    batch.extend([touch(1, Move, end), Event::PointerMoved(end), touch(1, End, end), button(end, false), Event::PointerGone]);
    frame(&mut app, &ctx, batch);
    let st = app.session.state().unwrap();
    assert_ne!(sheet.center, st.paper_view().center);
    assert!(std::sync::Arc::ptr_eq(&doc, &st.doc));
    assert_eq!(st.undo.len(), undo);
}

#[test]
fn outside_touch_passes_through_and_cancellation_does_not_eat_mouse_input() {
    let (mut app, ctx, c) = setup(CadApp::new(Session::new(), crate::Services::default()));
    let outside = pos2(20., 10.);
    let mut raw = egui::RawInput { events: down(outside), ..Default::default() };
    app.raw_input_hook(&ctx, &mut raw);
    assert_eq!(raw.events, down(outside));
    frame(&mut app, &ctx, down(c));
    let mouse = c + vec2(45., 20.);
    let mut raw = egui::RawInput {
        events: vec![touch(1, Cancel, Pos2::ZERO), Event::PointerGone, Event::PointerMoved(mouse), button(mouse, true)],
        ..Default::default()
    };
    app.raw_input_hook(&ctx, &mut raw);
    assert_eq!(raw.events, vec![Event::PointerMoved(mouse), button(mouse, true)]);
    assert!(!app.canvas.touch.active());
    assert!(app.canvas.touch.pending.is_empty());
}

#[test]
fn two_finger_pan_keeps_scale_and_focus_loss_resets_the_gesture() {
    let (mut app, ctx, c) = setup(CadApp::new(Session::new(), crate::Services::default()));
    let original = app.canvas.xf.unwrap();
    let b = c + vec2(120., 0.);
    let d = vec2(50., 70.);
    let mut batch = down(c);
    batch.extend([touch(2, Start, b), touch(1, Move, c + d), Event::PointerMoved(c + d), touch(2, Move, b + d)]);
    frame(&mut app, &ctx, batch);
    let panned = app.canvas.xf.unwrap();
    assert_eq!(original.scale, panned.scale);
    assert!(panned.to_screen(original.center).distance(c + d) < 0.01);
    let mut raw = egui::RawInput { events: vec![touch(2, End, b + d), button(c, false), Event::WindowFocused(false)], ..Default::default() };
    app.raw_input_hook(&ctx, &mut raw);
    assert_eq!(raw.events, vec![button(c, false), Event::WindowFocused(false)]);
    assert!(!app.canvas.touch.active());
}
