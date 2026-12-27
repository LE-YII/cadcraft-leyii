//! Windows touchscreen navigation. Capture the contact before egui sees a primary
//! press: waiting for a second finger would already have picked or placed a point.
use super::{CadApp, Pos2, Rect, Xf, over_canvas_menu};
use egui::{Event, PointerButton, TouchDeviceId, TouchId, TouchPhase};

type Contact = (TouchDeviceId, TouchId);

const MAX_CONTACTS: usize = 10;
// A hidden viewport can receive multiple input batches without a paint pass.
const MAX_PENDING: usize = 64;

#[derive(Default)]
pub(super) struct Gesture {
    fingers: Vec<(Contact, Pos2)>,
    start: Option<Span>,
    pending: Vec<(Span, Span)>,
    drawing: Option<u64>,
    released: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Span {
    center: Pos2,
    distance: f32,
}

impl Gesture {
    pub(super) fn active(&self) -> bool {
        !self.fingers.is_empty()
    }

    pub(super) fn take_release(&mut self) -> bool {
        std::mem::take(&mut self.released) && !self.active()
    }

    fn span(&self) -> Option<Span> {
        match self.fingers.as_slice() {
            [] => None,
            [(_, p)] => Some(Span { center: *p, distance: 0.0 }),
            [(_, a), (_, b), ..] => Some(Span { center: a.lerp(*b, 0.5), distance: a.distance(*b) }),
        }
    }

    // Sample both fingers together, not after each individual Move. A change in the
    // contact set always starts a new baseline, even within a single input batch.
    fn flush(&mut self) {
        let end = self.span();
        if let (Some(a), Some(b)) = (self.start, end)
            && a != b
            && self.pending.len() < MAX_PENDING
        {
            self.pending.push((a, b));
        }
        self.start = end;
    }

    fn contact(&mut self, key: Contact, phase: TouchPhase, pos: Pos2) {
        let index = self.fingers.iter().position(|(id, _)| *id == key);
        if phase == TouchPhase::Start {
            self.flush();
            if let Some(i) = index {
                self.fingers.remove(i);
            }
            if pos.is_finite() && self.fingers.len() < MAX_CONTACTS {
                self.fingers.push((key, pos));
            }
            self.start = self.span();
        } else if let Some(i) = index {
            if phase != TouchPhase::Cancel && pos.is_finite() {
                self.fingers[i].1 = pos;
            }
            if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                self.flush();
                self.fingers.remove(i);
                self.released = self.fingers.is_empty();
                self.start = self.span();
            }
        }
    }

    pub(super) fn navigate(&mut self, session: &mut cadcraft_engine::Session, rect: Rect) {
        if self.pending.is_empty() {
            return;
        }
        let pending = self.pending.drain(..);
        let Some(st) = session.try_state_mut() else { return };
        if self.drawing != Some(st.uid) || !rect.is_positive() {
            return;
        }
        for (a, b) in pending {
            // Near coincident contacts have no reliable scale. Keep translation only.
            let factor = if a.distance >= 4.0 && b.distance >= 4.0 { f64::from(b.distance) / f64::from(a.distance) } else { 1.0 };
            let v = st.paper_view();
            let xf = Xf { rect, center: v.center, scale: f64::from(rect.height()) / v.height, twist: v.twist };
            let offset = |p: Pos2| xf.screen_delta_to_world(p - rect.center());
            st.pan_zoom_display(offset(a.center), offset(b.center), factor);
        }
    }
}

/// egui-winit emits Touch followed immediately by its mouse emulation for the
/// primary contact. A secondary contact has no such suffix. In particular a
/// real mouse release following a secondary End must not be eaten.
fn pointer_echo(phase: TouchPhase, at: Pos2, tail: &[Event]) -> usize {
    use Event::{PointerButton as Button, PointerGone, PointerMoved};
    use TouchPhase::*;
    match (phase, tail) {
        (Start, [PointerMoved(p), Button { pos, button: PointerButton::Primary, pressed: true, .. }, ..]) if at == *p && at == *pos => 2,
        (Move, [PointerMoved(p), ..]) if at == *p => 1,
        // The release uses the last move position, not necessarily the End position.
        (End, [Button { button: PointerButton::Primary, pressed: false, .. }, PointerGone, ..]) => 2,
        (End | Cancel, [PointerGone, ..]) => 1,
        _ => 0,
    }
}

fn capture(app: &mut CadApp, ctx: &egui::Context, viewport: egui::ViewportId, key: Contact, phase: TouchPhase, pos: Pos2) -> bool {
    if phase == TouchPhase::Start {
        // A floating panel or widget above the drawing keeps regular touch clicks.
        let drawing = crate::framework::drawing_id();
        if !pos.is_finite() || !ctx.widgets_at(viewport, pos).is_some_and(|(_, click, _)| click == Some(drawing)) || over_canvas_menu(app, pos) {
            return false;
        }
        if !app.canvas.touch.active() {
            app.canvas.touch.drawing = app.canvas.rect.filter(|r| r.contains(pos)).and_then(|_| app.session.state().ok().map(|st| st.uid));
        }
    } else if !app.canvas.touch.fingers.iter().any(|(id, _)| *id == key) {
        return false;
    }
    app.canvas.touch.contact(key, phase, pos);
    true
}

pub(crate) fn route_touch(app: &mut CadApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    // Compact in place, keeping unrelated mouse and keyboard events in original order.
    let events = &mut raw.events;
    let mut kept = 0;
    let mut i = 0;
    while i < events.len() {
        match events[i] {
            Event::Touch { device_id, id, phase, pos, .. } if capture(app, ctx, raw.viewport_id, (device_id, id), phase, pos) => {
                i += 1 + pointer_echo(phase, pos, &events[i + 1..]);
                continue;
            }
            Event::WindowFocused(false) => app.canvas.touch = Gesture::default(),
            _ => {}
        }
        if i != kept {
            events.swap(i, kept);
        }
        kept += 1;
        i += 1;
    }
    events.truncate(kept);
    if raw.focused {
        app.canvas.touch.flush();
    } else {
        app.canvas.touch = Gesture::default();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
