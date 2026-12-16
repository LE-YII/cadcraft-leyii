//! The command line owns the bottom row above the status bar, or floats inside the drawing.
use super::{LINE_H, MAX_LINES};
use crate::{CadApp, icons, theme::Tokens};
use egui::{CursorIcon, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

pub(super) const BAR: f32 = 24.;
const RAIL: f32 = 25.;
const PAD: f32 = 8.;

#[derive(Default)]
pub(super) struct Placement {
    room: Option<Rect>,
    dock: Option<Rect>,
    drawing: Option<Rect>,
    grab: Option<egui::Vec2>,
}

fn dock_rect(room: Rect, lines: usize) -> Rect {
    let available = ((room.height() - 180. - BAR - PAD).max(0.) / LINE_H) as usize;
    let height = BAR + PAD + lines.min(MAX_LINES).min(available) as f32 * LINE_H;
    Rect::from_min_max(pos2(room.left(), room.bottom() - height), room.max)
}

/// Reserve before laying out the drawing, then paint after it so F2 and completions can extend above the panel.
pub(crate) fn reserve(app: &mut CadApp, ui: &mut Ui, has_doc: bool) {
    let layout = &mut app.cmd.placement;
    if !has_doc || !app.ui.show_command_line {
        *layout = Placement::default();
        app.cmd.resize_from = None;
        return;
    }
    let room = ui.available_rect_before_wrap();
    layout.room = Some(room);
    layout.dock = app.ui.command_line_docked.then(|| {
        let height = dock_rect(room, app.ui.history_lines).height();
        egui::Panel::bottom("cc_command_line")
            .exact_size(height)
            .resizable(false)
            .frame(egui::Frame::NONE.fill(Tokens::get().chrome))
            .show(ui, |ui| ui.max_rect())
            .inner
    });
}

pub(crate) fn show_docked(app: &mut CadApp, ui: &mut Ui) {
    let (Some(room), Some(dock)) = (app.cmd.placement.room, app.cmd.placement.dock) else { return };
    if !app.ui.show_command_line {
        return;
    }
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("command_dock").max_rect(room));
    child.shrink_clip_rect(room);
    let bar = Rect::from_min_max(pos2(dock.left() + RAIL, dock.bottom() - BAR), dock.max);
    let t = Tokens::get();
    child.painter().rect_filled(dock, 0., t.chrome);
    child.painter().hline(dock.x_range(), dock.top(), Stroke::new(1., t.cmd_border));
    super::draw_bar(app, &mut child, room, bar);
}

// The floating travel rectangle is for the bar's top left, leaving its history room to grow upwards.
fn travel(canvas: Rect, lines: usize) -> (Rect, f32) {
    let w = (canvas.width() * 0.48).clamp(360., 760.).min((canvas.width() - 8.).max(0.));
    let max = pos2(canvas.right() - w - 4., canvas.bottom() - BAR - 4.);
    let min = pos2(canvas.left() + 4., canvas.top() + PAD + LINE_H * lines.min(MAX_LINES) as f32);
    (Rect::from_min_max(min.min(max), max), w)
}

pub fn show(app: &mut CadApp, ui: &mut Ui, canvas: Rect) {
    app.cmd.placement.drawing = Some(canvas);
    if app.cmd.placement.dock.is_some() {
        return;
    }
    let (travel, width) = travel(canvas, app.ui.history_lines);
    let origin = match app.ui.command_line_position {
        Some([x, y]) => travel.lerp_inside(vec2(x.clamp(0., 1.), y.clamp(0., 1.))),
        None => pos2(canvas.center().x - width / 2., canvas.bottom() - BAR - 10.),
    };
    super::draw_bar(app, ui, canvas, Rect::from_min_size(origin, vec2(width, BAR)));
}

pub(super) fn dock(app: &CadApp) -> Option<Rect> {
    app.cmd.placement.dock
}

/// A drag only commits on release. The outline spans the whole window for a bottom drop.
pub(super) fn move_bar(app: &mut CadApp, ui: &mut Ui, bar: Rect, resp: &egui::Response, origin: Option<Pos2>) {
    let layout = &mut app.cmd.placement;
    let (Some(room), Some(drawing)) = (layout.room, layout.drawing) else { return };
    let canvas = Rect::from_min_max(drawing.min, pos2(drawing.right(), drawing.bottom() + layout.dock.map_or(0., |r| r.height())));
    let (travel, width) = travel(canvas, app.ui.history_lines);
    if let Some(start) = origin {
        let mut offset = start - bar.min;
        if offset.y < 0. {
            offset.y = BAR / 2.;
        }
        let x = if offset.x < 30. { offset.x.max(0.) } else { width * offset.x / bar.width().max(1.) };
        layout.grab = Some(vec2(x, offset.y));
    }
    let Some(grab) = layout.grab else { return };
    let released = resp.drag_stopped_by(egui::PointerButton::Primary);
    if !released && !resp.dragged() {
        return;
    }
    if released {
        layout.grab = None;
    }
    let Some(pointer) = resp.interact_pointer_pos() else { return };
    let target = dock_rect(room, app.ui.history_lines);
    let proposed = pointer - grab;
    let snap = !ui.input(|i| i.modifiers.ctrl)
        && match layout.dock {
            Some(dock) => pointer.y >= dock.top() - 6.,
            None => pointer.y >= drawing.bottom() - 18. || proposed.y + BAR >= drawing.bottom() - 6.,
        };
    let at = travel.clamp(proposed);
    if released {
        if !snap {
            let relative = at - travel.min;
            app.ui.command_line_position = Some([relative.x / travel.width().max(1.), relative.y / travel.height().max(1.)]);
        }
        let _ = app.run(if snap { "ui.cmdline.dock" } else { "ui.cmdline.float" }, serde_json::json!({}));
        ui.ctx().request_repaint();
    } else {
        let marker = if snap { target } else { Rect::from_min_size(at, vec2(width, BAR)) };
        let color = Tokens::get().accent;
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, resp.id.with("drop")));
        p.rect_filled(marker, 2., color.gamma_multiply(0.16));
        p.rect_stroke(marker, 2., Stroke::new(2., color), egui::StrokeKind::Inside);
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
}

/// A small handle stays visible even with zero history lines. The rest of the input row can also be dragged.
pub(super) fn controls(app: &mut CadApp, ui: &mut Ui, bar: Rect) {
    let panel = dock(app);
    let t = Tokens::get();
    let handle = if let Some(r) = panel {
        Rect::from_min_size(r.min + vec2(0., 4.), vec2(RAIL, 16.))
    } else {
        Rect::from_min_size(bar.min + vec2(0., 3.), vec2(16., 18.))
    };
    let grip = ui.interact(handle, ui.scope_id().with("move-command-line"), Sense::click_and_drag());
    icons::describe_control(ui, &grip, "Move Command Line", None, false);
    if grip.double_clicked() {
        let _ = app.run(if panel.is_some() { "ui.cmdline.float" } else { "ui.cmdline.dock" }, serde_json::json!({}));
        ui.ctx().request_repaint();
    }
    let c = if grip.hovered() { t.text } else { t.text_dim };
    for x in [-2., 2.] {
        for y in [-4., 0., 4.] {
            ui.painter().circle_filled(handle.center() + vec2(x, y), 1., c);
        }
    }
    move_bar(app, ui, bar, &grip, grip.drag_started_by(egui::PointerButton::Primary).then(|| ui.input(|i| i.pointer.press_origin())).flatten());
    grip.on_hover_cursor(CursorIcon::Grab).on_hover_text(crate::tl!("Move Command Line"));
    let Some(panel) = panel else { return };
    let mut rail = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(pos2(panel.left() + 2., handle.bottom()), pos2(bar.left(), panel.bottom())))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    rail.spacing_mut().item_spacing.y = 0.;
    if panel.height() >= 41. && icons::button(&mut rail, icons::Icon::Close, 20., "Close Command Line", false).clicked() {
        let _ = app.run("ui.toggle.cmdline", serde_json::json!({"on":false}));
    }
    if panel.height() >= 61. {
        let options = icons::button(&mut rail, icons::Icon::Gear, 20., "Command Line Options", false);
        let mut clicked = None;
        egui::Popup::from_toggle_button_response(&options)
            .show(|ui| crate::context_menu::groups_ui(ui, &crate::shortcut_menus::command_line_entries(app), &mut clicked));
        if let Some(id) = clicked {
            crate::shortcut_menus::choose(app, ui.ctx(), &id);
        }
    }
}
