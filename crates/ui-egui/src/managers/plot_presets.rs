//! Plot presets are local preferences. Never remember paths, jobs, layout names or DXF metadata.
use super::{MODEL_AREAS, PlotState, plot_page};
use cadcraft_doc::{Drawing, PageSetup};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MAX_SETUPS: usize = 64;

#[derive(Clone, Serialize, Deserialize)]
struct Settings {
    page: PageSetup,
    offset: [f64; 2],
    copies: u32,
}

impl Settings {
    fn capture(st: &PlotState) -> Self {
        let p = &st.page;
        let mut page = PageSetup {
            device: p.device.clone(),
            paper: p.paper.clone(),
            width_mm: p.width_mm,
            height_mm: p.height_mm,
            margins_mm: p.margins_mm,
            landscape: p.landscape,
            plot_area: p.plot_area.clone(),
            scale_to_fit: p.scale_to_fit,
            scale: p.scale,
            plot_style_table: p.plot_style_table.clone(),
            lineweights: p.lineweights,
            plot_transparency: p.plot_transparency,
            center: st.center,
            ..Default::default()
        };
        if p.plot_area == "window" {
            page.plot_window = st.window;
        }
        Self { page, offset: st.offset_mm, copies: st.copies }
    }

    fn valid(&self) -> bool {
        let p = &self.page;
        (1..=999).contains(&self.copies)
            && (MODEL_AREAS.contains(&p.plot_area.as_str()) || p.plot_area == "layout")
            && [p.width_mm, p.height_mm, p.scale].iter().all(|v| v.is_finite() && *v > 0.0)
            && p.width_mm <= 5080.0
            && p.height_mm <= 5080.0
            && p.margins_mm.iter().all(|v| (0.0..=1000.0).contains(v))
            && [&p.device, &p.paper, &p.plot_style_table].iter().all(|s| s.len() <= 1024)
            && self.offset.iter().all(|v| v.abs() <= cadcraft_render::paper::MAX_PLOT_OFFSET_MM)
    }

    fn apply(&self, st: &mut PlotState) {
        st.page = self.page.clone();
        st.copies = self.copies;
        st.center = self.page.center;
        st.offset_mm = self.offset;
        if st.target != "Model" {
            st.page.plot_area = "layout".into();
        } else if st.page.plot_area == "layout" {
            st.page.plot_area = "extents".into();
        } else if st.page.plot_area == "window" {
            st.window = self.page.plot_window;
        }
    }
}

#[derive(Default, Serialize)]
pub(crate) struct PlotPresets {
    previous: Option<Settings>,
    named: BTreeMap<String, Settings>,
    default: Option<String>,
}

#[derive(Clone, PartialEq)]
pub(super) enum SetupSelection {
    Drawing,
    Previous,
    Named(String),
}

#[derive(Clone, PartialEq)]
pub(super) enum Editor {
    Save { name: String, make_default: bool, focus: bool },
    Delete(String),
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.trim() == name && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

impl PlotPresets {
    pub(crate) fn is_empty(&self) -> bool {
        self.previous.is_none() && self.named.is_empty()
    }

    pub(crate) fn restore(value: &serde_json::Value) -> Self {
        let parse = |v: &serde_json::Value| Settings::deserialize(v).ok().filter(Settings::valid);
        let mut result = Self { previous: parse(&value["previous"]), ..Default::default() };
        if let Some(entries) = value["named"].as_object() {
            for (name, v) in entries.iter().take(MAX_SETUPS) {
                if valid_name(name)
                    && let Some(settings) = parse(v)
                {
                    result.named.insert(name.clone(), settings);
                }
            }
        }
        result.default = value["default"].as_str().filter(|s| result.named.contains_key(*s)).map(str::to_owned);
        result
    }

    pub(crate) fn default_picker(&mut self, ui: &mut egui::Ui) {
        let none = crate::tl!("Use drawing settings");
        ui.horizontal(|ui| {
            let label = ui.label(crate::tl!("Page setup"));
            egui::ComboBox::from_id_salt("cc_plot_default")
                .selected_text(self.default.as_deref().unwrap_or(none))
                .width(230.)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.default, None, none);
                    for name in self.named.keys() {
                        ui.selectable_value(&mut self.default, Some(name.clone()), name);
                    }
                })
                .response
                .labelled_by(label.id);
        });
    }

    pub(super) fn record(&mut self, st: &PlotState) {
        let settings = Settings::capture(st);
        if settings.valid() {
            self.previous = Some(settings);
        }
    }

    pub(super) fn apply_default(&self, st: &mut PlotState) {
        if let Some(name) = &self.default
            && let Some(settings) = self.named.get(name)
        {
            settings.apply(st);
            st.setup = SetupSelection::Named(name.clone());
        }
    }

    pub(super) fn selector(&self, ui: &mut egui::Ui, st: &mut PlotState, d: &Drawing, label: egui::Id) {
        use SetupSelection::{Drawing as Current, Named, Previous};
        let current = crate::tl!("<None>");
        let previous = crate::tl!("<Previous plot>");
        let display = |name: &str| if self.default.as_deref() == Some(name) { crate::tf!("{name} (default)", name = name) } else { name.to_owned() };
        let text = match &st.setup {
            Current => current.to_owned(),
            Previous => previous.to_owned(),
            Named(n) => display(n),
        };
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("plot_setup")
                .width(303.)
                .truncate()
                .selected_text(text)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(st.setup == Current, current).on_hover_text(crate::tl!("Use the drawing's page setup")).clicked() {
                        st.setup = Current;
                        st.page = plot_page(d, &st.target);
                        st.copies = 1;
                        st.center = true;
                        st.offset_mm = [0.; 2];
                    }
                    ui.add_enabled_ui(self.previous.is_some(), |ui| {
                        if ui.selectable_label(st.setup == Previous, previous).clicked()
                            && let Some(last) = &self.previous
                        {
                            last.apply(st);
                            st.setup = Previous;
                        }
                    });
                    if !self.named.is_empty() {
                        ui.separator();
                    }
                    for (name, settings) in &self.named {
                        if ui.selectable_label(matches!(&st.setup, Named(n) if n == name), display(name)).clicked() {
                            settings.apply(st);
                            st.setup = Named(name.clone());
                        }
                    }
                })
                .response
                .labelled_by(label);
            let selected = match &st.setup {
                Named(n) => Some(n),
                _ => None,
            };
            if ui.button(crate::tl!("Save As...")).clicked() {
                st.editor = Some(Editor::Save {
                    name: selected.cloned().unwrap_or_default(),
                    make_default: selected.is_some() && self.default.as_ref() == selected,
                    focus: true,
                });
            }
            if ui.add_enabled(selected.is_some(), egui::Button::new(crate::tl!("Delete"))).clicked()
                && let Some(name) = selected
            {
                st.editor = Some(Editor::Delete(name.clone()));
            }
        });
    }

    pub(super) fn edit(&mut self, ctx: &egui::Context, st: &mut PlotState) {
        let Some(mut editor) = st.editor.take() else { return };
        let mut done = false;
        let modal = crate::modal::instant(ctx, egui::Id::unique("plot_setup_editor")).show(ctx, |ui| {
            ui.set_width(315.);
            match &mut editor {
                Editor::Save { name, make_default, focus } => {
                    ui.heading(crate::tl!("Save page setup"));
                    let label = ui.label(crate::tl!("Name"));
                    let field = ui.add(egui::TextEdit::singleline(name).char_limit(64).desired_width(ui.available_width())).labelled_by(label.id);
                    if std::mem::take(focus) {
                        field.request_focus();
                    }
                    let name = name.trim();
                    let exists = self.named.contains_key(name);
                    let full = !exists && self.named.len() >= MAX_SETUPS;

                    ui.checkbox(make_default, crate::tl!("Set as default"));
                    if full {
                        ui.label(crate::tl!("Delete a saved setup before adding another."));
                    }
                    ui.horizontal(|ui| {
                        let caption = if exists { crate::tl!("Replace") } else { crate::tl!("Save") };
                        let settings = Settings::capture(st);
                        if ui.add_enabled(!full && valid_name(name) && settings.valid(), egui::Button::new(caption)).clicked() {
                            self.named.insert(name.into(), settings);
                            if *make_default {
                                self.default = Some(name.into());
                            } else if self.default.as_deref() == Some(name) {
                                self.default = None;
                            }
                            st.setup = SetupSelection::Named(name.into());
                            done = true;
                        }
                        done |= ui.button(crate::tl!("Cancel")).clicked();
                    });
                }
                Editor::Delete(name) => {
                    ui.label(crate::tf!("Delete page setup {name}?", name = name.as_str()));
                    ui.horizontal(|ui| {
                        if ui.button(crate::tl!("Delete")).clicked() {
                            self.named.remove(name);
                            if self.default.as_ref() == Some(name) {
                                self.default = None;
                            }
                            st.setup = SetupSelection::Drawing;
                            done = true;
                        }
                        done |= ui.button(crate::tl!("Cancel")).clicked();
                    });
                }
            }
        });
        if !done && !modal.should_close() {
            st.editor = Some(editor);
        }
    }
}
