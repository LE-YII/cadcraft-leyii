//! Dock bands outside the document split tree. Only the logical rows persist. Drag
//! hit testing uses this pass's actual rectangles, including hidden menus and tabs.
use crate::{CadApp, UiState, docking::Panel, theme::Tokens};
use egui::{Pos2, Rect, pos2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Bar {
    Quick,
    ToolSets,
    Layers,
    Styles,
    Properties,
}
use Bar::*;
impl Bar {
    fn label(self) -> &'static str {
        match self {
            Quick => "Move quick toolbar",
            ToolSets => "Move Tool Sets",
            Layers => "Move layer toolbar",
            Styles => "Move style toolbar",
            Properties => "Move property toolbar",
        }
    }
    fn visible(self, ui: &UiState) -> bool {
        match self {
            Quick => ui.show_toolbar,
            ToolSets => ui.show_toolsets,
            Layers => ui.toolbars.layers,
            Styles => ui.toolbars.styles,
            Properties => ui.toolbars.properties,
        }
    }
    fn width(self) -> f32 {
        match self {
            Quick => 980.,
            ToolSets => 840.,
            Layers => 466.,
            Styles => 680.,
            Properties => 710.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Edge {
    AboveMenu,
    BelowMenu,
    BelowTabs,
    Left,
    Right,
    Bottom,
    Floating,
}
use Edge::*;
impl Edge {
    fn vertical(self) -> bool {
        matches!(self, Left | Right)
    }
    fn label(self) -> &'static str {
        match self {
            AboveMenu => "Above menu bar",
            BelowMenu => "Below menu bar",
            BelowTabs => "Dock Below Drawing Tabs",
            Left => "Dock left",
            Right => "Dock right",
            Bottom => "Dock bottom",
            Floating => "Float toolbar",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Row {
    edge: Edge,
    bars: Vec<Bar>,
    #[serde(default)]
    position: [f32; 2],
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    rows: Vec<Row>,
    pub(crate) layers: bool,
    pub(crate) styles: bool,
    pub(crate) properties: bool,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            rows: vec![
                Row { edge: AboveMenu, bars: vec![Quick], position: [0.; 2] },
                Row { edge: BelowMenu, bars: vec![Layers, Styles], position: [0.; 2] },
                Row { edge: BelowMenu, bars: vec![Properties], position: [0.; 2] },
            ],
            layers: false,
            styles: false,
            properties: false,
        }
    }
}
impl Layout {
    /// Single classic row for new desktop workspaces. Keep Quick docked if re-enabled.
    pub fn classic() -> Self {
        Self {
            rows: vec![
                Row { edge: AboveMenu, bars: vec![Quick], position: [0.; 2] },
                Row { edge: BelowMenu, bars: vec![Layers, Styles, Properties], position: [0.; 2] },
            ],
            layers: true,
            styles: true,
            properties: true,
        }
    }

    /// Migrate only the old, unused factory row on desktop startup. After the
    /// first save, even a hidden user-created single row stays as arranged.
    pub fn upgrade_factory_row(&mut self) {
        if !self.layers
            && !self.styles
            && !self.properties
            && self.rows.len() == 2
            && self.rows[0].edge == AboveMenu
            && self.rows[0].bars == [Quick]
            && self.rows[1].edge == BelowMenu
            && self.rows[1].bars == [Layers, Styles, Properties]
        {
            *self = Self::default();
        }
    }
    pub(crate) fn checked(&self, id: &str) -> Option<bool> {
        match id {
            "ui.toggle.layerbar" => Some(self.layers),
            "ui.toggle.stylebar" => Some(self.styles),
            "ui.toggle.propertybar" => Some(self.properties),
            _ => None,
        }
    }
    pub(crate) fn has_toolsets(&self) -> bool {
        self.rows.iter().any(|r| r.bars.contains(&ToolSets))
    }
    pub(crate) fn remove_toolsets(&mut self) {
        self.remove(ToolSets);
        self.rows.retain(|r| !r.bars.is_empty());
    }
    fn remove(&mut self, bar: Bar) {
        for r in &mut self.rows {
            r.bars.retain(|b| *b != bar);
        }
    }
    fn valid(&self) -> bool {
        let mut seen = Vec::new();
        self.rows.iter().all(|r| {
            !r.bars.is_empty()
                && (r.edge != Floating || r.bars.len() == 1)
                && r.bars.iter().all(|b| {
                    if seen.contains(b) {
                        return false;
                    }
                    seen.push(*b);
                    true
                })
        }) && [Quick, Layers, Styles, Properties].iter().all(|b| seen.contains(b))
    }
}

#[derive(Clone, Copy)]
enum Destination {
    New(Edge, usize),
    Insert(usize, Bar, bool),
    Float(Pos2),
}
#[derive(Clone, Copy)]
struct Target {
    zone: Rect,
    mark: Rect,
    dest: Destination,
}
#[derive(Default)]
pub(crate) struct Frame {
    targets: Vec<Target>,
    drag: Option<(Bar, Pos2, bool, bool)>, // bar, position in the root viewport, released, native gesture
    pending: Option<(Bar, Destination)>,
}
fn band(r: Rect, y: f32) -> Rect {
    Rect::from_center_size(pos2(r.center().x, y), vec2(r.width(), 4.))
}
fn column(r: Rect, x: f32) -> Rect {
    Rect::from_center_size(pos2(x, r.center().y), vec2(4., r.height()))
}
fn anchor(app: &mut CadApp, ui: &egui::Ui, edge: Edge) {
    let r = ui.available_rect_before_wrap();
    let mark = match edge {
        Left => column(r, r.left() + 2.),
        Right => column(r, r.right() - 2.),
        Bottom => band(r, r.bottom() - 2.),
        _ => band(r, r.top() + 2.),
    };
    let zone = mark.expand(if edge.vertical() { 21. } else { 13. });
    app.bar_frame.targets.push(Target { zone, mark, dest: Destination::New(edge, app.ui.toolbars.rows.len()) });
}
pub(crate) fn begin(app: &mut CadApp, ui: &mut egui::Ui) {
    app.bar_frame = Frame::default();
    if !app.ui.toolbars.valid() {
        app.ui.toolbars = Layout::default();
    }
    anchor(app, ui, AboveMenu);
    draw_edge(app, ui, AboveMenu);
}
pub(crate) fn below_menu(app: &mut CadApp, ui: &mut egui::Ui) {
    anchor(app, ui, BelowMenu);
    draw_edge(app, ui, BelowMenu);
}
pub(crate) fn around_document(app: &mut CadApp, ui: &mut egui::Ui) {
    for edge in [BelowTabs, Bottom, Left, Right] {
        anchor(app, ui, edge);
        draw_edge(app, ui, edge);
    }
}
fn draw_edge(app: &mut CadApp, ui: &mut egui::Ui, edge: Edge) {
    let has_doc = !app.session.docs.is_empty() && !app.ui.start_tab;
    for (index, row) in app.ui.toolbars.rows.clone().into_iter().enumerate().filter(|(_, r)| r.edge == edge) {
        let bars: Vec<_> = row.bars.into_iter().filter(|b| b.visible(&app.ui) && (has_doc || *b == Quick)).collect();
        if bars.is_empty() {
            continue;
        }
        let id = ("cc_band", edge, index);
        let bounds = ui.available_rect_before_wrap();
        let vertical = edge.vertical();
        let mut room = if vertical { bounds.height() } else { bounds.width() };
        let mut sizes = Vec::new();
        let mut thickness = if bars.contains(&Quick) { 34.0_f32 } else { 28.0_f32 };
        let mut flexible = bars.iter().filter(|b| matches!(b, Quick | ToolSets)).count();
        let fixed: f32 = bars
            .iter()
            .filter(|b| !matches!(b, Quick | ToolSets))
            .map(|b| {
                if vertical {
                    match b {
                        Layers => 42.,
                        Styles => 120.,
                        _ => 120.,
                    }
                } else {
                    b.width()
                }
            })
            .sum();
        let scale = ((room - 100. * flexible as f32) / fixed.max(1.)).clamp(0.35, 1.);
        let mut free = (room - fixed * scale).max(0.);
        for (i, &bar) in bars.iter().enumerate() {
            let length = if matches!(bar, Quick | ToolSets) {
                let n = free / flexible as f32;
                flexible -= 1;
                free -= n;
                n
            } else if vertical {
                scale
                    * match bar {
                        Layers => 42.,
                        Styles => 120.,
                        _ => 120.,
                    }
            } else {
                bar.width() * scale
            };
            let length = length.max(0.).min(room.max(0.));
            room -= length;
            if vertical {
                thickness = thickness.max(match bar {
                    Quick => 46.,
                    ToolSets => 226.,
                    _ => 210.,
                });
            } else if bar == ToolSets {
                thickness = crate::palettes::toolsets_preferred_height(app, length).min((bounds.height() * 0.36).max(60.));
            }
            sizes.push((bar, length, i));
        }
        let panel = match edge {
            Left => egui::Panel::left(id),
            Right => egui::Panel::right(id),
            Bottom => egui::Panel::bottom(id),
            _ => egui::Panel::top(id),
        };
        panel.frame(egui::Frame::NONE.fill(Tokens::get().chrome)).resizable(false).exact_size(thickness).show(ui, |ui| {
            let r = ui.max_rect();
            let mut offset = 0.;
            for (bar, len, i) in sizes {
                let rect = if vertical {
                    Rect::from_min_size(r.min + vec2(0., offset), vec2(r.width(), len))
                } else {
                    Rect::from_min_size(r.min + vec2(offset, 0.), vec2(len, r.height()))
                };
                offset += len;
                let last = i + 1 == bars.len();
                for after in [false, true] {
                    let mut zone = rect;
                    let mark = if vertical {
                        if after {
                            zone.min.y = rect.center().y;
                            if last {
                                zone.max.y = r.bottom();
                            }
                        } else {
                            zone.max.y = rect.center().y;
                        }
                        band(rect, if after { rect.bottom() } else { rect.top() })
                    } else {
                        if after {
                            zone.min.x = rect.center().x;
                            if last {
                                zone.max.x = r.right();
                            }
                        } else {
                            zone.max.x = rect.center().x;
                        }
                        column(rect, if after { rect.right() } else { rect.left() })
                    };
                    app.bar_frame.targets.push(Target { zone, mark, dest: Destination::Insert(index, bar, after) });
                }
                if rect.is_positive() {
                    draw_bar(app, ui, bar, rect, vertical);
                }
            }
            for after in [false, true] {
                let mark =
                    if vertical { column(r, if after { r.right() } else { r.left() }) } else { band(r, if after { r.bottom() } else { r.top() }) };
                let reverse = matches!(edge, Right | Bottom);
                app.bar_frame.targets.push(Target {
                    zone: mark.expand(4.),
                    mark,
                    dest: Destination::New(edge, index + usize::from(after != reverse)),
                });
            }
        });
    }
}
fn draw_bar(app: &mut CadApp, ui: &mut egui::Ui, bar: Bar, rect: Rect, vertical: bool) {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(bar).max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    child.shrink_clip_rect(rect);
    if bar == ToolSets {
        crate::palettes::toolsets(app, &mut child);
        return;
    }
    grip(app, &mut child, bar, rect);
    let mut body = rect;
    body.min.x += 12.;
    if body.width() < 20. {
        return;
    }
    let layout = if vertical { egui::Layout::top_down(egui::Align::Min) } else { egui::Layout::left_to_right(egui::Align::Center) };
    let mut content = child.new_child(egui::UiBuilder::new().max_rect(body).layout(layout));
    content.shrink_clip_rect(body);
    if bar == Quick {
        crate::chrome::quick_tools(app, &mut content, body, vertical);
    } else {
        crate::palettes::classic::show(app, &mut content, bar, vertical);
    }
}
fn root_pos(ctx: &egui::Context, viewport: egui::ViewportId, p: Pos2) -> Pos2 {
    let origin = |v| ctx.input_for(v, |i| i.viewport().inner_rect.map_or(Pos2::ZERO, |r| r.min));
    if viewport == egui::ViewportId::ROOT { p } else { p + (origin(viewport) - origin(egui::ViewportId::ROOT)) }
}
pub(crate) fn grip(app: &mut CadApp, ui: &mut egui::Ui, bar: Bar, rect: Rect) {
    let t = Tokens::get();
    let grip = Rect::from_min_size(rect.min, vec2(12., rect.height().min(54.)));
    let response = ui.interact(grip, ui.scope_id().with(("bar-grip", bar)), egui::Sense::CLICK | egui::Sense::DRAG);
    crate::icons::describe_control(ui, &response, bar.label(), None, false);
    let hot = response.hovered() || response.dragged();
    if hot {
        ui.painter().rect_filled(grip, 2., t.control_hover);
    }
    for y in [-7.5, -2.5, 2.5, 7.5] {
        for x in [-2., 2.] {
            ui.painter().circle_filled(grip.center() + vec2(x, y), 1., if hot { t.text } else { t.text_dim });
        }
    }
    if (response.dragged() || response.drag_stopped())
        && let Some(p) = response.interact_pointer_pos()
    {
        app.bar_frame.drag = Some((bar, root_pos(ui.ctx(), ui.ctx().viewport_id(), p), response.drag_stopped(), false));
    }
    response.context_menu(|ui| {
        for edge in [AboveMenu, BelowMenu, BelowTabs, Left, Right, Bottom, Floating] {
            if ui.button(crate::i18n::t(edge.label())).clicked() {
                let dest = if edge == Floating { Destination::Float(pos2(110., 130.)) } else { Destination::New(edge, app.ui.toolbars.rows.len()) };
                app.bar_frame.pending = Some((bar, dest));
                ui.close();
            }
        }
        ui.separator();
        for (item, label, cmd) in [
            (Quick, "Tool Bar", "ui.toggle.toolbar"),
            (ToolSets, "Tool Sets", "ui.toggle.toolsets"),
            (Layers, "Layer toolbar", "ui.toggle.layerbar"),
            (Styles, "Style toolbar", "ui.toggle.stylebar"),
            (Properties, "Property toolbar", "ui.toggle.propertybar"),
        ] {
            let mut shown = item.visible(&app.ui);
            if ui.checkbox(&mut shown, crate::i18n::t(label)).changed() {
                let _ = app.run(cmd, json!({"on":shown}));
                ui.close();
            }
        }
        if ui.button(crate::tl!("Reset Panel Layout")).clicked() {
            let _ = app.run("ui.dock.reset", json!({}));
            ui.close();
        }
    });
    response.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(crate::i18n::t(bar.label()));
}

// A Tool Sets tab or window grip can also cross the split tree boundary. Inside
// the document keep the framework's own grouping, tabbing and floating gestures.
pub(crate) fn native_sources(app: &mut CadApp, ctx: &egui::Context, sources: &[craft_ui::docking::DockSource<Panel>]) {
    use craft_ui::docking::SourceKind;
    if app.bar_frame.drag.is_some() {
        return;
    }
    // Egui clears press_origin on the release frame. Remember the source
    // viewport, even if its window moves or the dock hides the dragged tab.
    let key = egui::Id::unique("native-toolsets-gesture");
    let mut gesture = ctx.data(|d| d.get_temp::<(egui::ViewportId, Pos2)>(key));
    for source in sources {
        match source.kind {
            SourceKind::Tab(Panel::ToolSets) => (),
            SourceKind::GroupBar(Panel::ToolSets) | SourceKind::WindowGrip(Panel::ToolSets)
                if !app.ui.docking.layout().floating.iter().any(|w| w.contains(&Panel::ToolSets) && w.panels().count() > 1) =>
            {
                ()
            }
            _ => continue,
        }
        if let Some(p) =
            ctx.input_for(source.viewport, |i| i.pointer.press_origin().filter(|p| i.pointer.primary_pressed() && source.rect.contains(*p)))
        {
            let origin = root_pos(ctx, source.viewport, p);
            gesture = Some((source.viewport, origin));
            ctx.data_mut(|d| d.insert_temp(key, (source.viewport, origin)));
            break;
        }
    }
    if let Some((viewport, origin)) = gesture {
        let (down, up, p) = ctx.input_for(viewport, |i| (i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.interact_pos()));
        if !down {
            ctx.data_mut(|d| d.remove::<(egui::ViewportId, Pos2)>(key));
        }
        if (down || up)
            && let Some(p) = p
        {
            let pos = root_pos(ctx, viewport, p);
            if pos.distance(origin) > 6. {
                app.bar_frame.drag = Some((ToolSets, pos, up, true));
            }
        }
    }
}
fn float_rect(bar: Bar, p: Pos2, bounds: Rect) -> Rect {
    let size = vec2(bar.width().min(bounds.width()), if bar == ToolSets { 230_f32.min(bounds.height()) } else { 34. });
    let origin = (p - vec2(6., 17.)).min(bounds.max - size).max(bounds.min);
    Rect::from_min_size(origin, size)
}
pub(crate) fn finish(app: &mut CadApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx();
    let bounds = ctx.content_rect();
    for row in app.ui.toolbars.rows.clone().into_iter().filter(|row| row.edge == Floating) {
        let Some(&bar) = row.bars.first() else { continue };
        if !bar.visible(&app.ui) || (bar != Quick && (app.session.docs.is_empty() || app.ui.start_tab)) {
            continue;
        }
        let rect = float_rect(bar, Pos2::from(row.position) + vec2(6., 17.), bounds);
        egui::Area::new(egui::Id::unique(("floating-toolbar", bar))).movable(false).fixed_pos(rect.min).default_size(rect.size()).show(ctx, |ui| {
            ui.set_min_size(rect.size());
            let rect = Rect::from_min_size(ui.max_rect().min, rect.size());
            let t = Tokens::get();
            ui.painter().rect(rect, 3., t.chrome, egui::Stroke::new(1., t.border), egui::StrokeKind::Inside);
            draw_bar(app, ui, bar, rect, false);
        });
    }
    if let Some((bar, p, released, native)) = app.bar_frame.drag {
        let (escape, force_float) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.modifiers.ctrl));
        let cancel_id = egui::Id::unique("cancel-toolbar-drag");
        if escape {
            ctx.data_mut(|d| d.insert_temp(cancel_id, true));
        }
        if ctx.data(|d| d.get_temp::<bool>(cancel_id).unwrap_or(false)) {
            return;
        }
        let target = app.bar_frame.targets.iter().rev().find(|t| !force_float && t.zone.contains(p));
        if native && target.is_none() {
            return;
        }
        let (mark, dest) = target.map_or_else(
            || {
                let r = float_rect(bar, p, bounds);
                (r, Destination::Float(r.min))
            },
            |t| (t.mark, t.dest),
        );
        if released {
            app.bar_frame.pending = Some((bar, dest));
        } else {
            let t = Tokens::get();
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("toolbar-preview")));
            painter.rect(mark, 1., t.accent.gamma_multiply(0.26), egui::Stroke::new(2., t.accent), egui::StrokeKind::Inside);
            let name = match dest {
                Destination::New(edge, _) => edge.label(),
                Destination::Insert(_, _, _) => "Insert in this row",
                Destination::Float(_) => Floating.label(),
            };
            let text = painter.layout_no_wrap(crate::i18n::t(name).into(), crate::theme::body(), t.text);
            let size = text.size() + vec2(16., 10.);
            let origin = (p + vec2(12., 18.)).min(bounds.max - size).max(bounds.min);
            painter.rect_filled(Rect::from_min_size(origin, size), 3., t.panel);
            painter.galley(origin + vec2(8., 5.), text, t.text);
        }
    } else {
        ctx.data_mut(|d| d.remove::<bool>(egui::Id::unique("cancel-toolbar-drag")));
    }
    if let Some((bar, dest)) = app.bar_frame.pending.take() {
        if let Err(e) = place(app, bar, dest) {
            app.set_status(e);
        }
        ctx.request_repaint();
    }
}
fn place(app: &mut CadApp, bar: Bar, dest: Destination) -> Result<(), String> {
    if bar == ToolSets {
        match dest {
            Destination::Float(p) => {
                crate::docking::command(app, false, &json!({"operation":"float","panel":"toolSets","rect":[p.x,p.y,ToolSets.width(),230]}))?;
                return Ok(());
            }
            Destination::New(edge @ (Left | Right), _) => {
                crate::docking::arrange_toolsets(app, if edge == Left { "ui.toolsets.left" } else { "ui.toolsets.right" })?;
                return Ok(());
            }
            _ => (),
        }
    }
    let mut layout = app.ui.toolbars.clone();
    layout.remove(bar);
    match dest {
        Destination::New(edge, index) => layout.rows.insert(index.min(layout.rows.len()), Row { edge, bars: vec![bar], position: [0.; 2] }),
        Destination::Insert(i, anchor, after) => {
            let Some(row) = layout.rows.get_mut(i) else { return Ok(()) };
            let Some(j) = row.bars.iter().position(|b| *b == anchor) else { return Ok(()) };
            row.bars.insert(j + usize::from(after), bar);
        }
        Destination::Float(p) => layout.rows.push(Row { edge: Floating, bars: vec![bar], position: [p.x, p.y] }),
    }
    layout.rows.retain(|r| !r.bars.is_empty());
    if bar == ToolSets {
        let mut workspace = app.ui.docking.clone();
        if workspace.layout().contains(&Panel::ToolSets) {
            workspace.set_visible(Panel::ToolSets, false, None, false, crate::docking::permissions).map_err(|e| e.to_string())?;
        }
        crate::docking::validate(&workspace)?;
        app.ui.docking = workspace;
        app.ui.show_toolsets = true;
    }
    app.ui.toolbars = layout;
    Ok(())
}
