use cadcraft_engine::cmd::WHEEL_NOTCH;

use super::{CadApp, Handle, Input, Vec2};
use cadcraft_engine::select::{HoverPicker, Rollover};
use std::task::Poll;

#[derive(Clone, Copy, PartialEq)]
struct Probe {
    point: Vec2,
    aperture: f64,
    cycling: bool,
}

/// One worker per canvas at most. Never queue cursor positions: on completion we
/// reuse the geometry but re-test the latest pointer if it moved in the meantime.
#[derive(Default)]
pub(super) struct Hover {
    picker: HoverPicker,
    last: Option<(Probe, Rollover)>,
    #[cfg(not(target_arch = "wasm32"))]
    job: Option<std::sync::mpsc::Receiver<(HoverPicker, Probe, Rollover)>>,
    #[cfg(not(target_arch = "wasm32"))]
    worker_failed: bool,
}

impl Hover {
    pub(super) fn clear_cache(&mut self) {
        self.picker = HoverPicker::default();
        self.last = None;
    }

    /// Keep a rollover while wheel zoom holds the same world point under the cursor.
    pub(super) fn during_zoom(&self, st: &cadcraft_engine::DocState, point: Vec2, scale: f64, cycling: bool) -> Option<&Rollover> {
        let (probe, result) = self.last.as_ref()?;
        (probe.cycling == cycling && probe.point.dist(point) * scale < 0.5 && self.picker.matches(&st.doc, &st.edit_space(), st.viewport_frozen()))
            .then_some(result)
    }

    pub(super) fn at(
        &mut self,
        _ctx: &egui::Context,
        st: &cadcraft_engine::DocState,
        point: Vec2,
        aperture: f64,
        cycling: bool,
        _large: bool,
    ) -> Option<&Rollover> {
        let space = st.edit_space();
        let frozen = st.viewport_frozen();
        let current = Probe { point, aperture, cycling };
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok((picker, query, result)) => {
                    self.picker = picker;
                    self.last = Some((query, result));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) if _large => return None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    log::warn!("canvas: rollover worker failed; disabling background rollover");
                    self.worker_failed = true;
                }
                Err(_) => {}
            }
            self.job = None;
        }
        if !self.last.as_ref().is_some_and(|(q, _)| *q == current && self.picker.matches(&st.doc, &space, frozen)) {
            self.last = None;
            #[cfg(target_arch = "wasm32")]
            let cached_only = false;
            #[cfg(not(target_arch = "wasm32"))]
            let cached_only = _large && !self.worker_failed;
            let answer = self.picker.probe(&st.doc, &space, frozen, point, aperture, cycling, cached_only);
            #[cfg(not(target_arch = "wasm32"))]
            let answer = if answer.is_pending() {
                let mut picker = std::mem::take(&mut self.picker);
                let doc = st.doc.clone();
                let layers = frozen.to_vec();
                let editing = space.clone();
                let ctx = _ctx.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                let spawned = std::thread::Builder::new().name("cadcraft-rollover".into()).spawn(move || {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        picker.probe(&doc, &editing, &layers, point, aperture, cycling, false)
                    }));
                    if let Ok(Poll::Ready(result)) = outcome {
                        let _ = tx.send((picker, current, result));
                    }
                    drop(tx);
                    ctx.request_repaint();
                });
                match spawned {
                    Ok(_) => {
                        self.job = Some(rx);
                        return None;
                    }
                    Err(e) => {
                        log::warn!("canvas: could not start a rollover worker ({e}); picking synchronously");
                        self.worker_failed = true;
                        self.picker.probe(&st.doc, &space, frozen, point, aperture, cycling, false)
                    }
                }
            } else {
                answer
            };
            if let Poll::Ready(result) = answer {
                self.last = Some((current, result));
            }
        }
        self.last.as_ref().map(|(_, result)| result)
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn a_late_rollover_never_highlights_the_old_point_or_drawing() {
    use cadcraft_doc::{Common, Drawing, EntityKind, Line, Space};
    use cadcraft_geom::Vec3;
    let mut doc = Drawing::new_imperial();
    let mut handles = Vec::new();
    for i in 0..cadcraft_engine::spatial::MIN_INDEXED {
        let y = i as f64;
        let line = Line { a: Vec3::new(0., y, 0.), b: Vec3::new(5., y, 0.) };
        handles.push(doc.add(&Space::Model, Common::default(), EntityKind::Line(line)).unwrap());
    }
    let st = cadcraft_engine::DocState::new(doc, "test", None);
    let ctx = egui::Context::default();
    let mut hover = Hover::default();
    let a = Vec2::new(1., 0.);
    let b = Vec2::new(1., 1.);
    assert!(hover.at(&ctx, &st, a, 0.1, true, true).is_none());
    // Deliver a completed job deterministically after the pointer has moved.
    let completed = hover.job.take().unwrap().recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(completed.2.top, Some(handles[0]));
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(completed).unwrap();
    hover.job = Some(rx);
    assert_eq!(hover.at(&ctx, &st, b, 0.1, true, true).unwrap().top, Some(handles[1]));
    let empty = cadcraft_engine::DocState::new(Drawing::new_imperial(), "empty", None);
    assert_eq!(hover.at(&ctx, &empty, b, 0.1, true, false).unwrap().top, None);
}

/// The vertical wheel scroll this frame that zooms, in points, read from the raw wheel events so
/// each notch zooms by its whole step at once, as in standard CAD (#660). egui's smoothed delta
/// spreads a notch over several frames, so quick notches lag behind the wheel. On the desktop,
/// units convert to points as egui does (a line is `line_scroll_speed` points, a page the view's
/// height). On the web, a browser that doesn't count in pixels sends 3 lines (Firefox's default) or
/// 1 page for a notch, so those convert to one [`WHEEL_NOTCH`]. macOS speeds a wheel up: the faster it
/// turns, the more lines each event has, hundreds from a free-spinning one. Such an event, which
/// names a wheel as its source, counts for one notch at most (#4930). Events egui turns into a pinch zoom
/// (⌘/Ctrl) or a sideways scroll (⇧) are left out, as it does.
pub(super) fn wheel_zoom_points(events: &[egui::Event], opts: &egui::InputOptions, page: f32) -> f32 {
    let (line, page) = if cfg!(target_arch = "wasm32") {
        let notch = WHEEL_NOTCH as f32;
        (notch / 3.0, notch)
    } else {
        (opts.line_scroll_speed, page)
    };
    let points: f32 = events
        .iter()
        .filter_map(|e| match e {
            egui::Event::MouseWheel { unit, delta, source, modifiers, .. }
                if !modifiers.matches_any(opts.zoom_modifier) && !modifiers.matches_any(opts.horizontal_scroll_modifier) =>
            {
                Some(match (unit, source) {
                    (egui::MouseWheelUnit::Point, _) => delta.y,
                    (egui::MouseWheelUnit::Line, egui::MouseWheelSource::Wheel) => delta.y.clamp(-1.0, 1.0) * line,
                    (egui::MouseWheelUnit::Line, _) => delta.y * line,
                    (egui::MouseWheelUnit::Page, _) => delta.y * page,
                })
            }
            _ => None,
        })
        .sum();
    if points.is_finite() { points } else { 0.0 }
}

/// The model space tiles on screen (none without tiling): each tile's rectangle in `full`.
/// Start TEXTEDIT on the text, mtext, attribute definition, dimension or multileader text at `p`
/// (the objects its shortcut menu offers Edit Text for, multileaders, #1081, and dimensions, #842);
/// false when there is none.
pub(super) fn edit_text_at(app: &mut CadApp, p: Vec2) -> bool {
    use cadcraft_engine::doc::EntityKind;
    let is_text = cadcraft_engine::cmd::curves::pick_at(&app.session, p).and_then(|h| {
        app.session.doc().ok()?.entity(h).map(|e| match &e.kind {
            EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Dimension(_) => true,
            EntityKind::MLeader(m) => m.text.is_some(),
            _ => false,
        })
    });
    if is_text != Some(true) {
        return false;
    }
    app.start("textedit");
    if let Err(e) = app.session.input(Input::Point(p)) {
        app.session.echo(e.to_string());
    }
    true
}

/// The hatch under world point `w` within the pick aperture (PICKBOX × 1.5 pixels at `scale`
/// pixels per unit), if any.
pub(super) fn hatch_at(app: &CadApp, w: Vec2, scale: f64) -> Option<Handle> {
    let st = app.session.state().ok()?;
    let aperture = app.session.settings.pickbox.max(1.0) * 1.5 / scale.max(1e-12);
    let h = cadcraft_engine::select::pick_in(&st.pick_doc(), &st.edit_space(), st.viewport_frozen(), w, aperture)?;
    matches!(st.doc.entity(h)?.kind, cadcraft_doc::EntityKind::Hatch(_)).then_some(h)
}

/// The image under world point `w` within the pick aperture, if any.
pub(super) fn image_at(app: &CadApp, w: Vec2, scale: f64) -> Option<Handle> {
    let st = app.session.state().ok()?;
    let aperture = app.session.settings.pickbox.max(1.0) * 1.5 / scale.max(1e-12);
    let h = cadcraft_engine::select::pick_in(&st.doc, &st.edit_space(), st.viewport_frozen(), w, aperture)?;
    matches!(st.doc.entity(h)?.kind, cadcraft_doc::EntityKind::Image(_)).then_some(h)
}

/// The array under world point `w` within the pick aperture (PICKBOX × 1.5 pixels at `scale`
/// pixels per unit), if any.
pub(super) fn array_at(app: &CadApp, w: Vec2, scale: f64) -> Option<Handle> {
    let st = app.session.state().ok()?;
    let aperture = app.session.settings.pickbox.max(1.0) * 1.5 / scale.max(1e-12);
    let h = cadcraft_engine::select::pick_in(&st.pick_doc(), &st.edit_space(), st.viewport_frozen(), w, aperture)?;
    st.doc.array_params(st.doc.entity(h)?).is_some().then_some(h)
}

#[cfg(test)]
mod hatch_pick_tests {
    use cadcraft_engine::Session;
    use cadcraft_geom::Vec2;
    use serde_json::json;

    use crate::{CadApp, Services};

    #[test]
    fn hatch_at_finds_a_hatch_under_the_cursor_only() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let hx = app.session.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap()["handle"].as_str().unwrap().to_string();
        app.session.execute("line", &json!({ "points": [[20, 0], [30, 0]] })).unwrap();
        assert_eq!(super::hatch_at(&app, Vec2::new(5.0, 5.0), 10.0).map(|h| h.hex()), Some(hx));
        assert_eq!(super::hatch_at(&app, Vec2::new(25.0, 0.0), 10.0), None, "a line is not a hatch");
        assert_eq!(super::hatch_at(&app, Vec2::new(60.0, 60.0), 10.0), None);
    }

    #[test]
    fn double_clicking_a_hatch_opens_the_hatch_edit_dialog() {
        let mut app = CadApp::new(Session::new(), Services::default());
        app.session.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let hx = app.session.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap()["handle"].as_str().unwrap().to_string();
        let _ = app.session.zoom_extents();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)));
        let frame = |app: &mut CadApp, events: Vec<egui::Event>, time: f64| {
            app.logic(&ctx);
            let input = egui::RawInput { screen_rect: screen, events, time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.ui(ui));
            out.textures_delta.clear();
        };
        frame(&mut app, Vec::new(), 0.0);
        let at = app.canvas.xf.unwrap().to_screen(Vec2::new(5.0, 5.0));
        let button =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::default() };
        frame(&mut app, vec![egui::Event::PointerMoved(at)], 0.1);
        frame(&mut app, vec![button(true), button(false)], 0.2);
        frame(&mut app, vec![button(true), button(false)], 0.3);
        frame(&mut app, Vec::new(), 0.4);
        assert_eq!(app.ui.dialog.as_deref(), Some("hatch"));
        assert_eq!(app.hatch_dlg.as_ref().map(|s| s.edit.iter().map(|h| h.hex()).collect::<Vec<_>>()), Some(vec![hx]));
        // The double-click (at the hatch's centre grip) only opens the dialog: no grip edit.
        assert!(app.session.running.is_none(), "{:?}", app.session.running.as_ref().map(|r| r.machine.name()));
    }
}
