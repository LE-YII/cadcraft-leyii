//! Compact grouped plot form. The footer lives outside the scroll area on small displays.
use super::{
    EDIT_TABLE, MODEL_AREAS, NEW_TABLE, PageChange, PageChoices, PlotPresets, PlotState, RichText, Stroke, Tokens, apply_page_change, area_label,
    device_label, device_selector, expr_field, paper_selector, parse_ratio, sheet_sketch, style_selector, vec2,
};

const LEFT: f32 = 516.;
const RIGHT: f32 = 246.;
const GAP: f32 = 8.;
const HALF: f32 = (LEFT - GAP) / 2.;
const WIDTH: f32 = LEFT + GAP + RIGHT;

fn group(ui: &mut egui::Ui, title: &str, width: f32, height: f32, body: impl FnOnce(&mut egui::Ui, egui::Id)) {
    let t = Tokens::get();
    egui::Frame::group(ui.style()).stroke(Stroke::new(1., t.border)).inner_margin(8).show(ui, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(width - 18.);
            ui.set_min_height(height - 18.);
            ui.spacing_mut().item_spacing = vec2(6., 5.);
            let label = ui.label(RichText::new(title).strong());
            body(ui, label.id);
        });
    });
}

fn column(ui: &mut egui::Ui, width: f32, body: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(vec2(width, 0.), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(width);
        body(ui);
    });
}

fn placement(ui: &mut egui::Ui, st: &mut PlotState, supported: bool) {
    ui.add_enabled_ui(supported, |ui| {
        ui.checkbox(&mut st.center, crate::tl!("Center the plot"));
        ui.add_enabled_ui(!st.center, |ui| {
            for (slot, label) in st.offset_mm.iter_mut().zip([crate::tl!("X offset (mm)"), crate::tl!("Y offset (mm)")]) {
                ui.horizontal(|ui| {
                    let field = ui.add_sized([100., 22.], egui::Label::new(label));
                    let max = cadcraft_render::paper::MAX_PLOT_OFFSET_MM;
                    ui.add(egui::DragValue::new(slot).range(-max..=max).speed(0.1).max_decimals(6)).labelled_by(field.id);
                });
            }
        });
    })
    .response
    .on_hover_text(if supported {
        crate::tl!("Distance from the printable area's lower-left corner; values range from −100000 to 100000 mm")
    } else {
        crate::tl!("Model-space offset placement is not supported by SVG")
    });
}

fn scale(ui: &mut egui::Ui, st: &mut PlotState, label: egui::Id) {
    const RATIOS: &[&str] =
        &["1:1", "1:2", "1:5", "1:10", "1:20", "1:25", "1:50", "1:75", "1:100", "1:150", "1:200", "1:250", "1:500", "1:1000", "2:1", "5:1", "10:1"];
    let p = &mut st.page;
    ui.checkbox(&mut p.scale_to_fit, crate::tl!("Fit to paper"));
    ui.add_enabled_ui(!p.scale_to_fit, |ui| {
        let ratio = RATIOS.iter().copied().find(|r| parse_ratio(r) == Some(p.scale));
        egui::ComboBox::from_id_salt("plot_ratios")
            .width(ui.available_width())
            .selected_text(ratio.unwrap_or(crate::tl!("Custom")))
            .show_ui(ui, |ui| {
                for &r in RATIOS {
                    if ui.selectable_label(ratio == Some(r), r).clicked()
                        && let Some(v) = parse_ratio(r)
                    {
                        p.scale = v;
                    }
                }
            })
            .response
            .labelled_by(label);
        ui.horizontal(|ui| {
            let custom = ui.label(crate::tl!("Custom"));
            if let Some(v) =
                expr_field(ui, ui.make_persistent_id("plot_scale"), &ratio.map(str::to_owned).unwrap_or_else(|| p.scale.to_string()), Some(custom.id))
                    .and_then(|t| parse_ratio(&t))
            {
                p.scale = v;
            }
        });
    })
    .response
    .on_hover_text(crate::tl!("Paper units per drawing unit, or a ratio such as 1:50"));
}

fn area(ui: &mut egui::Ui, st: &mut PlotState, label: egui::Id) -> bool {
    let mut pick = false;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(st.target == "Model", |ui| {
            egui::ComboBox::from_id_salt("plot_area")
                .width(138.)
                .selected_text(area_label(&st.page.plot_area))
                .show_ui(ui, |ui| {
                    for &area in MODEL_AREAS {
                        ui.selectable_value(&mut st.page.plot_area, area.to_owned(), area_label(area));
                    }
                })
                .response
                .labelled_by(label);
        });
        if st.page.plot_area == "window" {
            pick = ui.button(crate::tl!("Window <")).on_hover_text(crate::tl!("Pick the window's corners in the drawing")).clicked();
        }
    });
    pick
}

fn corners(ui: &mut egui::Ui, st: &mut PlotState) {
    for (xy, title) in st.window.chunks_exact_mut(2).zip([crate::tl!("First corner"), crate::tl!("Opposite corner")]) {
        ui.horizontal(|ui| {
            ui.label(title);
            for (slot, axis) in xy.iter_mut().zip(["X", "Y"]) {
                let field = ui.label(axis);
                ui.add(egui::DragValue::new(slot).max_decimals(8)).labelled_by(field.id);
            }
        });
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    st: &mut PlotState,
    presets: &PlotPresets,
    d: &cadcraft_doc::Drawing,
    choices: &PageChoices,
) -> (bool, PageChange) {
    let screen = ui.ctx().content_rect().size();
    let height = (screen.y - 136.).clamp(110., 450.);
    ui.set_width((screen.x - 46.).clamp(280., WIDTH + 12.));
    let salt = egui::Id::unique(("plot", st.target.as_str()));
    let mut menu = None;
    let mut pick = false;
    let model = st.target == "Model";
    egui::ScrollArea::both().id_salt("plot_form").auto_shrink([false, false]).min_scrolled_height(height).max_height(height).show(ui, |ui| {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        ui.horizontal_top(|ui| {
            column(ui, LEFT, |ui| {
                group(ui, crate::tl!("Page setup"), LEFT, 66., |ui, id| presets.selector(ui, st, d, id));
                group(ui, crate::tl!("Printer/plotter"), LEFT, 91., |ui, id| {
                    if let Some((k, v)) = device_selector(ui, salt, &st.page, choices, id, ui.available_width()) {
                        apply_page_change(&mut st.page, k, &v);
                    }
                    let device = choices.devices.iter().find(|dv| dv.name.eq_ignore_ascii_case(&st.page.device));
                    let info = match device {
                        Some(dev) if dev.system => crate::tl!("System printer").to_owned(),
                        Some(dev) => {
                            format!("{} · {} DPI", crate::tf!("Output file: {format}", format = dev.output.as_str().to_uppercase()), dev.resolution)
                        }
                        None if device_label(&st.page) == "None" => crate::tl!("PDF on the paper chosen below").to_owned(),
                        None => crate::tl!("Device unavailable").to_owned(),
                    };
                    ui.weak(info);
                });
                let device = choices.devices.iter().find(|dv| dv.name.eq_ignore_ascii_case(&st.page.device));
                ui.horizontal_top(|ui| {
                    group(ui, crate::tl!("Paper size"), LEFT - 150. - GAP, 66., |ui, id| {
                        if let Some((k, v)) = paper_selector(ui, salt, &st.page, choices, id, ui.available_width()) {
                            apply_page_change(&mut st.page, k, &v);
                        }
                    });
                    group(ui, crate::tl!("Number of copies"), 150., 66., |ui, id| {
                        ui.add_enabled(device.is_some_and(|dv| dv.system), egui::DragValue::new(&mut st.copies).range(1..=999)).labelled_by(id);
                    });
                });
                ui.horizontal_top(|ui| {
                    column(ui, HALF, |ui| {
                        group(ui, crate::tl!("Plot area"), HALF, 66., |ui, id| pick = area(ui, st, id));
                        if model {
                            group(ui, crate::tl!("Plot offset"), HALF, 125., |ui, _| {
                                placement(ui, st, device.is_none_or(|dv| dv.output.as_str() != "svg"))
                            });
                        }
                    });
                    column(ui, HALF, |ui| {
                        group(ui, crate::tl!("Plot scale"), HALF, 199., |ui, id| {
                            scale(ui, st, id);
                            ui.separator();
                            if st.page.plot_area == "window" {
                                corners(ui, st);
                            } else if st.page.scale_to_fit {
                                ui.weak(crate::tl!("Clear Fit to paper to choose a scale."));
                            } else {
                                ui.weak(crate::tl!("Paper units per drawing unit, or a ratio such as 1:50"));
                            }
                        });
                    });
                });
            });
            column(ui, RIGHT, |ui| {
                group(ui, crate::tl!("Plot style table"), RIGHT, 66., |ui, id| {
                    if let Some((k, v)) = style_selector(ui, salt, &st.page, choices, id, 162.) {
                        if k == NEW_TABLE || k == EDIT_TABLE {
                            menu = Some((k, v));
                        } else {
                            apply_page_change(&mut st.page, k, &v);
                        }
                    }
                });
                group(ui, crate::tl!("Plot options"), RIGHT, 91., |ui, _| {
                    ui.checkbox(&mut st.page.lineweights, crate::tl!("Plot object lineweights"));
                    ui.checkbox(&mut st.page.plot_transparency, crate::tl!("Plot transparency"))
                        .on_hover_text(crate::tl!("Plot objects with their transparency (PLOTTRANSPARENCYOVERRIDE can override it)"));
                });
                group(ui, crate::tl!("Orientation"), RIGHT, 273., |ui, _| {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut st.page.landscape, false, crate::tl!("Portrait"));
                        ui.radio_value(&mut st.page.landscape, true, crate::tl!("Landscape"));
                    });
                    ui.add_space(16.);
                    sheet_sketch(ui, &st.page, &Tokens::get());
                });
            });
        });
    });
    (pick, menu)
}
