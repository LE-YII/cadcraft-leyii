//! Dialogs: Drafting Settings, Drawing Units, About, command reference, blocks; dispatches the
//! Layer Properties Manager ([`crate::layers`]), Quick Select ([`crate::quick`]), Parameters
//! Manager ([`crate::parametric`]) and the style and settings managers ([`crate::managers`]).

use egui::{RichText, vec2};
use serde_json::json;

use crate::CadApp;
use crate::theme::Tokens;

static BUILD_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Records the version the running build reports (workspace version, plus `+<label>` for a
/// downstream build). Set once at startup; later calls are ignored.
pub fn set_build_version(version: &str) {
    let _ = BUILD_VERSION.set(version.to_string());
}

/// The version shown in About and on the start screen; the workspace version until the app sets it.
pub fn build_version() -> &'static str {
    BUILD_VERSION.get().map_or(env!("CARGO_PKG_VERSION"), String::as_str)
}

/// Check before drawing the controls: their popups get the first Escape.
pub(crate) fn dismiss_on_escape(ctx: &egui::Context) -> bool {
    crate::framework::escape_pressed(ctx) && !egui::Popup::is_any_open(ctx) && !crate::keys::recording(ctx)
}

/// A request to close the open dialog from outside it (⌘W).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Close {
    #[default]
    No,
    /// Take the keyboard from the dialog's field first, as a click on × does: a field keeps what
    /// was typed in it when it loses the keyboard, which takes one more pass of the dialog.
    Asked,
    Now,
}

/// Draw the open dialog (`app.ui.dialog`), the MTEXT editor and Quick Properties for this frame; a
/// dialog closed by its own button is cleared.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    crate::mtext_editor::show(app, ctx);
    crate::attentry::show(app, ctx);
    crate::line_editor::show(app, ctx);
    crate::quick::quick_properties(app, ctx);
    // Options opens from Drafting Settings. Keep the pending edits across all its tabs.
    let in_options = app.ui.dialog.as_deref().is_some_and(|id| id == "options" || id.starts_with("options:"));
    if !in_options && app.ui.dialog.as_deref() != Some("dsettings") {
        app.drafting_dlg = None;
    }
    let close = std::mem::take(&mut app.close_dialog);
    if close == Close::Asked {
        app.close_dialog = Close::Now;
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        ctx.request_repaint();
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app.ui.dialog.as_deref() != Some("archive") {
        app.archive = crate::archive::State::default();
    }
    let Some(d) = app.ui.dialog.clone() else { return };
    let mut open = close != Close::Now;
    match d.as_str() {
        "spacemouse" => crate::spacemouse::dialog(app, ctx, &mut open),
        "language" => language(app, ctx, &mut open),
        "layers" => crate::layers::dialog(app, ctx, &mut open),
        "qselect" => crate::quick::qselect_dialog(app, ctx, &mut open),
        "parameters" => crate::parametric::parameters_dialog(app, ctx, &mut open),
        "dsettings" => dsettings(app, ctx, &mut open),
        "units" => units(app, ctx, &mut open),
        "ucsman" => ucs_settings(app, ctx, &mut open),
        #[cfg(not(target_arch = "wasm32"))]
        "archive" => crate::archive::dialog(app, ctx, &mut open),
        "saveas" => crate::saveas::dialog(app, ctx, &mut open),
        "hatch" => crate::hatchdlg::dialog(app, ctx, &mut open),
        "imageadjust" => crate::imagedlg::dialog(app, ctx, &mut open),
        "rename" => crate::renamedlg::dialog(app, ctx, &mut open),
        "array" => {
            crate::arraydlg::dialog(app, ctx, &mut open);
            // Hidden while a transparent command runs, it stays for when the array goes on.
            open |= app.array_dlg.is_some();
        }
        "aliasedit" => crate::aliasdlg::dialog(app, ctx, &mut open),
        "find" => crate::finddlg::dialog(app, ctx, &mut open),
        crate::keys::DIALOG => crate::keys::dialog(app, ctx, &mut open),
        "about" => about(ctx, &mut open),
        "preview" => crate::exchange::dialog(app, ctx, &mut open),
        "publish" => crate::exchange::publish_dialog(app, ctx, &mut open),
        "insertfile" => crate::exchange::insert_dialog(app, ctx, &mut open),
        "pdfimport" => crate::exchange::pdf_dialog(app, ctx, &mut open),
        "exportsvg" => crate::exchange::svg_dialog(app, ctx, &mut open),
        "commands" => commands(app, ctx, &mut open),
        "attedit" => crate::attedit::dialog(app, ctx, &mut open),
        "bedit" => crate::bedit::dialog(app, ctx, &mut open),
        "attdef" => crate::attdefdlg::dialog(app, ctx, &mut open),
        "authoring" => crate::bedit::authoring_dialog(app, ctx, &mut open),
        "wblock" => crate::wblock::dialog(app, ctx, &mut open),
        "block" => crate::wblock::definition_dialog(app, ctx, &mut open),
        o if o == "stylesmanager" || o.starts_with("stylesmanager:") => crate::plotstyles::dialog(app, ctx, o, &mut open),
        o if o == "options" || o.starts_with("options:") => crate::options::dialog(app, ctx, o, &mut open),
        o if o.starts_with("textedit:") => crate::textdlg::dialog(app, ctx, o, &mut open),
        other => crate::managers::dialog(app, ctx, other, &mut open),
    }
    // A dialog that closed by opening another (Plot Preview back to Plot) keeps the new one.
    if !open && app.ui.dialog.as_deref() == Some(d.as_str()) {
        app.ui.dialog = (in_options && app.drafting_dlg.is_some()).then(|| "dsettings".into());
    }
}

/// The implemented UCS settings share the existing icon visibility command and workspace state.
fn ucs_settings(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let mut visible = app.session.ucsicon_bits() & 1 != 0;
    let mut changed = false;
    let mut close = false;
    egui::Window::new(crate::tl!("UCS Settings"))
        .id(egui::Id::unique("cc_ucs_settings"))
        .open(open)
        .collapsible(false)
        .auto_sized()
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_width(280.0);
            let icon = ui.checkbox(&mut visible, crate::tl!("Show UCS Icon"));
            // Focus after drawing the checkbox so the Space that submitted UC cannot toggle it.
            if !ctx.memory(|m| m.areas().visible_last_frame(&ui.layer_id())) {
                icon.request_focus();
            }
            // Enter confirms the existing setting even when egui also activates the checkbox.
            let confirm = ctx.memory(|m| m.areas().visible_last_frame(&ui.layer_id())) && ctx.input(|i| i.key_pressed(egui::Key::Enter));
            changed = icon.changed() && !confirm;
            close = confirm;
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close |= ui.button(crate::tl!("Close")).clicked();
                });
            });
        });
    if changed {
        let _ = app.run("ui.toggle.ucsicon", json!({"on": visible}));
    }
    if close || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        *open = false;
    }
}

mod drafting;
use drafting::dsettings;
pub(crate) use drafting::{Drafting, status_menu};

/// LUNITS values in the order the Type list shows them.
const LENGTH_TYPES: [(i64, &str); 5] = [(4, "Architectural"), (2, "Decimal"), (3, "Engineering"), (5, "Fractional"), (1, "Scientific")];
/// AUNITS values.
const ANGLE_TYPES: [(i64, &str); 5] = [(0, "Decimal Degrees"), (1, "Deg/Min/Sec"), (2, "Grads"), (3, "Radians"), (4, "Surveyor's Units")];
/// INSUNITS names, indexed by value (DXF Reference, header group code 70).
const INSERTION_UNITS: [&str; 25] = [
    "Unitless",
    "Inches",
    "Feet",
    "Miles",
    "Millimeters",
    "Centimeters",
    "Meters",
    "Kilometers",
    "Microinches",
    "Mils",
    "Yards",
    "Angstroms",
    "Nanometers",
    "Microns",
    "Decimeters",
    "Decameters",
    "Hectometers",
    "Gigameters",
    "Astronomical Units",
    "Light Years",
    "Parsecs",
    "US Survey Feet",
    "US Survey Inch",
    "US Survey Yard",
    "US Survey Mile",
];

/// A combo box over `(value, label)` options.
fn pick(ui: &mut egui::Ui, salt: &str, value: &mut i64, options: &[(i64, String)]) {
    let current = options.iter().find(|o| o.0 == *value).map(|o| o.1.clone()).unwrap_or_default();
    egui::ComboBox::from_id_salt(salt).selected_text(current).width(180.0).show_ui(ui, |ui| {
        for (k, label) in options {
            ui.selectable_value(value, *k, label);
        }
    });
}

/// Length precision choices for a LUNITS format. Architectural (4) and Fractional (5) step through
/// binary fractions of an inch (LUPREC n is 1/2^n, 0 is whole inches); the other formats show a decimal sample.
fn length_precisions(lunits: i64) -> Vec<(i64, String)> {
    use cadcraft_engine::units::format_distance;
    if matches!(lunits, 4 | 5) {
        (0..=8).map(|p| (p, if p == 0 { "1\"".to_string() } else { format!("1/{}\"", 1i64 << p) })).collect()
    } else {
        (0..=8).map(|p| (p, format_distance(1.5, lunits, p))).collect()
    }
}

/// Drawing Units (UNITS): edits a copy of LUNITS/LUPREC/AUNITS/AUPREC/INSUNITS and applies it
/// through the `units` command on OK.
fn units(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    use cadcraft_engine::units::{format_angle, format_distance};
    let id = egui::Id::unique("units_dialog_values");
    let mut v = ctx.data_mut(|d| d.get_temp::<[i64; 5]>(id)).unwrap_or_else(|| {
        app.session
            .doc()
            .map(|d| {
                let h = &d.header;
                [h.i64("LUNITS", 2), h.i64("LUPREC", 4), h.i64("AUNITS", 0), h.i64("AUPREC", 0), h.i64("INSUNITS", 1)]
            })
            .unwrap_or([2, 4, 0, 0, 1])
    });
    let (mut apply, mut cancel) = (false, false);
    let title = crate::tl!("Drawing Units");
    egui::Window::new(title).id(egui::Id::unique("Drawing Units")).open(open).resizable(false).collapsible(false).show(ctx, |ui| {
        let [lu, lp, au, ap, ins] = &mut v;
        let types = |t: &[(i64, &str)]| t.iter().map(|(k, l)| (*k, crate::i18n::t(l).to_string())).collect::<Vec<_>>();
        egui::Grid::new("units_grid").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
            ui.strong(crate::tl!("Length"));
            ui.end_row();
            ui.label(crate::tl!("Type"));
            pick(ui, "units_lunits", lu, &types(&LENGTH_TYPES));
            ui.end_row();
            ui.label(crate::tl!("Precision"));
            pick(ui, "units_luprec", lp, &length_precisions(*lu));
            ui.end_row();
            ui.strong(crate::tl!("Angle"));
            ui.end_row();
            ui.label(crate::tl!("Type"));
            pick(ui, "units_aunits", au, &types(&ANGLE_TYPES));
            ui.end_row();
            ui.label(crate::tl!("Precision"));
            pick(ui, "units_auprec", ap, &(0..=8).map(|p| (p, format_angle(45f64.to_radians(), *au, p))).collect::<Vec<_>>());
            ui.end_row();
            ui.strong(crate::tl!("Insertion scale"));
            ui.end_row();
            ui.label(crate::tl!("Units to scale inserted content"));
            let names = INSERTION_UNITS.iter().enumerate().map(|(k, l)| (k as i64, crate::i18n::t(l).to_string())).collect::<Vec<_>>();
            pick(ui, "units_insunits", ins, &names);
            ui.end_row();
            ui.strong(crate::tl!("Sample output"));
            ui.end_row();
            ui.label("");
            ui.label(format!("{},{},{}", format_distance(1.5, *lu, *lp), format_distance(2.0039, *lu, *lp), format_distance(0.0, *lu, *lp)));
            ui.end_row();
            ui.label("");
            ui.label(format_angle(45f64.to_radians(), *au, *ap));
            ui.end_row();
        });
        ui.separator();
        ui.horizontal(|ui| {
            apply = ui.button(crate::tl!("OK")).clicked();
            cancel = ui.button(crate::tl!("Cancel")).clicked();
        });
    });
    if apply {
        let [lu, lp, au, ap, ins] = v;
        let _ = app.run("units", json!({ "lunits": lu, "luprec": lp, "aunits": au, "auprec": ap, "insunits": ins }));
    }
    if apply || cancel || !*open {
        ctx.data_mut(|d| d.remove::<[i64; 5]>(id));
        *open = false;
    } else {
        ctx.data_mut(|d| d.insert_temp(id, v));
    }
}

/// About window with About, Contributors and Models tabs, version, licence and project repository.
fn about(ctx: &egui::Context, open: &mut bool) {
    let t = Tokens::get();
    let tab_id = egui::Id::unique("about_tab");
    // Keep inflected translations intact (e.g. Finnish “CADCraftista”).
    let localized_about_title = match crate::tl!("About CADCraft") {
        "About CADCraft" => format!("About {}", crate::os_window::caption()),
        translated => translated.to_owned(),
    };
    egui::Window::new(localized_about_title)
        .id(egui::Id::unique("About CADCraft"))
        .open(open)
        .default_size(vec2(820.0, 420.0))
        .collapsible(false)
        .show(ctx, |ui| {
            let mut tab = ui.data_mut(|d| d.get_temp::<u8>(tab_id)).unwrap_or(0);
            ui.horizontal(|ui| {
                for (i, l) in ["About", "Contributors", "Models"].iter().enumerate() {
                    if ui.selectable_label(tab == i as u8, crate::i18n::t(l)).clicked() {
                        tab = i as u8;
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(tab_id, tab));
            ui.separator();
            match tab {
                1 => crate::credits::contributors_ui(ui),
                2 => crate::credits::models_ui(ui),
                _ => {
                    // The channel name, so a Nightly bug report names the channel it came from.
                    ui.heading(crate::os_window::caption());
                    ui.label(crate::tf!("Version {version}", version = build_version()));
                    ui.label(crate::tl!("Computer-aided design and drafting: an open-source, clean-room CAD application written in pure Rust."));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(crate::tl!("This independent fork builds on CADCraft by the ArtCraft team and community.")).color(t.text_dim),
                    );
                    ui.hyperlink("https://github.com/LE-YII/cadcraft-leyii");
                    ui.add_space(6.0);
                    ui.label(RichText::new(crate::tl!("MIT OR Apache-2.0. Not affiliated with Autodesk, Inc.")).small().color(t.text_faint));
                }
            }
        });
}

/// Command Reference window; filters commands by id or label (English or translated) and starts the clicked command after closing the dialog.
fn commands(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let mut start = None;
    egui::Window::new(crate::tl!("Command Reference")).id(egui::Id::unique("Command Reference")).open(open).default_size(vec2(640.0, 480.0)).show(
        ctx,
        |ui| {
            let id = ui.scope_id().with("cmdfilter");
            let mut filter = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
            ui.horizontal(|ui| {
                let label = ui.label(crate::tl!("Filter"));
                ui.text_edit_singleline(&mut filter).labelled_by(label.id);
            });
            ui.data_mut(|d| d.insert_temp(id, filter.clone()));
            let f = filter.to_lowercase();
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("cmdref").striped(true).num_columns(3).show(ui, |ui| {
                    for c in cadcraft_engine::command_specs() {
                        if !f.is_empty()
                            && !c.id.contains(&f)
                            && !c.label.to_ascii_lowercase().contains(&f)
                            && !crate::i18n::t(c.label).to_lowercase().contains(&f)
                        {
                            continue;
                        }
                        if ui.link(c.id.to_ascii_uppercase()).clicked() {
                            start = Some(c.id);
                        }
                        ui.label(crate::i18n::t(c.label));
                        ui.label(RichText::new(if c.aliases.is_empty() { String::new() } else { c.aliases.join(", ").to_ascii_uppercase() }).small());
                        ui.end_row();
                    }
                });
            });
        },
    );
    if let Some(c) = start {
        app.ui.dialog = None;
        app.start(c);
    }
}

/// Interface Language combo; selecting a language runs `ui.language` with its code.
fn language(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    egui::Window::new(crate::tl!("Interface Language")).id(egui::Id::unique("interface_language")).open(open).resizable(false).show(ctx, |ui| {
        egui::ComboBox::from_id_salt("interface_language_choice").selected_text(app.ui.interface_language.name()).show_ui(ui, |ui| {
            for preference in crate::i18n::Preference::for_picker() {
                if ui.selectable_label(app.ui.interface_language == preference, preference.name()).clicked() {
                    let _ = app.run("ui.language", serde_json::json!({"lang": preference.code()}));
                    ui.ctx().request_repaint();
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn fractional_length_precisions_list_binary_fractions() {
        let labels = ["1\"", "1/2\"", "1/4\"", "1/8\"", "1/16\"", "1/32\"", "1/64\"", "1/128\"", "1/256\""];
        let want: Vec<(i64, String)> = labels.iter().enumerate().map(|(k, l)| (k as i64, l.to_string())).collect();
        assert_eq!(super::length_precisions(4), want);
        assert_eq!(super::length_precisions(5), want);
        assert_eq!(super::length_precisions(2).len(), 9);
    }
}
