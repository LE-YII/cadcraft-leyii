//! Width-driven category groups with common commands and complete dropdown menus.

use super::{DRAFTING, Tool, command_availability};
use crate::{
    CadApp,
    icons::{self, Icon},
    theme::Tokens,
};
use egui::{Rect, Sense, pos2, vec2};

const TOOL_SIZE: f32 = 32.0;
const TOOL_GAP: f32 = 2.0;
/// A group is its icon row, the category caption and the separator under it.
const GROUP_HEIGHT: f32 = 54.0;
/// Category captions sit under the icon row; they are smaller than body text so the
/// toolbar reads as one compact band.
const CATEGORY_FONT: f32 = 10.5;
const CATEGORY_ROW: f32 = 16.0;

fn category_font() -> egui::FontId {
    egui::FontId::proportional(CATEGORY_FONT)
}

fn common_tools(large: &[Tool], small: &[Tool]) -> Vec<Tool> {
    large.iter().chain(small).take(4).copied().collect()
}

/// Initial height of the headerless 2D toolbar; room for the grip and layout controls
/// is excluded from the same wrapping calculation used by its body.
pub(super) fn preferred_height(app: &CadApp, width: f32) -> f32 {
    let available = (width - 64.0).max(144.0);
    let groups = DRAFTING;
    let mut rows = 1;
    let mut used = 0.0;
    for &(name, large, small) in groups {
        let common = common_tools(large, small);
        let count = common.iter().filter(|(_, cmd, _)| !app.ui.hidden_tools.iter().any(|hidden| hidden == cmd)).count();
        let label_width: f32 = crate::i18n::t(name).chars().map(|ch| if ch.is_ascii() { 6.0 } else { 11.5 }).sum();
        let width = group_width(count, label_width).min(available);
        if used > 0.0 && used + 6.0 + width > available {
            rows += 1;
            used = 0.0;
        }
        used += if used > 0.0 { width + 6.0 } else { width };
    }
    6.0 + rows as f32 * GROUP_HEIGHT + (rows - 1) as f32 * 4.0
}

fn group_width(count: usize, label_width: f32) -> f32 {
    (count as f32 * (TOOL_SIZE + TOOL_GAP) + 8.0).max(label_width + 48.0).max(80.0)
}

fn menu_item(app: &CadApp, ui: &mut egui::Ui, tool: Tool) -> egui::Response {
    let (icon, command, label) = tool;
    let available = command_availability(app, command);
    let response = ui
        .add_enabled_ui(available.is_ok(), |ui| {
            let t = Tokens::get();
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().max(210.0), 28.0), Sense::click());
            if response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect, 2.0, t.control_hover);
            }
            icons::paint(ui.painter(), Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(22.0, 22.0)), icon, !ui.is_enabled());
            ui.painter().text(
                pos2(rect.left() + 34.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                crate::i18n::t(label),
                crate::theme::body(),
                if ui.is_enabled() { t.text } else { t.text_dim },
            );
            icons::describe_control(ui, &response, label, None, false);
            response.on_hover_text(command)
        })
        .inner;
    if let Err(reason) = available { response.on_disabled_hover_text(crate::i18n::t(&reason)) } else { response }
}

pub(super) fn show(app: &mut CadApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let mut clicked = None;
    egui::Frame::NONE.fill(t.panel).show(ui, |ui| {
        // Old workspaces may still select Modeling. This surface is intentionally 2D-only.
        app.ui.toolset_tab = "Drafting".into();
        let rect = ui.max_rect();
        let grip = Rect::from_min_size(rect.min + vec2(1.0, 5.0), vec2(8.0, GROUP_HEIGHT - 8.0));
        let drag = ui.interact(grip, ui.scope_id().with("toolsets-drag"), Sense::drag());
        for row in 0..4 {
            for column in 0..2 {
                ui.painter().circle_filled(grip.left_top() + vec2(2.0 + column as f32 * 3.0, 9.0 + row as f32 * 5.0), 0.8, t.text_dim);
            }
        }
        icons::describe_control(ui, &drag, "Move Tool Sets", None, false);
        if drag.drag_stopped()
            && let Some(pos) = drag.interact_pointer_pos()
        {
            let bounds = ui.ctx().content_rect();
            clicked = Some(if pos.y < bounds.top() + 120.0 {
                "ui.toolsets.top"
            } else if pos.x < bounds.left() + 100.0 {
                "ui.toolsets.left"
            } else {
                "ui.toolsets.float"
            });
        }
        drag.on_hover_text(crate::tl!("Move Tool Sets"));
        let controls = Rect::from_min_size(pos2(rect.right() - 42.0, rect.top() + 2.0), vec2(42.0, 20.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(controls), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let options = icons::button(ui, Icon::Gear, 20.0, "Tool Sets layout", false);
                egui::Popup::from_toggle_button_response(&options).show(|ui| {
                    for (label, command) in [
                        ("Dock Below Drawing Tabs", "ui.toolsets.top"),
                        ("Dock Tool Sets Left", "ui.toolsets.left"),
                        ("Float Tool Sets", "ui.toolsets.float"),
                    ] {
                        if ui.button(crate::i18n::t(label)).clicked() {
                            clicked = Some(command);
                            ui.close();
                        }
                    }
                });
                if icons::button(ui, Icon::ChevronLeft, 20.0, "Collapse Tool Sets", false).clicked() {
                    app.ui.show_toolsets = false;
                }
            });
        });
        let body = Rect::from_min_max(rect.min + vec2(12.0, 2.0), pos2(rect.right() - 50.0, rect.bottom()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            egui::ScrollArea::vertical().id_salt(("toolsets", &app.ui.toolset_tab)).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                let available = ui.available_width();
                let groups = DRAFTING;
                ui.horizontal_wrapped(|ui| {
                    for &(name, large, small) in groups {
                        let common = common_tools(large, small);
                        let count = common.iter().filter(|(_, cmd, _)| !app.ui.hidden_tools.iter().any(|hidden| hidden == cmd)).count();
                        let label_width = ui.painter().layout_no_wrap(crate::i18n::t(name).to_string(), category_font(), t.text).size().x;
                        let width = group_width(count, label_width).min(available);
                        ui.allocate_ui_with_layout(vec2(width, GROUP_HEIGHT), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.push_id(name, |ui| {
                                ui.set_width(width);
                                ui.set_min_height(GROUP_HEIGHT);
                                ui.spacing_mut().item_spacing = vec2(TOOL_GAP, 2.0);
                                let expanded = !app.ui.collapsed_groups.iter().any(|group| group == name);
                                ui.allocate_ui_with_layout(vec2(width, TOOL_SIZE), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    ui.set_min_height(TOOL_SIZE);
                                    if expanded {
                                        for &(icon, cmd, tip) in &common {
                                            if app.ui.hidden_tools.iter().any(|hidden| hidden == cmd) {
                                                continue;
                                            }
                                            let available = command_availability(app, cmd);
                                            ui.add_enabled_ui(available.is_ok(), |ui| {
                                                let mut response = icons::button(ui, icon, TOOL_SIZE, tip, false);
                                                if let Err(reason) = &available {
                                                    response = response.on_disabled_hover_text(crate::i18n::t(reason));
                                                }
                                                if response.clicked() {
                                                    clicked = Some(cmd);
                                                }
                                            });
                                        }
                                    }
                                });
                                ui.horizontal(|ui| {
                                    let (rect, response) = ui.allocate_exact_size(vec2(width - 22.0, CATEGORY_ROW), Sense::click());
                                    if response.hovered() || response.has_focus() {
                                        ui.painter().rect_filled(rect, 2.0, t.control_hover);
                                    }
                                    ui.painter().text(
                                        pos2(rect.left() + 6.0, rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        crate::i18n::t(name),
                                        category_font(),
                                        t.text,
                                    );
                                    icons::paint(
                                        ui.painter(),
                                        Rect::from_center_size(pos2(rect.right() - 10.0, rect.center().y), vec2(12.0, 12.0)),
                                        Icon::ChevronDown,
                                        false,
                                    );
                                    icons::describe_control(ui, &response, name, None, false);
                                    egui::Popup::from_toggle_button_response(&response)
                                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                        .show(|ui| {
                                            ui.set_width(250.0);
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            // Visibility customizations affect the outer row only: no command becomes unreachable.
                                            egui::ScrollArea::vertical().max_height((ui.ctx().content_rect().height() * 0.7).min(420.0)).show(
                                                ui,
                                                |ui| {
                                                    for &tool in large.iter().chain(small) {
                                                        if menu_item(app, ui, tool).clicked() {
                                                            clicked = Some(tool.1);
                                                            ui.close();
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                    let options_label = crate::i18n::format("{category} options", &[("category", crate::i18n::t(name).into())]);
                                    let options = icons::button(ui, Icon::Gear, 18.0, &options_label, false);
                                    egui::Popup::from_toggle_button_response(&options)
                                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                        .show(|ui| {
                                            let mut show_common = expanded;
                                            if ui.checkbox(&mut show_common, crate::tl!("Show common tools")).changed() {
                                                app.ui.collapsed_groups.retain(|group| group != name);
                                                if !show_common {
                                                    app.ui.collapsed_groups.push(name.into());
                                                }
                                            }
                                            ui.separator();
                                            ui.label(crate::tl!("Show in Tool Sets"));
                                            for &(_, cmd, label) in &common {
                                                let mut shown = !app.ui.hidden_tools.iter().any(|hidden| hidden == cmd);
                                                if ui.checkbox(&mut shown, crate::i18n::t(label)).changed() {
                                                    app.ui.hidden_tools.retain(|hidden| hidden != cmd);
                                                    if !shown {
                                                        app.ui.hidden_tools.push(cmd.into());
                                                    }
                                                }
                                            }
                                            if ui.button(crate::tl!("Show All")).clicked() {
                                                app.ui.hidden_tools.retain(|hidden| !large.iter().chain(small).any(|(_, cmd, _)| hidden == cmd));
                                                app.ui.collapsed_groups.retain(|group| group != name);
                                                ui.close();
                                            }
                                        });
                                });
                                ui.painter().hline(ui.min_rect().x_range(), ui.min_rect().bottom() + 3.0, egui::Stroke::new(1.0, t.border));
                            });
                        });
                    }
                });
            });
        });
    });
    if let Some(command) = clicked {
        app.cmd.buffer.clear();
        app.start(command);
    }
}
