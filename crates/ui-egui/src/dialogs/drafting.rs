//! The editable copy lives for one dialog and one drawing. Only OK writes through.
use crate::CadApp;
use cadcraft_engine::Settings;
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Page {
    Grid,
    Polar,
    Snap,
    ThreeD,
    Dynamic,
    Quick,
    Cycle,
}
use Page::*;
const PAGES: [(Page, &str); 7] = [
    (Grid, "Snap and Grid"),
    (Polar, "Polar Tracking"),
    (Snap, "Object Snap"),
    (ThreeD, "3D Object Snap"),
    (Dynamic, "Dynamic Input"),
    (Quick, "Quick Properties"),
    (Cycle, "Selection Cycling"),
];

pub(crate) struct Drafting {
    uid: Option<u64>,
    page: Page,
    original: Settings,
    settings: Settings,
    hints: bool,
    large: bool,
    help: bool,
    error: Option<String>,
}
impl Drafting {
    fn new(app: &CadApp, page: Page) -> Self {
        let settings = app.session.drafting_settings();
        Self {
            uid: app.session.state().ok().map(|st| st.uid),
            page,
            original: settings.clone(),
            settings,
            hints: app.options.dynamic_hints,
            large: app.options.large_dynamic_text,
            help: false,
            error: None,
        }
    }
    fn apply(&self, app: &mut CadApp) -> Result<(), String> {
        let s = &self.settings;
        let before = &self.original;
        let mut units = serde_json::Map::new();
        for (key, a, b) in [("snapunit", before.snapunit, s.snapunit), ("gridunit", before.gridunit, s.gridunit)] {
            if a != b {
                units.insert(key.into(), json!([b.x, b.y]));
            }
        }
        if !units.is_empty() {
            app.run("dsettings", serde_json::Value::Object(units))?;
        }
        // Preserve unrelated settings, including any toggles changed while the window was open.
        let live = &mut app.session.settings;
        macro_rules! commit { ($($field:ident),*) => { $(if s.$field != before.$field { live.$field = s.$field.clone(); })* }; }
        commit!(
            snapmode,
            isodraft,
            polarsnap,
            polardist,
            gridmode,
            gridmajor,
            orthomode,
            polarmode,
            polarang,
            polar_flags,
            polaraddang,
            otrack,
            osmode,
            dynmode,
            dynpi_cartesian,
            dynpi_absolute,
            dyndivis,
            dyndigrip,
            dynprompt,
            qpmode,
            selection_cycling,
            selection_cycling_display
        );
        if s.polarmode && !before.polarmode {
            live.orthomode = false;
        }
        if s.orthomode && !before.orthomode {
            live.polarmode = false;
        }
        app.options.dynamic_hints = self.hints;
        app.options.large_dynamic_text = self.large;
        app.session.touch();
        Ok(())
    }
}

pub(crate) fn status_menu(app: &mut CadApp, resp: &egui::Response, cmd: &str) {
    let (page, label) = match cmd {
        "snap" | "grid" | "isodraft" => (Grid, crate::tl!("Snap and Grid Settings...")),
        "polar" | "ortho" => (Polar, crate::tl!("Polar Tracking Settings...")),
        "osnap" | "otrack" => (Snap, crate::tl!("Object Snap Settings...")),
        "dynmode" => (Dynamic, crate::tl!("Dynamic Input Settings...")),
        "qpmode" => (Quick, crate::tl!("Quick Properties Settings...")),
        "selectioncycling" => (Cycle, crate::tl!("Selection Cycling Settings...")),
        _ => return,
    };
    resp.context_menu(|ui| {
        if ui.button(label).clicked() {
            let mut d = app.drafting_dlg.take().unwrap_or_else(|| Drafting::new(app, page));
            d.page = page;
            app.drafting_dlg = Some(d);
            app.ui.dialog = Some("dsettings".into());
            ui.close();
        }
    });
}

pub(super) fn dsettings(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let mut d = app.drafting_dlg.take().filter(|d| d.uid == app.session.state().ok().map(|st| st.uid)).unwrap_or_else(|| Drafting::new(app, Grid));
    let mut ok = false;
    let mut cancel = false;
    let height = 356.0_f32.min((ctx.content_rect().height() - 174.).max(72.));
    egui::Window::new(crate::tl!("Drafting Settings"))
        .id(egui::Id::unique("Drafting Settings"))
        .open(open)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.set_width(692.0_f32.min((ctx.content_rect().width() - 40.).max(220.)));
            ui.horizontal_wrapped(|ui| {
                for (page, label) in PAGES {
                    ui.selectable_value(&mut d.page, page, crate::i18n::t(label));
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt(("drafting", d.page))
                .auto_shrink([false, false])
                .min_scrolled_height(height)
                .max_height(height)
                .show(ui, |ui| {
                    if d.help {
                        ui.label(crate::tl!("Changes apply on OK. F7 toggles the grid, F9 snap, F3 object snap and F12 dynamic input."));
                        ui.separator();
                    }
                    let s = &mut d.settings;
                    match d.page {
                        Grid => grid(ui, s),
                        Polar => polar(ui, s),
                        Snap => snap(ui, s),
                        ThreeD => {
                            ui.label(crate::tl!("3D object snaps are not available in the 2D drawing view."));
                        }
                        Dynamic => dynamic(ui, s, &mut d.hints, &mut d.large),
                        Quick => {
                            ui.checkbox(&mut s.qpmode, crate::tl!("Show Quick Properties for selected objects"));
                        }
                        Cycle => {
                            if ui.checkbox(&mut s.selection_cycling, crate::tl!("Enable selection cycling")).changed()
                                && s.selection_cycling
                                && s.selection_cycling_display == 0
                            {
                                s.selection_cycling_display = 2;
                            }
                            ui.add_enabled_ui(s.selection_cycling, |ui| {
                                ui.radio_value(&mut s.selection_cycling_display, 1, crate::tl!("Show overlap badge"));
                                ui.radio_value(&mut s.selection_cycling_display, 2, crate::tl!("Show badge and object list"));
                            });
                        }
                    }
                });
            if let Some(error) = &d.error {
                ui.colored_label(crate::theme::Tokens::get().warn, error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(crate::tl!("Options...")).clicked() {
                    app.ui.dialog = Some("options:drafting".into());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.toggle_value(&mut d.help, crate::tl!("Help"));
                    cancel = ui.button(crate::tl!("Cancel")).clicked();
                    ok = ui.button(crate::tl!("OK")).clicked();
                });
            });
        });
    if ok {
        match d.apply(app) {
            Ok(()) => *open = false,
            Err(error) => d.error = Some(error),
        }
    }
    if cancel || crate::framework::escape_pressed(ctx) {
        *open = false;
    }
    if *open {
        app.drafting_dlg = Some(d);
    }
}

fn grid(ui: &mut egui::Ui, s: &mut Settings) {
    ui.checkbox(&mut s.snapmode, crate::tl!("Snap On (F9)"));
    // SNAPSTYL: the isometric snap and grid (ISODRAFT).
    ui.horizontal(|ui| {
        ui.radio_value(&mut s.isodraft, false, crate::tl!("Rectangular snap"));
        ui.radio_value(&mut s.isodraft, true, crate::tl!("Isometric snap"));
    });
    ui.horizontal(|ui| {
        let x_label = ui.label(crate::tl!("Snap X spacing"));
        ui.add(egui::DragValue::new(&mut s.snapunit.x).speed(0.05).range(0.0001..=1e6).clamp_existing_to_range(false)).labelled_by(x_label.id);
        let y_label = ui.label(crate::tl!("Y"));
        ui.add(egui::DragValue::new(&mut s.snapunit.y).speed(0.05).range(0.0001..=1e6).clamp_existing_to_range(false)).labelled_by(y_label.id);
    });
    // SNAPTYPE and POLARDIST.
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Snap type"));
        ui.radio_value(&mut s.polarsnap, false, crate::tl!("Grid snap"));
        ui.radio_value(&mut s.polarsnap, true, crate::tl!("PolarSnap"));
    });
    ui.add_enabled_ui(s.polarsnap, |ui| {
        ui.horizontal(|ui| {
            let label = ui.label(crate::tl!("Polar distance"));
            ui.add(egui::DragValue::new(&mut s.polardist).speed(0.05).range(0.0..=1e6)).labelled_by(label.id);
        });
    });
    ui.checkbox(&mut s.gridmode, crate::tl!("Grid On (F7)"));
    ui.horizontal(|ui| {
        let grid_label = ui.label(crate::tl!("Grid spacing"));
        ui.add(egui::DragValue::new(&mut s.gridunit.x).speed(0.05).range(0.0..=1e6).clamp_existing_to_range(false)).labelled_by(grid_label.id);
        let y = ui.label(crate::tl!("Y"));
        ui.add(egui::DragValue::new(&mut s.gridunit.y).speed(0.05).range(0.0..=1e6).clamp_existing_to_range(false)).labelled_by(y.id);
        let major_label = ui.label(crate::tl!("Major line every"));
        ui.add(egui::DragValue::new(&mut s.gridmajor).range(1..=100)).labelled_by(major_label.id);
    });
}
fn polar(ui: &mut egui::Ui, s: &mut Settings) {
    if ui.checkbox(&mut s.polarmode, crate::tl!("Polar Tracking On (F10)")).changed() && s.polarmode {
        s.orthomode = false;
    }
    // POLARANG is held in radians and 15 or 30 come back as 14.999999999999998: round like
    // the additional angles, and write back only a newly picked angle.
    let current = (s.polarang.to_degrees() * 1e6).round() / 1e6;
    let mut deg = current;
    ui.horizontal(|ui| {
        let label = ui.label(crate::tl!("Increment angle"));
        let combo = egui::ComboBox::from_id_salt("polarang").selected_text(format!("{deg}")).show_ui(ui, |ui| {
            for a in [90.0, 45.0, 30.0, 22.5, 18.0, 15.0, 10.0, 5.0] {
                ui.selectable_value(&mut deg, a, format!("{a}"));
            }
        });
        combo.response.labelled_by(label.id);
    });
    if deg != current {
        s.polarang = deg.to_radians();
    }
    tracking_options(ui, s);
    if ui.checkbox(&mut s.orthomode, crate::tl!("Ortho (F8)")).changed() && s.orthomode {
        s.polarmode = false;
    }
}
fn snap(ui: &mut egui::Ui, s: &mut Settings) {
    let mut on = s.osmode != 0 && s.osmode & cadcraft_engine::snap::mode::OFF == 0;
    if ui.checkbox(&mut on, crate::tl!("Object Snap On (F3)")).changed() {
        if on {
            s.osmode &= !cadcraft_engine::snap::mode::OFF;
            if s.osmode == 0 {
                s.osmode = Settings::default().osmode;
            }
        } else {
            s.osmode |= cadcraft_engine::snap::mode::OFF;
        }
    }
    egui::Grid::new("osnap_grid").num_columns(2).show(ui, |ui| {
        for (i, (bit, name)) in cadcraft_engine::snap::mode::ALL.iter().enumerate() {
            let mut v = s.osmode & bit != 0;
            if ui.checkbox(&mut v, crate::i18n::snap_label(name)).changed() {
                if v {
                    s.osmode |= bit;
                } else {
                    s.osmode &= !bit;
                }
            }
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    ui.checkbox(&mut s.otrack, crate::tl!("Object Snap Tracking (F11)"));
}
fn dynamic(ui: &mut egui::Ui, s: &mut Settings, hints: &mut bool, large: &mut bool) {
    ui.checkbox(&mut s.dynmode, crate::tl!("Enable Dynamic Input (F12)"));
    // Pointer input format for second and next points (DYNPIFORMAT, DYNPICOORDS).
    ui.group(|ui| {
        ui.strong(crate::tl!("Pointer Input"));
        ui.add_enabled_ui(s.dynmode, |ui| {
            ui.label(crate::tl!("Second and next points:"));
            ui.horizontal(|ui| {
                ui.radio_value(&mut s.dynpi_cartesian, false, crate::tl!("Polar (distance < angle)"));
                ui.radio_value(&mut s.dynpi_cartesian, true, crate::tl!("Cartesian (x, y)"));
            });
            ui.horizontal(|ui| {
                ui.radio_value(&mut s.dynpi_absolute, false, crate::tl!("Relative"));
                ui.radio_value(&mut s.dynpi_absolute, true, crate::tl!("Absolute"));
            });
        });
    });
    ui.group(|ui| {
        ui.strong(crate::tl!("Dimensional Input"));
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut s.dyndivis, 0, crate::tl!("One dimension"));
            ui.radio_value(&mut s.dyndivis, 1, crate::tl!("Two dimensions"));
            ui.radio_value(&mut s.dyndivis, 2, crate::tl!("Custom grip dimensions"));
        });
        if s.dyndivis == 2 {
            ui.horizontal_wrapped(|ui| {
                for (bit, label) in [(1, "Length"), (2, "Length change"), (4, "Absolute angle"), (8, "Angle change"), (16, "Radius")] {
                    let mut on = s.dyndigrip & bit != 0;
                    if ui.checkbox(&mut on, crate::i18n::t(label)).changed() {
                        s.dyndigrip ^= bit;
                    }
                }
            });
        }
    });
    ui.group(|ui| {
        ui.strong(crate::tl!("Dynamic Prompts"));
        ui.checkbox(&mut s.dynprompt, crate::tl!("Show command input and prompting near the crosshairs"));
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(hints, crate::tl!("Show additional tips"));
            ui.checkbox(large, crate::tl!("Larger tooltip text"));
        });
        let prefix = if s.dynpi_absolute { "" } else { "@" };
        let sample = if s.dynpi_cartesian { "30,40" } else { "50<53.13°" };
        let prompt = if s.dynprompt { crate::tl!("Specify next point") } else { "" };
        ui.add_enabled_ui(s.dynmode, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("{prompt}  {prefix}{sample}"))
                        .font(if *large { crate::theme::body() } else { crate::theme::small() })
                        .background_color(crate::theme::Tokens::get().cmd_bg),
                );
                if *hints && s.dynprompt {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(16., 12.), egui::Sense::hover());
                    crate::canvas::options_hint(ui.painter(), rect);
                }
            });
        });
    });
}

/// The polar and object snap tracking options of Drafting Settings: additional angles
/// (POLARMODE bit 4, POLARADDANG), tracking on every polar angle (bit 2) and angles relative to
/// the last segment (bit 1).
fn tracking_options(ui: &mut egui::Ui, s: &mut cadcraft_engine::Settings) {
    use cadcraft_engine::snap::tracking::polarmode;
    /// A radio button for POLARMODE `bit` being `on`.
    fn flag(ui: &mut egui::Ui, flags: &mut u32, bit: u32, on: bool, label: &str) {
        if ui.radio((*flags & bit != 0) == on, label).clicked() {
            *flags = if on { *flags | bit } else { *flags & !bit };
        }
    }
    let mut additional = s.polar_flags & polarmode::ADDITIONAL != 0;
    ui.horizontal(|ui| {
        let additional_label = ui.checkbox(&mut additional, crate::tl!("Additional angles"));
        if additional_label.changed() {
            s.polar_flags ^= polarmode::ADDITIONAL;
        }
        // The list as typed (degrees separated by `;`), kept while it doesn't parse yet.
        let id = ui.scope_id().with("polaraddang");
        let shown = cadcraft_engine::sysvars::format_angle_list(&s.polaraddang);
        let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown.clone());
        let resp = ui.add_enabled(additional, egui::TextEdit::singleline(&mut text).desired_width(140.0)).labelled_by(additional_label.id);
        if resp.changed()
            && let Some(angles) = cadcraft_engine::sysvars::parse_angle_list(&text)
        {
            s.polaraddang = angles;
        }
        if resp.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, text));
        } else {
            ui.data_mut(|d| d.remove::<String>(id));
        }
    });
    ui.label(crate::tl!("Object Snap Tracking Settings"));
    ui.horizontal(|ui| {
        flag(ui, &mut s.polar_flags, polarmode::TRACK_POLAR, false, crate::tl!("Track orthogonally only"));
        flag(ui, &mut s.polar_flags, polarmode::TRACK_POLAR, true, crate::tl!("Track using all polar angle settings"));
    });
    ui.label(crate::tl!("Polar angle measurement"));
    ui.horizontal(|ui| {
        flag(ui, &mut s.polar_flags, polarmode::RELATIVE, false, crate::tl!("Absolute"));
        flag(ui, &mut s.polar_flags, polarmode::RELATIVE, true, crate::tl!("Relative to last segment"));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_pages_is_staged_until_ok() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let mut d = Drafting::new(&app, Dynamic);
        let original = app.session.settings.dynprompt;
        d.settings.dynprompt = !original;
        d.page = Grid;
        d.settings.snapunit.x = 7.5;
        assert_eq!(app.session.settings.dynprompt, original);
        assert_ne!(app.session.drafting_settings().snapunit.x, 7.5);
        d.apply(&mut app).unwrap();
        assert_eq!(app.session.settings.dynprompt, !original);
        assert_eq!(app.session.drafting_settings().snapunit.x, 7.5);
        app.session.undo().unwrap();
        assert_eq!(app.session.drafting_settings().snapunit, d.original.snapunit);
    }
}
