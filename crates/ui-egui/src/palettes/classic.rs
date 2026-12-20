//! Compact controls share the palette's document commands and selection cache.
use super::{Color, Rgb, VARIES};
use crate::{CadApp, toolbars::Bar};
use serde_json::json;

use crate::icons::{self, Icon};
use crate::theme::Tokens;
use egui::{Rect, Sense, Stroke, vec2};

fn choice(label: &str, s: &str) -> String {
    if s == VARIES || (matches!(label, "Linetype" | "Lineweight" | "Plot style") && matches!(s, "ByLayer" | "ByBlock" | "Default" | "ByColor")) {
        crate::i18n::t(s).into()
    } else {
        s.into()
    }
}
fn sample(ui: &mut egui::Ui, d: &cadcraft_doc::Drawing, label: &str, name: &str, width: f32) {
    if !matches!(label, "Linetype" | "Lineweight") || name == VARIES {
        return;
    }
    let (r, _) = ui.allocate_exact_size(vec2(width, 16.), Sense::hover());
    let t = Tokens::get();
    if label == "Linetype" {
        crate::layers::lt_sample(ui.painter(), r, d.linetype(name), t.text);
    } else {
        let mm = name.strip_suffix(" mm").and_then(|n| n.parse::<f32>().ok()).unwrap_or(0.);
        ui.painter().hline(r.x_range(), r.center().y, Stroke::new((mm * 5.).clamp(1., 10.), t.text));
    }
}
fn pick<'a>(
    ui: &mut egui::Ui,
    d: &cadcraft_doc::Drawing,
    label: &str,
    current: &str,
    choices: impl Iterator<Item = &'a str>,
    width: f32,
) -> Option<String> {
    let mut picked = None;
    let preview = width >= 115. && matches!(label, "Linetype" | "Lineweight") && current != VARIES;
    let combo = ui
        .allocate_ui_with_layout(vec2(width, 22.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let mut w = width;
            if preview {
                sample(ui, d, label, current, 38.);
                w -= 42.;
            }
            egui::ComboBox::from_id_salt(label).width(w).truncate().selected_text(choice(label, current)).show_ui(ui, |ui| {
                ui.set_min_width(150.);
                for name in choices {
                    ui.horizontal(|ui| {
                        sample(ui, d, label, name, 48.);
                        if ui.selectable_label(current == name, choice(label, name)).clicked() {
                            picked = Some(name.into());
                            ui.close();
                        }
                    });
                }
            })
        })
        .inner;
    crate::control::record_widget(ui, &combo.response, label, "combobox", None);
    combo.response.on_hover_text(format!("{} · {}", crate::i18n::t(label), choice(label, current)));
    picked
}

fn style_controls(app: &mut CadApp, ui: &mut egui::Ui, width: f32) {
    let Ok(d) = app.session.doc() else { return };
    let mut command = None;
    let mut change = None;
    for (icon, label, manager, variable, cmd) in [
        (Icon::TextStyle, "Text style", "style", "TEXTSTYLE", "style.current"),
        (Icon::DimStyle, "Dimension style", "dimstyle", "DIMSTYLE", "dimstyle.current"),
        (Icon::Table, "Table style", "tablestyle", "CTABLESTYLE", "tablestyle"),
        (Icon::MLeader, "Multileader style", "mleaderstyle", "CMLEADERSTYLE", "mleaderstyle"),
    ] {
        ui.allocate_ui_with_layout(vec2(width, 23.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let mut w = width;
            if width >= 76. {
                if icons::button(ui, icon, 22., label, false).clicked() {
                    command = Some(manager);
                }
                w -= 26.;
            }
            let names: Box<dyn Iterator<Item = &str> + '_> = match variable {
                "TEXTSTYLE" => Box::new(d.text_styles.iter().map(|s| s.name.as_str())),
                "DIMSTYLE" => Box::new(d.dim_styles.iter().map(|s| s.name.as_str())),
                "CTABLESTYLE" => Box::new(d.table_styles.iter().map(|s| s.name.as_str())),
                _ => Box::new(d.mleader_styles.iter().map(|s| s.name.as_str())),
            };
            if let Some(name) = pick(ui, d, label, &d.header.str(variable, "Standard"), names, w) {
                change = Some((cmd, if cmd == manager { json!({"name":name,"current":true}) } else { json!({"name":name}) }));
            }
        });
    }
    if let Some(cmd) = command {
        app.start(cmd);
    } else if let Some((cmd, params)) = change {
        let _ = app.run(cmd, params);
    }
}

fn layer_controls(ui: &mut egui::Ui, d: &cadcraft_doc::Drawing, layer: &str, width: f32) -> (Option<super::LayerEdit>, Option<&'static str>) {
    let mut command = None;
    let mut edit = None;
    ui.allocate_ui_with_layout(vec2(width, 24.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        let manager = width > 153.;
        let extras = width > 270.;
        if manager && icons::button(ui, Icon::LayerProps, 22., "Layer Properties", false).clicked() {
            command = Some("ui.dialog.layers");
        }
        edit = super::layer_combo(ui, d, layer, width - if manager { 26. } else { 0. } - if extras { 78. } else { 0. });
        if extras {
            for (icon, cmd, label) in [
                (Icon::MakeCurrent, "laymcur", "Make Object's Layer Current"),
                (Icon::LayerPrev, "layerp", "Previous Layer"),
                (Icon::LayerMatch, "laymch", "Match Layer"),
            ] {
                if icons::button(ui, icon, 22., label, false).clicked() {
                    command = Some(cmd);
                }
            }
        }
    });
    (edit, command)
}
fn color_control(ui: &mut egui::Ui, color: Option<Color>, resolved: Rgb, width: f32) -> Option<Color> {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.), Sense::click());
    let label = color.map_or_else(|| VARIES.into(), Color::name);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2., if response.hovered() { t.control_hover } else { t.control });
    let swatch = Rect::from_center_size(rect.left_center() + vec2(12., 0.), vec2(13., 13.));
    painter.rect(swatch, 0., egui::Color32::from_rgb(resolved.0, resolved.1, resolved.2), Stroke::new(1., t.border), egui::StrokeKind::Inside);
    painter.with_clip_rect(rect.shrink2(vec2(18., 0.))).text(
        rect.left_center() + vec2(24., 0.),
        egui::Align2::LEFT_CENTER,
        crate::i18n::t(&label),
        crate::theme::body(),
        t.text,
    );
    icons::paint(&painter, Rect::from_center_size(rect.right_center() - vec2(10., 0.), vec2(12., 12.)), Icon::ChevronDown, false);
    icons::describe_control(ui, &response, "Color", None, false);
    let mut picked = None;
    egui::Popup::from_toggle_button_response(&response).width(300.).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        picked = crate::layers::color_palette(ui, response.id, color.unwrap_or(Color::ByLayer), true);
        if picked.is_some() {
            ui.close();
        }
    });
    response.on_hover_text(crate::tl!("Color"));
    picked
}

pub(crate) fn show(app: &mut CadApp, ui: &mut egui::Ui, bar: Bar, vertical: bool) {
    ui.spacing_mut().item_spacing = vec2(4., 4.);
    ui.spacing_mut().combo_width = 32.;
    ui.spacing_mut().interact_size.x = 20.;
    if vertical {
        ui.add_space(4.);
    }
    let n = if vertical || bar == Bar::Layers { 1. } else { 4. };
    let width = (ui.available_width() / n - 4.).max(22.);
    if bar == Bar::Styles {
        style_controls(app, ui, width);
        return;
    }
    let Ok(d) = app.session.doc() else { return };
    let h = &d.header;
    let mut action = None;
    let mut command = None;
    {
        let sel = app.session.selection();
        let memo = (!sel.is_empty()).then(|| super::selection_memo(ui, app, &sel, ()));
        let summary = memo.as_ref().and_then(|m| {
            m.get("classic_properties", || {
                let mut es = sel.iter().filter_map(|id| d.entity(*id));
                let first = &es.next()?.common;
                let mut layer = Some(first.layer.clone());
                let mut color = Some(first.color);
                let mut line = Some(first.linetype.clone());
                let mut weight = Some(first.lineweight);
                for e in es {
                    let c = &e.common;
                    if first.layer != c.layer {
                        layer = None;
                    }
                    if first.color != c.color {
                        color = None;
                    }
                    if first.linetype != c.linetype {
                        line = None;
                    }
                    if first.lineweight != c.lineweight {
                        weight = None;
                    }
                    if layer.is_none() && color.is_none() && line.is_none() && weight.is_none() {
                        break;
                    }
                }
                Some((
                    layer.unwrap_or_else(|| VARIES.into()),
                    color,
                    line.unwrap_or_else(|| VARIES.into()),
                    weight.map_or_else(|| VARIES.into(), |v| v.name()),
                ))
            })
        });
        let (layer, color, line, weight) = summary.unwrap_or_else(|| {
            let color = h
                .get("CECOLOR_RGB")
                .and_then(|v| v.as_i64())
                .map_or_else(|| Color::from_aci(h.i64("CECOLOR", 256) as i16), |n| Color::True(Rgb::from_u32(n as u32)));
            (h.str("CLAYER", "0"), Some(color), h.str("CELTYPE", "ByLayer"), cadcraft_doc::Lineweight::from_dxf(h.i64("CELWEIGHT", -1) as i16).name())
        });
        let mut set = |field: &str, value: serde_json::Value, cmd: &'static str, key: &str| {
            action = Some(if let Some(memo) = &memo {
                ("properties.set", json!({"handles":&*memo.ids(),field:value}))
            } else {
                (cmd, json!({key:value}))
            });
        };
        if bar == Bar::Layers {
            let (edit, cmd) = layer_controls(ui, d, &layer, width);
            command = cmd;
            match edit {
                Some(super::LayerEdit::Select(name)) => set("layer", json!(name), "layer.current", "name"),
                // Confirming a keyboard preview must not move preselected objects on an outside click.
                Some(super::LayerEdit::Current(name)) => action = Some(("layer.current", json!({"name":name}))),
                Some(super::LayerEdit::Set(params)) => action = Some(("layer.set", params)),
                None => (),
            }
        } else {
            let current = color.unwrap_or(Color::ByLayer);
            let resolved = current.resolve(d.layer(&layer).map_or(Color::WHITE, |l| l.color), Color::WHITE);
            if let Some(c) = color_control(ui, color, resolved, width) {
                set("color", json!(c.name()), "color", "color");
            }
            let lines = ["ByLayer", "ByBlock"]
                .into_iter()
                .chain(d.linetypes.iter().map(|l| l.name.as_str()).filter(|l| !matches!(*l, "ByLayer" | "ByBlock")));
            if let Some(name) = pick(ui, d, "Linetype", &line, lines, width) {
                set("linetype", json!(name), "linetype", "current");
            }
            let weights = cadcraft_doc::Lineweight::STANDARD.map(|n| format!("{:.2} mm", f64::from(n) / 100.));
            if let Some(name) =
                pick(ui, d, "Lineweight", &weight, ["ByLayer", "ByBlock", "Default"].into_iter().chain(weights.iter().map(String::as_str)), width)
            {
                let value = name.strip_suffix(" mm").and_then(|s| s.parse::<f64>().ok()).map_or_else(|| json!(name), |v| json!(v));
                set("lineweight", value, "lweight", "lineweight");
            }
            let space = app.session.layout_space();
            let table_name = space
                .layout()
                .and_then(|n| d.layout(n).map(|l| l.page.plot_style_table.as_str()))
                .or_else(|| d.model_page.as_ref().map(|m| m.plot_style_table.as_str()))
                .unwrap_or_default();
            if let Some(table) = cadcraft_doc::plot_style_table(d, table_name).filter(|t| !t.is_color_dependent()) {
                let current = memo.as_ref().map_or_else(
                    || h.str("CPLOTSTYLE", "ByLayer"),
                    |m| {
                        m.get("classic_plot_style", || {
                            let mut values = sel.iter().filter_map(|id| d.entity(*id)).map(|e| e.common.plot_style.clone());
                            let first = values.next().unwrap_or_default();
                            if values.all(|s| s == first) { first } else { VARIES.into() }
                        })
                    },
                );
                let names = ["ByLayer", "ByBlock"].into_iter().chain(table.styles.iter().map(|s| s.name.as_str()));
                if let Some(name) = pick(ui, d, "Plot style", &current, names, width) {
                    action = Some(("plotstyle", json!({"name":name})));
                }
            } else {
                ui.add_enabled_ui(false, |ui| {
                    pick(ui, d, "Plot style", "ByColor", std::iter::empty(), width);
                });
            }
        }
    }
    if let Some(cmd) = command {
        if cmd == "laymcur" && !app.session.selection().is_empty() {
            let _ = app.run(cmd, json!({}));
        } else {
            app.start(cmd);
        }
    } else if let Some((cmd, params)) = action {
        let _ = app.run(cmd, params);
    }
}
