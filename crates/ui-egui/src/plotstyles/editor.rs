//! Working copy of a style table. Only the changed fields are sent to STYLESMANAGER.
use cadcraft_doc::{EndStyle, FillStyle, JoinStyle, PlotStyle, PlotStyleTable};
use egui::{Color32, Key, RichText, Ui, vec2};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Default)]
pub(super) struct Selection {
    rows: BTreeSet<usize>,
    anchor: usize,
    cursor: usize,
}
impl Selection {
    fn choose(&mut self, row: usize, ctrl: bool, shift: bool) {
        self.cursor = row;
        if !ctrl {
            self.rows.clear();
        }
        if shift {
            self.rows.extend(self.anchor.min(row)..=self.anchor.max(row));
        } else {
            self.anchor = row;
            if !self.rows.insert(row) {
                self.rows.remove(&row);
            }
        }
    }
    fn keyboard(&mut self, ui: &Ui, len: usize, page: usize) -> bool {
        ui.input_mut(|input| {
            let m = input.modifiers;
            let ctrl = m.command || m.ctrl;
            if ctrl && input.consume_key(m, Key::A) {
                self.rows = (0..len).collect();
                return true;
            }
            if input.consume_key(m, Key::Space) {
                self.choose(self.cursor, ctrl, m.shift);
                return true;
            }
            for (key, to) in [
                (Key::ArrowUp, self.cursor.saturating_sub(1)),
                (Key::ArrowDown, self.cursor + 1),
                (Key::PageUp, self.cursor.saturating_sub(page)),
                (Key::PageDown, self.cursor + page),
                (Key::Home, 0),
                (Key::End, len - 1),
            ] {
                if input.consume_key(m, key) {
                    let row = to.min(len - 1);
                    if ctrl && !m.shift {
                        self.cursor = row;
                    } else {
                        self.choose(row, ctrl, m.shift);
                    }
                    return true;
                }
            }
            false
        })
    }
}

#[derive(Clone)]
pub(super) struct Editor {
    pub place: String,
    pub original: PlotStyleTable,
    pub table: PlotStyleTable,
    selection: Selection,
    pub tab: usize,
    pub error: String,
}
impl Editor {
    pub fn new(place: &str, table: &PlotStyleTable) -> Self {
        let mut selection = Selection::default();
        if !table.styles.is_empty() {
            selection.choose(0, false, false);
        }
        Self { place: place.into(), original: table.clone(), table: table.clone(), selection, tab: 2, error: String::new() }
    }
    pub fn dirty(&self) -> bool {
        self.table != self.original
    }
    pub fn changes(&self) -> Value {
        let mut patches = Vec::new();
        for (before, after) in self.original.styles.iter().zip(&self.table.styles) {
            if before == after {
                continue;
            }
            let mut patch = json!({"name":after.name});
            macro_rules! field {
                ($key:ident) => {
                    if before.$key != after.$key {
                        patch[stringify!($key)] = json!(after.$key);
                    }
                };
            }
            field!(description);
            field!(grayscale);
            field!(screening);
            field!(linetype);
            field!(end);
            field!(join);
            field!(fill);
            if before.color != after.color {
                patch["color"] = json!(after.color.map(|c| c.hex()));
            }
            if before.lineweight != after.lineweight {
                patch["lineweight"] = json!(after.lineweight.map(|v| f64::from(v) / 100.0));
            }
            patches.push(patch);
        }
        let mut p = json!({"action":"set","name":self.table.name,"styles":patches});
        if self.table.description != self.original.description {
            p["description"] = json!(self.table.description);
        }
        p
    }
    pub fn remove_name(&self) -> Option<&str> {
        let style = self.table.styles.get(*self.selection.rows.first()?)?;
        (self.selection.rows.len() == 1 && !style.name.eq_ignore_ascii_case(cadcraft_doc::NORMAL_STYLE)).then_some(&style.name)
    }
    fn list(&mut self, ui: &mut Ui, height: f32, overview: bool) {
        let len = self.table.styles.len();
        if len == 0 {
            return;
        }
        let ctb = self.table.is_color_dependent();
        let id = ui.make_persistent_id("style_list_focus");
        let focus = ui.memory(|m| m.has_focus(id));
        let row_h = 22.0;
        let step = row_h + ui.spacing().item_spacing.y;
        let moved = focus && self.selection.keyboard(ui, len, (height / step) as usize);
        let mut scroll =
            egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, false]).id_salt(("style_list", overview));
        if moved {
            scroll = scroll.vertical_scroll_offset((self.selection.cursor as f32 * step - height * 0.5).max(0.0));
        }
        let mut clicked = false;
        scroll.show_rows(ui, row_h, len, |ui, range| {
            for i in range {
                let st = &self.table.styles[i];
                let mut text = if ctb { format!("{} {}", crate::tl!("Color"), i + 1) } else { st.name.clone() };
                if overview {
                    let color = st.color.map(|c| c.hex()).unwrap_or_else(|| crate::tl!("Object").to_owned());
                    let weight =
                        st.lineweight.map(|w| format!("{:.2} mm", f64::from(w) / 100.)).unwrap_or_else(|| crate::tl!("Use object lineweight").into());
                    text = format!(
                        "{text:<18} {color:<12}  {:>3}%    {}    {}",
                        st.screening,
                        if st.grayscale { crate::tl!("Grayscale") } else { crate::tl!("Color") },
                        weight
                    );
                }
                let label = if overview { RichText::new(text).monospace() } else { RichText::new(text) };
                let row = ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(15., 15.), egui::Sense::hover());
                    let c = if ctb { cadcraft_color::aci_rgb((i + 1) as u8) } else { st.color.unwrap_or(cadcraft_color::Rgb(150, 150, 150)) };
                    ui.painter().rect_filled(rect, 1., Color32::from_rgb(c.0, c.1, c.2));
                    ui.painter().rect_stroke(rect, 1., egui::Stroke::new(1., ui.visuals().weak_text_color()), egui::StrokeKind::Inside);
                    let r = ui.add(egui::Button::selectable(self.selection.rows.contains(&i), label).min_size(vec2(0., row_h)).truncate());
                    ui.allocate_space(vec2(ui.available_width().max(0.), 0.));
                    if focus && self.selection.cursor == i {
                        ui.painter().rect_stroke(r.rect, 2., ui.visuals().selection.stroke, egui::StrokeKind::Inside);
                    }
                    r
                });
                let resp = row.inner.union(ui.interact(row.response.rect, row.response.id.with("row"), egui::Sense::CLICK));
                if resp.clicked() {
                    let m = ui.input(|i| i.modifiers);
                    self.selection.choose(i, m.ctrl || m.command, m.shift);
                    clicked = true;
                    if overview && resp.double_clicked() {
                        self.tab = 2;
                    }
                }
            }
        });
        let r = ui.interact(ui.min_rect(), id, egui::Sense::focusable_noninteractive());
        if clicked {
            r.request_focus();
        }
    }
    pub fn body(&mut self, ui: &mut Ui, types: &[String]) {
        if self.tab == 1 {
            ui.label(crate::tl!("Style / Color / Screening / Grayscale / Lineweight — double-click to edit"));
            self.list(ui, 340., true);
            return;
        }
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(217.);
                ui.label(RichText::new(crate::tl!("Plot styles")).strong());
                egui::Frame::group(ui.style()).fill(ui.visuals().extreme_bg_color).show(ui, |ui| {
                    ui.set_width(199.);
                    ui.spacing_mut().item_spacing.y = 1.;
                    self.list(ui, 222., false);
                });
                let count = self.selection.rows.len();
                ui.label(crate::tf!("{n} selected", n = count.to_string()));
                let title = ui.label(crate::tl!("Description"));
                let mut desc = self.selected().next().map(|s| s.description.clone()).unwrap_or_default();
                let mixed = self.selected().any(|s| s.description != desc);
                if mixed {
                    desc.clear();
                }
                let edit = egui::TextEdit::multiline(&mut desc).desired_rows(3).desired_width(205.).char_limit(255).hint_text(if mixed {
                    crate::tl!("Varies")
                } else {
                    ""
                });
                if ui.add_enabled(count > 0, edit).labelled_by(title.id).changed() {
                    self.apply(|s| s.description = desc.clone());
                }
            });
            ui.vertical(|ui| {
                ui.label(RichText::new(crate::tl!("Properties")).strong());
                ui.group(|ui| {
                    ui.set_min_width(310.);
                    if self.selection.rows.is_empty() {
                        ui.label(crate::tl!("Select a plot style"));
                        return;
                    }
                    self.properties(ui, types);
                });
            });
        });
    }
    fn selected(&self) -> impl Iterator<Item = &PlotStyle> {
        self.selection.rows.iter().filter_map(|&i| self.table.styles.get(i))
    }
    fn apply(&mut self, mut edit: impl FnMut(&mut PlotStyle)) {
        for &i in &self.selection.rows {
            if let Some(s) = self.table.styles.get_mut(i) {
                edit(s);
            }
        }
    }
    fn properties(&mut self, ui: &mut Ui, types: &[String]) {
        let Some(st) = self.selected().next().cloned() else { return };
        egui::Grid::new("style_props").num_columns(2).spacing(vec2(12., 9.)).show(ui, |ui| {
            macro_rules! pick {
                ($key:ident,$title:expr,$values:expr) => {{
                    let label = ui.label($title);
                    let values = $values;
                    let mixed = self.selected().any(|s| s.$key != st.$key);
                    let text = if mixed {
                        crate::tl!("Varies")
                    } else {
                        values.iter().find(|(v, _)| v == &st.$key).map(|(_, s)| s.as_ref() as &str).unwrap_or("—")
                    };
                    egui::ComboBox::from_id_salt(stringify!($key))
                        .width(199.)
                        .selected_text(text)
                        .show_ui(ui, |ui| {
                            for (v, name) in &values {
                                if ui.selectable_label(!mixed && *v == st.$key, name.as_ref() as &str).clicked() {
                                    self.apply(|s| s.$key = v.clone());
                                }
                            }
                        })
                        .response
                        .labelled_by(label.id);
                    ui.end_row();
                }};
            }
            let label = ui.label(crate::tl!("Color"));
            let mixed = self.selected().any(|s| s.color != st.color);
            ui.horizontal(|ui| {
                let mut c = st.color.unwrap_or(cadcraft_color::Rgb(0, 0, 0));
                let label_text = if mixed {
                    crate::tl!("Varies").to_string()
                } else if st.color.is_none() {
                    crate::tl!("Use object color").to_string()
                } else {
                    c.hex()
                };
                egui::ComboBox::from_id_salt("ink")
                    .selected_text(label_text)
                    .width(148.)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(!mixed && st.color.is_none(), crate::tl!("Use object color")).clicked() {
                            self.apply(|s| s.color = None);
                        }
                        for (name, color) in
                            [(crate::tl!("Black"), cadcraft_color::Rgb(0, 0, 0)), (crate::tl!("White"), cadcraft_color::Rgb(255, 255, 255))]
                        {
                            if ui.selectable_label(!mixed && st.color == Some(color), name).clicked() {
                                self.apply(|s| s.color = Some(color));
                            }
                        }
                    })
                    .response
                    .labelled_by(label.id);
                let mut rgb = [c.0, c.1, c.2];
                if ui.color_edit_button_srgb(&mut rgb).accessible_name(crate::tl!("Custom color")).changed() {
                    c = cadcraft_color::Rgb(rgb[0], rgb[1], rgb[2]);
                    self.apply(|s| s.color = Some(c));
                }
            });
            ui.end_row();
            pick!(grayscale, crate::tl!("Grayscale"), [(true, crate::tl!("On")), (false, crate::tl!("Off"))]);
            let label = ui.label(crate::tl!("Screening"));
            let mut ink = st.screening;
            let mixed = self.selected().any(|s| s.screening != ink);
            ui.horizontal(|ui| {
                if ui.add(egui::DragValue::new(&mut ink).range(0..=100).suffix(" %")).labelled_by(label.id).changed() {
                    self.apply(|s| s.screening = ink);
                }
                if mixed {
                    ui.weak(crate::tl!("Varies"));
                }
            });
            ui.end_row();
            let mut lt = vec![(None, crate::tl!("Use object linetype").to_owned())];
            for n in types.iter().chain(st.linetype.iter()) {
                if !lt.iter().any(|(v, _)| v.as_ref() == Some(n)) {
                    lt.push((Some(n.clone()), n.clone()));
                }
            }
            pick!(linetype, crate::tl!("Linetype"), lt);
            let mut weights = vec![(None, crate::tl!("Use object lineweight").to_owned())];
            for w in super::LINEWEIGHTS.into_iter().map(|mm| (mm * 100.).round() as u16).chain(st.lineweight) {
                if !weights.iter().any(|(v, _)| *v == Some(w)) {
                    weights.push((Some(w), format!("{:.3} mm", f64::from(w) / 100.)));
                }
            }
            pick!(lineweight, crate::tl!("Lineweight"), weights);
            pick!(
                end,
                crate::tl!("Line end"),
                [
                    (EndStyle::Object, crate::tl!("Use object end style")),
                    (EndStyle::Butt, crate::tl!("Butt")),
                    (EndStyle::Square, crate::tl!("Square")),
                    (EndStyle::Round, crate::tl!("Round")),
                    (EndStyle::Diamond, crate::tl!("Diamond"))
                ]
            );
            pick!(
                join,
                crate::tl!("Line join"),
                [
                    (JoinStyle::Object, crate::tl!("Use object join style")),
                    (JoinStyle::Miter, crate::tl!("Miter")),
                    (JoinStyle::Bevel, crate::tl!("Bevel")),
                    (JoinStyle::Round, crate::tl!("Round")),
                    (JoinStyle::Diamond, crate::tl!("Diamond"))
                ]
            );
            pick!(
                fill,
                crate::tl!("Fill"),
                [
                    (FillStyle::Object, crate::tl!("Use object fill style")),
                    (FillStyle::Solid, crate::tl!("Solid")),
                    (FillStyle::Checkerboard, crate::tl!("Checkerboard")),
                    (FillStyle::Crosshatch, crate::tl!("Crosshatch")),
                    (FillStyle::Diamonds, crate::tl!("Diamonds")),
                    (FillStyle::HorizontalBars, crate::tl!("Horizontal bars")),
                    (FillStyle::SlantLeft, crate::tl!("Slant left")),
                    (FillStyle::SlantRight, crate::tl!("Slant right")),
                    (FillStyle::SquareDots, crate::tl!("Square dots")),
                    (FillStyle::VerticalBars, crate::tl!("Vertical bars"))
                ]
            );
        });
    }
}
