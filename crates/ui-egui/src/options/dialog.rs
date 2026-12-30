//! The Options dialog. It reads the engine's settings and the interface state, and changes them
//! through OPTIONS, existing workspace commands and local preference editors. Changes apply at once.
//!
//! The open tab is part of the dialog name (`"options:selection"`), so `ui.set` can show any tab.

use egui::{Color32, RichText, Sense, Stroke, vec2};
use serde_json::{Map, Value, json};

use crate::CadApp;
use crate::animation::AnimationPref;
use crate::theme::{ThemePref, Tokens};

/// The tabs: (id in the dialog name, label).
pub(super) const TABS: [(&str, &str); 10] = [
    ("paths", "Files"),
    ("display", "Display"),
    ("files", "Open and Save"),
    ("plot", "Plot and Publish"),
    ("system", "System"),
    ("drafting", "Drafting"),
    ("selection", "Selection"),
    ("preferences", "User Preferences"),
    ("profiles", "Profiles"),
    ("agents", "AI Agents"),
];

const WIDTH: f32 = 792.0;
const TAB_HEIGHT: f32 = 422.0;

/// Show the Options dialog (`name` is `"options"` or `"options:<tab>"`).
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, name: &str, open: &mut bool) {
    let tab = name.strip_prefix("options:").and_then(|t| TABS.iter().find(|(id, _)| *id == t)).map_or("display", |(id, _)| *id);
    let mut changes = Map::new();
    let mut next_tab = None;
    let mut start = None;
    let mut close = false;
    // Asked to close from outside (⌘W): the tab's own window, in front, goes first.
    let front = match tab {
        "selection" => Some(VISUAL_EFFECTS),
        "preferences" => Some(RIGHT_CLICK),
        _ => None,
    };
    if !*open && front.and_then(|id| ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(id)))) == Some(true) {
        *open = true;
    }
    if crate::dialogs::dismiss_on_escape(ctx) {
        let child = match tab {
            "selection" => Some(VISUAL_EFFECTS),
            "preferences" => Some(RIGHT_CLICK),
            _ => None,
        };
        if let Some(id) = child.map(egui::Id::unique).filter(|id| ctx.data(|d| d.get_temp::<bool>(*id) == Some(true))) {
            ctx.data_mut(|d| d.insert_temp(id, false));
        } else {
            close = true;
        }
    }
    let center = ctx.content_rect().center();
    let tab_height = TAB_HEIGHT.min((ctx.content_rect().height() - 160.0).max(80.0));
    egui::Window::new(crate::tl!("Options"))
        .id(egui::Id::unique("cc_options"))
        .open(open)
        .resizable(false)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(center)
        .show(ctx, |ui| {
            ui.set_width(WIDTH.min((ctx.content_rect().width() - 42.0).max(240.0)));
            ui.spacing_mut().item_spacing = vec2(6., 4.);
            if let Ok(st) = app.session.state() {
                ui.horizontal(|ui| {
                    ui.weak(crate::tl!("Current drawing:"));
                    ui.add(egui::Label::new(&st.title).truncate());
                });
            }
            let bar = ui.horizontal_wrapped(|ui| {
                for (id, label) in TABS {
                    if ui.selectable_label(tab == id, crate::i18n::t(label)).clicked() {
                        next_tab = Some(id);
                    }
                }
            });
            let current = TABS.iter().position(|(id, _)| *id == tab).unwrap_or(0);
            if let Some(to) = crate::tab_wheel::turned_to(ui, bar.response.rect, current, TABS.len()) {
                next_tab = TABS.get(to).map(|(id, _)| *id);
            }
            ui.separator();
            ui.add_space(4.0);
            // Reserve the same viewport on every tab. Long content scrolls inside it;
            // neither the window nor its footer follows the content's natural height.
            egui::ScrollArea::both()
                .id_salt(("options_tab", tab))
                .min_scrolled_height(tab_height)
                .max_height(tab_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width((ui.available_width() - 10.).max(700.));
                    ui.spacing_mut().slider_width = 106.;
                    match tab {
                        "paths" => paths(app, ui, &mut changes),
                        "plot" => plot(app, ui, &mut changes, &mut start),
                        "system" => system(app, ui, &mut changes, &mut start),
                        "files" => files(app, ui, &mut changes),
                        "drafting" => drafting(app, ui, &mut changes, &mut start),
                        "selection" => selection(app, ui, &mut changes),
                        "preferences" => preferences(app, ui, &mut changes, &mut start),
                        "profiles" => profiles(app, ui, &mut changes),
                        "agents" => agents(app, ui),
                        _ => display(app, ui, &mut changes, &mut start),
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::tl!("Close")).clicked() {
                        close = true;
                    }
                    ui.label(RichText::new(crate::tl!("Changes apply at once and are kept for next time.")).small().color(Tokens::get().text_faint));
                });
            });
        });
    if close {
        *open = false;
    }
    if let Some(t) = next_tab {
        app.ui.dialog = Some(format!("options:{t}"));
    }
    // HIGHLIGHT is a live session variable, not a persisted profile option.
    if let Some(value) = changes.remove("HIGHLIGHT")
        && let Err(error) = app.run("setvar", json!({"name": "HIGHLIGHT", "value": value}))
    {
        app.session.echo(error);
    }
    if !changes.is_empty()
        && let Err(error) = app.run("options", Value::Object(changes))
    {
        app.session.echo(error);
    }
    if let Some(id) = start {
        app.start(id);
    }
}

/// AI Agents tab: the shared Agents page (`craft_automation::ui::agents`) over the agent settings.
/// Unlike the other tabs it doesn't go through OPTIONS: no command may change these settings, or an
/// agent in the window could widen its own folders. They are saved at once for `cadcraft-cli mcp`
/// too ([`crate::agents::Agents::set_settings`]).
#[cfg(not(target_arch = "wasm32"))]
fn agents(app: &mut CadApp, ui: &mut egui::Ui) {
    use craft_ui::patterns::preferences::SettingsDraft;
    app.agents.page_shown(ui.ctx().cumulative_frame_nr());
    if app.agents.status().launch_flags {
        hint(ui, crate::tl!("The --control launch option manages this connection."));
        return;
    }
    if !app.agents.mcp_flag() {
        standalone_agents(app, ui);
        return;
    }
    let mut draft = SettingsDraft::default();
    if let Err(e) = draft.replace(&json!({ AGENTS_PAGE: app.agents.settings() })) {
        hint(ui, &e.to_string());
        return;
    }
    let status = app.agents.status();
    let out = craft_automation::ui::agents::AgentsPage::new(AGENTS_PAGE, &mut draft, &status).mcp_flag(true).show(ui);
    if !out.changed {
        return;
    }
    let settings = draft.to::<Value>().and_then(|v| serde_json::from_value(v[AGENTS_PAGE].clone()).ok());
    if let Some(settings) = settings
        && let Err(e) = app.agents.set_settings(settings)
    {
        log::warn!("{e}");
        app.session.echo(e);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn standalone_agents(app: &mut CadApp, ui: &mut egui::Ui) {
    if !app.agents.standalone_available() {
        hint(ui, crate::tl!("This window cannot accept local AI connections."));
        return;
    }
    group(ui, crate::tl!("Desktop connection"), |ui| {
        let mut enabled = app.agents.allowed();
        if ui.checkbox(&mut enabled, crate::tl!("Allow local AI assistants to view and edit open drawings")).changed() {
            if let Err(e) = app.agents.set_standalone(enabled) {
                app.session.echo(e.clone());
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.ctx().request_repaint();
        }
        if let Some(problem) = app.agents.status().problem {
            ui.colored_label(Tokens::get().warn, problem.to_string());
        }
    });
    ui.collapsing(crate::tl!("File access"), |ui| {
        let mut settings = app.agents.settings().clone();
        let mut changed = false;
        grid(ui, "agent_folders", |ui| {
            for (label, value) in [(crate::tl!("Read folder"), &mut settings.read_root), (crate::tl!("Write folder"), &mut settings.write_root)] {
                let label = ui.label(label);
                let id = ui.make_persistent_id(label.id);
                let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| value.clone());
                let edit = ui
                    .add(egui::TextEdit::singleline(&mut text).char_limit(4096).desired_width((ui.available_width() - 12.).max(120.)))
                    .labelled_by(label.id);
                if edit.lost_focus() {
                    ui.data_mut(|d| d.remove::<String>(id));
                    if text != *value {
                        *value = text;
                        changed = true;
                    }
                } else if edit.has_focus() {
                    ui.data_mut(|d| d.insert_temp(id, text));
                } else {
                    ui.data_mut(|d| d.remove::<String>(id));
                }
                ui.end_row();
            }
        });
        hint(ui, crate::tl!("The write folder also allows reading. Blank fields use Documents/ArtCraft/Agents/CADCraft."));
        if changed && let Err(e) = app.agents.set_settings(settings) {
            app.session.echo(e.clone());
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    });
}

/// The browser build has no connection for agents.
#[cfg(target_arch = "wasm32")]
fn agents(_: &mut CadApp, ui: &mut egui::Ui) {
    hint(ui, crate::tl!("AI apps work with the desktop app; the web version has no connection for them."));
}

/// The section of the Agents page's draft that holds the agent settings.
#[cfg(not(target_arch = "wasm32"))]
const AGENTS_PAGE: &str = "agents";

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).spacing(vec2(10.0, 5.0)).show(ui, add);
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(Tokens::get().text_dim));
}

fn theme_label(t: ThemePref) -> &'static str {
    match t {
        ThemePref::System => crate::tl!("Use System Setting"),
        ThemePref::Light => crate::tl!("Light"),
        ThemePref::Dark => crate::tl!("Dark"),
    }
}

fn animations_label(a: AnimationPref) -> &'static str {
    match a {
        AnimationPref::System => crate::tl!("Use System Setting"),
        AnimationPref::On => crate::tl!("On"),
        AnimationPref::Off => crate::tl!("Off"),
    }
}

/// A colour button, its hex value and a Default button; a change goes into `changes` under `key`.
/// `label` is the visible row label, so a screen reader names the colour well by it.
fn color_row(ui: &mut egui::Ui, current: Option<Color32>, default: Color32, key: &str, changes: &mut Map<String, Value>, label: egui::Id) {
    ui.horizontal(|ui| {
        let shown = current.unwrap_or(default);
        let mut rgb = [shown.r(), shown.g(), shown.b()];
        if ui.color_edit_button_srgb(&mut rgb).labelled_by(label).changed() {
            changes.insert(key.into(), json!(super::hex(Color32::from_rgb(rgb[0], rgb[1], rgb[2]))));
        }
        ui.monospace(super::hex(shown));
        if ui.add_enabled(current.is_some(), egui::Button::new(crate::tl!("Default"))).clicked() {
            changes.insert(key.into(), Value::Null);
        }
    });
}

/// A square of `side` points in `color` on the drawing-area background (marker and pickbox
/// previews).
fn preview_square(ui: &mut egui::Ui, side: f32, color: Color32) {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, t.canvas);
    let side = side.clamp(1.0, 32.0);
    p.rect_stroke(egui::Rect::from_center_size(rect.center(), vec2(side, side)), 0.0, Stroke::new(2.0, color), egui::StrokeKind::Middle);
}

type Changes = Map<String, Value>;

fn group(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style()).inner_margin(9.).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).strong().color(Tokens::get().text));
        ui.add_space(2.);
        body(ui);
    });
}

fn check(ui: &mut egui::Ui, changes: &mut Changes, key: &str, mut value: bool, label: &str) {
    let sysvar = key == "HIGHLIGHT" || cadcraft_engine::cmd::options::is_profile_var(key);
    let response = ui.checkbox(&mut value, label);
    if response.changed() {
        let value = if sysvar { json!(i32::from(value)) } else { json!(value) };
        changes.insert(key.into(), value);
    }
    if sysvar {
        response.on_hover_text(key);
    }
}

fn action(ui: &mut egui::Ui, start: &mut Option<&'static str>, id: &'static str, label: &str) {
    if ui.button(label).clicked() {
        *start = Some(id);
    }
}

fn display(app: &CadApp, ui: &mut egui::Ui, changes: &mut Changes, start: &mut Option<&'static str>) {
    let o = &app.options;
    ui.columns(2, |cols| {
        let [left, right] = cols else { return };
        group(left, crate::tl!("Window elements"), |ui| {
            grid(ui, "options_display", |ui| {
                let theme_caption = ui.label(crate::tl!("Interface theme"));
                let mut theme = app.ui.theme;
                let theme_combo = egui::ComboBox::from_id_salt("options_theme").selected_text(theme_label(theme)).show_ui(ui, |ui| {
                    for t in ThemePref::ALL {
                        ui.selectable_value(&mut theme, t, theme_label(t));
                    }
                });
                theme_combo.response.labelled_by(theme_caption.id);
                if theme != app.ui.theme {
                    changes.insert("theme".into(), json!(theme.as_str()));
                }
                ui.end_row();

                let animations_caption = ui.label(crate::tl!("Animation effects"));
                let mut animations = app.ui.animations;
                let animations_combo =
                    egui::ComboBox::from_id_salt("options_animations").selected_text(animations_label(animations)).show_ui(ui, |ui| {
                        for a in AnimationPref::ALL {
                            ui.selectable_value(&mut animations, a, animations_label(a));
                        }
                    });
                animations_combo.response.labelled_by(animations_caption.id);
                if animations != app.ui.animations {
                    changes.insert("animations".into(), json!(animations.as_str()));
                }
                ui.end_row();

                let scale_caption = ui.label(crate::tl!("Interface scale"));
                let scale = app.options.interface_scale;
                let percent = |s: f32| format!("{} %", (s * 100.0).round());
                let scale_combo = egui::ComboBox::from_id_salt("options_interface_scale").selected_text(percent(scale)).show_ui(ui, |ui| {
                    for n in [75u16, 100, 125, 150, 175, 200, 250, 300] {
                        let s = f32::from(n) / 100.0;
                        if ui.selectable_label((scale - s).abs() < 1e-4, format!("{n} %")).clicked() && (scale - s).abs() >= 1e-4 {
                            changes.insert("interfaceScale".into(), json!(s));
                        }
                    }
                });
                scale_combo.response.labelled_by(scale_caption.id);
                ui.end_row();
            });
            ui.horizontal_wrapped(|ui| {
                for (mut visible, id, label) in [
                    (app.ui.show_toolbar, "ui.toggle.toolbar", crate::tl!("Tool Bar")),
                    (app.ui.show_file_tabs, "ui.toggle.filetabs", crate::tl!("File tabs")),
                    (app.ui.show_status_bar, "ui.toggle.statusbar", crate::tl!("Status Bar")),
                    (app.ui.show_command_line, "ui.toggle.cmdline", crate::tl!("Command Line")),
                ] {
                    if ui.checkbox(&mut visible, label).changed() {
                        *start = Some(id);
                    }
                }
            });
        });
        group(left, crate::tl!("Layout elements"), |ui| {
            check(ui, changes, "showLayoutTabs", o.show_layout_tabs, crate::tl!("Display Layout and Model tabs"));
            check(ui, changes, "showPrintableArea", o.show_printable_area, crate::tl!("Display printable area"));
            check(ui, changes, "showPaperBackground", o.show_paper_background, crate::tl!("Display paper background"));
            ui.add_enabled_ui(o.show_paper_background, |ui| {
                ui.indent("paper_shadow", |ui| check(ui, changes, "showPaperShadow", o.show_paper_shadow, crate::tl!("Display paper shadow")));
            });
            check(ui, changes, "LAYOUTCREATEVIEWPORT", app.session.settings.layout_create_viewport, crate::tl!("Create viewport in new layouts"));
        });
        group(left, crate::tl!("Display resolution"), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (detail, label) in [(-1, crate::tl!("Fast")), (0, crate::tl!("Standard")), (1, crate::tl!("Fine"))] {
                    if ui.radio(o.display_detail == detail, label).clicked() {
                        changes.insert("displayDetail".into(), json!(detail));
                    }
                }
            });
            hint(ui, crate::tl!("Controls curve smoothness and pattern detail on screen only."));
        });
        group(right, crate::tl!("Drawing area colors"), |ui| {
            grid(ui, "options_colors", |ui| {
                let background_caption = ui.label(crate::tl!("Model background"));
                color_row(ui, app.options.model_background, Tokens::DARK.canvas, "modelBackground", changes, background_caption.id);
                ui.end_row();

                let paper_caption = ui.label(crate::tl!("Layout paper"));
                color_row(ui, app.options.paper_background, Tokens::DARK.paper, "paperBackground", changes, paper_caption.id);
                ui.end_row();

                let caption = ui.label(crate::tl!("Layout surround"));
                color_row(ui, o.paper_surround, super::DEFAULT_SURROUND, "paperSurround", changes, caption.id);
                ui.end_row();
            });
        });
        group(right, crate::tl!("Cursor and command line"), |ui| {
            let mut docked = app.ui.command_line_docked;
            if ui.checkbox(&mut docked, crate::tl!("Dock the command line below the drawing")).changed() {
                *start = Some(if docked { "ui.cmdline.dock" } else { "ui.cmdline.float" });
            }
            grid(ui, "options_cursor", |ui| {
                let crosshair_caption = ui.label(crate::tl!("Crosshair size"));
                ui.horizontal(|ui| {
                    let mut size = app.session.settings.cursorsize;
                    // The slider's own value box is a separate spin button: name both halves with the row label.
                    let slider = ui.add(egui::Slider::new(&mut size, 1.0..=100.0).integer().show_value(false)).labelled_by(crosshair_caption.id);
                    let field =
                        ui.add(egui::DragValue::new(&mut size).range(1.0..=100.0).max_decimals(0).suffix(" %")).labelled_by(crosshair_caption.id);
                    if slider.changed() || field.changed() {
                        changes.insert("CURSORSIZE".into(), json!(size));
                    }
                });
                ui.end_row();

                let history_caption = ui.label(crate::tl!("Command line history"));
                let mut lines = app.ui.history_lines;
                if ui.add(egui::DragValue::new(&mut lines).range(0..=crate::cmdline::MAX_LINES)).labelled_by(history_caption.id).changed() {
                    changes.insert("historyLines".into(), json!(lines));
                }
                ui.end_row();
            });
            check(ui, changes, "showUcsAxes", o.show_ucs_axes, crate::tl!("Show UCS axis guides"));
            check(ui, changes, "systemCursor", app.ui.system_cursor, crate::tl!("Keep the system cursor visible over the drawing area"));
        });
        group(right, crate::tl!("Display performance"), |ui| {
            check(ui, changes, "LWDISPLAY", app.session.settings.lwdisplay, crate::tl!("Display lineweights"));
            check(ui, changes, "TRANSPARENCYDISPLAY", app.session.settings.transparency_display, crate::tl!("Display object transparency"));
            hint(ui, crate::tl!("Screen display only. Plot settings are independent."));
        });
    });
}

fn files(app: &CadApp, ui: &mut egui::Ui, changes: &mut Changes) {
    ui.columns(2, |cols| {
        let [left, right] = cols else { return };
        group(left, crate::tl!("File save"), |ui| {
            grid(ui, "options_files", |ui| {
                save_format_row(ui, app, changes);
                ui.end_row();
                save_version_row(ui, app, changes);
                ui.end_row();
                proxy_row(ui, app, changes);
                ui.end_row();
            });
            hint(ui, crate::tl!("A drawing opened from a file keeps that file's format."));
        });
        group(right, crate::tl!("File safety precautions"), |ui| {
            grid(ui, "options_safety", |ui| {
                autosave_row(ui, changes);
                ui.end_row();
            });
            let mut bak = cadcraft_engine::autosave::isavebak();
            if ui.checkbox(&mut bak, crate::tl!("Create backup copy with each save")).changed() {
                changes.insert("ISAVEBAK".into(), json!(i32::from(bak)));
            }
            check(ui, changes, "AUDITCTL", app.session.settings.auditctl, crate::tl!("Write an audit report when checking drawings"));
        });
    });
    group(ui, crate::tl!("New drawings and recovery"), |ui| {
        grid(ui, "options_new", |ui| {
            units_row(ui, app, changes);
            ui.end_row();
            locations(app, ui, changes);
        });
        if cfg!(target_arch = "wasm32") {
            hint(ui, crate::tl!("New and the first drawing at startup use these units."));
        } else {
            hint(ui, crate::tl!("New and the first drawing at startup use these units unless a default template is set (QNEWTEMPLATE)."));
            hint(ui, crate::tl!("Leave the default template empty to start from a blank drawing."));
        }
        hint(ui, crate::tl!("Drawings with no file yet are saved in the default version. 0 minutes turns automatic save off."));
    });
}

fn locations(app: &CadApp, ui: &mut egui::Ui, changes: &mut Changes) {
    savefile_row(ui, changes);
    ui.end_row();
    if !cfg!(target_arch = "wasm32") {
        template_row(app, ui, changes);
        ui.end_row();
    }
}

fn paths(app: &CadApp, ui: &mut egui::Ui, changes: &mut Changes) {
    group(ui, crate::tl!("File locations"), |ui| {
        grid(ui, "options_paths", |ui| locations(app, ui, changes));
    });
    #[cfg(not(target_arch = "wasm32"))]
    group(ui, crate::tl!("Font search folders"), font_folders);
}

/// These machine-local paths are not part of OPTIONS JSON: scripts cannot add scan roots.
#[cfg(not(target_arch = "wasm32"))]
fn font_folders(ui: &mut egui::Ui) {
    use cadcraft_fonts::ttf;
    hint(ui, crate::tl!("Search these folders for TrueType and SHX fonts before using system fonts."));
    let id = ui.scope_id().with("cc_font_folders");
    let (mut text, mut selected) = ui.data(|d| d.get_temp::<(String, usize)>(id)).unwrap_or_default();
    let mut dirs = ttf::font_dirs();
    selected = selected.min(dirs.len().saturating_sub(1));
    let mut apply = false;
    ui.horizontal(|ui| {
        let label = ui.label(crate::tl!("Folder path"));
        ui.add(egui::TextEdit::singleline(&mut text).char_limit(1024).desired_width((ui.available_width() - 116.).max(110.))).labelled_by(label.id);
        let path = text.trim();
        let valid = !path.is_empty() && !path.chars().any(char::is_control) && !dirs.iter().any(|d| d == path) && dirs.len() < ttf::MAX_FONT_DIRS;
        if ui.add_enabled(valid, egui::Button::new(crate::tl!("Add"))).clicked() {
            selected = dirs.len();
            dirs.push(path.to_owned());
            text.clear();
            apply = true;
        }
    });
    ui.horizontal_top(|ui| {
        let width = (ui.available_width() - 122.).max(140.);
        ui.allocate_ui(vec2(width, 136.), |ui| {
            egui::ScrollArea::vertical().id_salt("font_dirs").max_height(136.).auto_shrink([false, false]).show(ui, |ui| {
                if dirs.is_empty() {
                    hint(ui, crate::tl!("No additional font folders."));
                }
                for (i, dir) in dirs.iter().enumerate() {
                    if ui.add(egui::Button::selectable(selected == i, dir).truncate()).on_hover_text(dir).clicked() {
                        selected = i;
                    }
                }
            });
        });
        ui.vertical(|ui| {
            if ui.add_enabled(selected > 0, egui::Button::new(crate::tl!("Move up"))).clicked() {
                dirs.swap(selected, selected - 1);
                selected -= 1;
                apply = true;
            }
            if ui.add_enabled(selected + 1 < dirs.len(), egui::Button::new(crate::tl!("Move down"))).clicked() {
                dirs.swap(selected, selected + 1);
                selected += 1;
                apply = true;
            }
            if ui.add_enabled(selected < dirs.len(), egui::Button::new(crate::tl!("Remove"))).clicked() {
                dirs.remove(selected);
                apply = true;
            }
            if ui.button(crate::tl!("Rescan fonts")).clicked() {
                ttf::rescan();
            }
        });
    });
    if apply {
        ttf::set_font_dirs(&dirs);
    }
    ui.data_mut(|d| d.insert_temp(id, (text, selected)));
}

fn plot(app: &mut CadApp, ui: &mut egui::Ui, changes: &mut Changes, start: &mut Option<&'static str>) {
    group(ui, crate::tl!("Default plot settings"), |ui| {
        app.plot_presets.default_picker(ui);
        hint(ui, crate::tl!("Save named setups in the Plot dialog to reuse paper size, device, scale and offsets."));
    });
    group(ui, crate::tl!("Plot transparency"), |ui| {
        for (value, label) in
            [crate::tl!("Never plot transparency"), crate::tl!("Use page setup"), crate::tl!("Always plot transparency")].into_iter().enumerate()
        {
            if ui.radio(usize::from(app.session.settings.plot_transparency_override) == value, label).clicked() {
                changes.insert("PLOTTRANSPARENCYOVERRIDE".into(), json!(value));
            }
        }
    });
    group(ui, crate::tl!("Plot tools"), |ui| {
        ui.add_enabled_ui(app.session.doc().is_ok(), |ui| {
            ui.horizontal_wrapped(|ui| {
                action(ui, start, "pagesetup", crate::tl!("Page Setup..."));
                action(ui, start, "stylesmanager", crate::tl!("Plot Style Manager..."));
                action(ui, start, "plot", crate::tl!("Plot..."));
            });
        });
    });
}

fn system(app: &CadApp, ui: &mut egui::Ui, changes: &mut Changes, start: &mut Option<&'static str>) {
    group(ui, crate::tl!("Graphics performance"), |ui| {
        ui.label(if app.canvas.gpu.is_some() { crate::tl!("Hardware rendering (GPU)") } else { crate::tl!("Software rendering (CPU)") });
        if let Some(list) = &app.canvas.list {
            grid(ui, "cc_graphics", |ui| {
                ui.label(crate::tl!("Drawing primitives"));
                ui.monospace(list.prims.len().to_string());
                ui.end_row();
                ui.label(crate::tl!("Last display list build"));
                ui.monospace(format!("{:.1} ms", app.canvas.build_ms));
                ui.end_row();
                if app.canvas.gpu.is_some() {
                    ui.label(crate::tl!("Last GPU mesh build"));
                    ui.monospace(format!("{:.1} ms", app.canvas.mesh_ms));
                    ui.end_row();
                }
            });
        }
    });
    group(ui, crate::tl!("Navigation"), |ui| {
        ui.horizontal(|ui| {
            let caption = ui.label(crate::tl!("Wheel zoom factor"));
            let mut factor = app.session.settings.zoomfactor;
            if ui.add(egui::Slider::new(&mut factor, 3..=100).suffix(" %")).labelled_by(caption.id).changed() {
                changes.insert("ZOOMFACTOR".into(), json!(factor));
            }
        });
        check(ui, changes, "reverseWheel", app.options.reverse_wheel, crate::tl!("Reverse mouse wheel zoom"));
        check(ui, changes, "showViewportLabel", app.options.show_viewport_label, crate::tl!("Show viewport controls"));
        let mut cube = app.ui.show_viewcube;
        if ui.checkbox(&mut cube, crate::tl!("ViewCube")).changed() {
            *start = Some("ui.toggle.viewcube");
        }
        if app.session.doc().is_ok() {
            let mut ucs = app.session.ucsicon_bits() & 1 != 0;
            if ui.checkbox(&mut ucs, crate::tl!("UCS Icon")).changed() {
                *start = Some("ui.toggle.ucsicon");
            }
        }
    });
    // Only where the framework's title bar carries the window buttons (GNOME on Wayland); elsewhere
    // the desktop draws the frame. `CADCRAFT_TITLEBAR` overrides the setting, so it isn't offered then.
    if app.system_title_bar_applies() {
        ui.add_space(6.0);
        let mut system = app.ui.system_title_bar;
        if ui.checkbox(&mut system, crate::tl!("Use system title bar")).changed() {
            changes.insert("systemTitleBar".into(), json!(system));
        }
        hint(
            ui,
            crate::tl!(
                "Show a basic title bar for the window buttons above CADCraft's own. GNOME doesn't draw title bars for apps, so this one doesn't follow its theme."
            ),
        );
    }
}

fn proxy_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    let caption = ui.label(crate::tl!("Proxy objects of opened drawings"));
    let name = |v: u8| match v {
        1 => crate::tl!("Become ordinary objects"),
        2 => crate::tl!("Become blocks"),
        _ => crate::tl!("Stay as they were read"),
    };
    let current = app.session.settings.proxy_objects_import.min(2);
    let mut value = current;
    let combo = egui::ComboBox::from_id_salt("options_proxy_objects_import").selected_text(name(value)).show_ui(ui, |ui| {
        for v in 0..=2u8 {
            ui.selectable_value(&mut value, v, name(v));
        }
    });
    combo.response.labelled_by(caption.id);
    if value != current {
        changes.insert("PROXYOBJECTSIMPORT".into(), json!(value));
    }
}

fn save_format_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    ui.label(crate::tl!("Save new drawings as"));
    ui.horizontal(|ui| {
        for f in crate::SaveFormat::ALL {
            let label = match f {
                crate::SaveFormat::Dxf => crate::tl!("DXF"),
                crate::SaveFormat::Dwg => crate::tl!("DWG"),
            };
            if ui.radio(app.ui.save_format == f, label).clicked() && app.ui.save_format != f {
                changes.insert("saveFormat".into(), json!(f.as_str()));
            }
        }
    });
}

fn save_version_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    let version_caption = ui.label(crate::tl!("Default save version"));
    let current = crate::SaveVersion::parse(&app.ui.save_version).unwrap_or_default();
    let mut version = current;
    let version_combo = egui::ComboBox::from_id_salt("options_save_version").selected_text(version.year()).show_ui(ui, |ui| {
        for v in crate::offered_versions() {
            ui.selectable_value(&mut version, v, v.year());
        }
    });
    version_combo.response.labelled_by(version_caption.id);
    if version != current {
        changes.insert("saveVersion".into(), json!(version.year()));
    }
}

fn units_row(ui: &mut egui::Ui, app: &CadApp, changes: &mut Map<String, Value>) {
    ui.label(crate::tl!("Units of new drawings"));
    ui.horizontal(|ui| {
        let metric = app.session.settings.measureinit;
        if ui.radio(!metric, crate::tl!("Imperial (inches)")).clicked() && metric {
            changes.insert("MEASUREINIT".into(), json!(0));
        }
        if ui.radio(metric, crate::tl!("Metric (millimetres)")).clicked() && !metric {
            changes.insert("MEASUREINIT".into(), json!(1));
        }
    });
}

fn autosave_row(ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let minutes_caption = ui.label(crate::tl!("Automatic save every"));
    let mut minutes = cadcraft_engine::autosave::savetime();
    let max = cadcraft_engine::autosave::MAX_SAVETIME;
    if ui.add(egui::DragValue::new(&mut minutes).range(0..=max).suffix(format!(" {}", crate::tl!("min")))).labelled_by(minutes_caption.id).changed() {
        changes.insert("SAVETIME".into(), json!(minutes));
    }
}

/// QNEWTEMPLATE: the drawing template New and the first drawing at startup start from.
fn template_row(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let label = ui.label(crate::tl!("Default template"));
    // Edited as text; the setting changes when the field loses focus, like the autosave folder.
    let id = egui::Id::unique("cc_options_qnewtemplate");
    let current = app.session.settings.qnewtemplate.clone();
    let mut path = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| current.clone());
    let r = ui.add(egui::TextEdit::singleline(&mut path).desired_width(330.0)).labelled_by(label.id);
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, path.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if path.trim() != current {
            changes.insert("QNEWTEMPLATE".into(), json!(path.trim()));
        }
    }
}

fn savefile_row(ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let savefile_label = ui.label(crate::tl!("Automatic save file location"));
    // Edited as text; the folder changes when the field loses focus.
    let id = egui::Id::unique("cc_options_savefilepath");
    let current = cadcraft_engine::autosave::savefilepath();
    let mut path = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| current.clone());
    let r = ui.add(egui::TextEdit::singleline(&mut path).desired_width(330.0)).labelled_by(savefile_label.id);
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, path.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if path.trim() != current {
            changes.insert("SAVEFILEPATH".into(), json!(path.trim()));
        }
    }
}

/// Drafting tab: object-snap marker size and aperture previews plus the Drafting Settings entry; edits accumulate in `changes` and the entry may request a command through `start`.
fn drafting(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>, start: &mut Option<&'static str>) {
    let t = Tokens::get();
    let st = &app.session.settings;
    ui.columns(2, |cols| {
        let [left, right] = cols else { return };
        group(left, crate::tl!("AutoSnap settings"), |ui| {
            check(ui, changes, "showSnapMarker", app.options.show_snap_marker, crate::tl!("Display AutoSnap marker"));
            check(ui, changes, "showSnapAperture", app.options.show_snap_aperture, crate::tl!("Display AutoSnap aperture box"));
            check(ui, changes, "OSNAPHATCH", st.osnaphatch, crate::tl!("Snap to hatch objects"));
            check(ui, changes, "OSNAPZ", st.osnapz, crate::tl!("Use current elevation for snapped points"));
            ui.spacing_mut().slider_width = 80.;
            grid(ui, "options_drafting", |ui| {
                let marker_caption = ui.label(crate::tl!("Object snap marker size"));
                ui.horizontal(|ui| {
                    let mut size = app.options.snap_marker_size;
                    let slider =
                        ui.add(egui::Slider::new(&mut size, super::SNAP_MARKER_SIZES).integer().show_value(false)).labelled_by(marker_caption.id);
                    let field =
                        ui.add(egui::DragValue::new(&mut size).range(super::SNAP_MARKER_SIZES).max_decimals(0)).labelled_by(marker_caption.id);
                    if slider.changed() || field.changed() {
                        changes.insert("snapMarkerSize".into(), json!(size));
                    }
                    preview_square(ui, size, t.snap);
                });
                ui.end_row();

                let aperture_caption = ui.label(crate::tl!("Object snap aperture"));
                ui.horizontal(|ui| {
                    let mut aperture = app.session.settings.aperture;
                    let slider = ui.add(egui::Slider::new(&mut aperture, 1.0..=50.0).integer().show_value(false)).labelled_by(aperture_caption.id);
                    let field =
                        ui.add(egui::DragValue::new(&mut aperture).range(1.0..=50.0).max_decimals(0).suffix(" px")).labelled_by(aperture_caption.id);
                    if slider.changed() || field.changed() {
                        changes.insert("APERTURE".into(), json!(aperture));
                    }
                    preview_square(ui, aperture as f32, t.crosshair);
                });
                ui.end_row();
            });
            hint(ui, crate::tl!("The aperture is how near the cursor must come to a point for an object snap to find it."));
        });
        group(left, crate::tl!("Grid and snap"), |ui| {
            check(ui, changes, "GRIDMODE", st.gridmode, crate::tl!("Grid (F7)"));
            check(ui, changes, "SNAPMODE", st.snapmode, crate::tl!("Snap Mode (F9)"));
            ui.horizontal(|ui| {
                let mut n = st.gridmajor;
                let label = ui.label(crate::tl!("Major line every"));
                if ui.add(egui::DragValue::new(&mut n).range(1..=100)).labelled_by(label.id).changed() {
                    changes.insert("GRIDMAJOR".into(), json!(n));
                }
            });
        });
        group(right, crate::tl!("Tracking and alignment"), |ui| {
            check(ui, changes, "ORTHOMODE", st.orthomode, crate::tl!("Ortho Mode (F8)"));
            // POLARMODE holds tracking flags, not the F10 switch. F10 and F11 share AUTOSNAP.
            let (mut polar, mut track) = (st.polarmode, st.otrack);
            ui.checkbox(&mut polar, crate::tl!("Polar Tracking (F10)"));
            ui.checkbox(&mut track, crate::tl!("Object snap tracking (F11)"));
            if (polar, track) != (st.polarmode, st.otrack) {
                changes.insert("AUTOSNAP".into(), json!(37 + 8 * u32::from(polar) + 16 * u32::from(track)));
            }
            ui.horizontal(|ui| {
                let mut angle = st.polarang.to_degrees();
                let label = ui.label(crate::tl!("Polar angle increment"));
                if ui.add(egui::DragValue::new(&mut angle).speed(1.).range(0.01..=360.).suffix("°")).labelled_by(label.id).changed() {
                    changes.insert("POLARANG".into(), json!(angle));
                }
            });
        });
        group(right, crate::tl!("Dynamic Input"), |ui| {
            check(ui, changes, "DYNMODE", st.dynmode, crate::tl!("Enable dynamic input (F12)"));
            ui.add_enabled_ui(st.dynmode, |ui| {
                check(ui, changes, "DYNPROMPT", st.dynprompt, crate::tl!("Show command prompts near the crosshair"));
                check(ui, changes, "DYNPIFORMAT", st.dynpi_cartesian, crate::tl!("Use Cartesian coordinates"));
                check(ui, changes, "DYNPICOORDS", st.dynpi_absolute, crate::tl!("Use absolute coordinates"));
                check(ui, changes, "dynamicHints", app.options.dynamic_hints, crate::tl!("Show dynamic input hints"));
                check(ui, changes, "largeDynamicText", app.options.large_dynamic_text, crate::tl!("Enlarge dynamic input text"));
            });
        });
        action(right, start, "dsettings", crate::tl!("Drafting Settings..."));
    });
}

/// Selection tab: pickbox and selection-mode controls, selection preview/area effects and the Visual Effect Settings window; edits accumulate in `changes`.
fn selection(app: &CadApp, ui: &mut egui::Ui, changes: &mut Map<String, Value>) {
    let t = Tokens::get();
    let st = &app.session.settings;
    let mut effects = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique(VISUAL_EFFECTS)).unwrap_or(false));
    ui.columns(2, |cols| {
        let [left, right] = cols else { return };
        // Left: how objects are picked.
        let pickbox_caption = heading(left, crate::tl!("Pickbox size"));
        left.horizontal(|ui| {
            let mut pickbox = st.pickbox;
            let slider = ui.add(egui::Slider::new(&mut pickbox, 0.0..=50.0).integer().show_value(false)).labelled_by(pickbox_caption.id);
            let field = ui.add(egui::DragValue::new(&mut pickbox).range(0.0..=50.0).max_decimals(0).suffix(" px")).labelled_by(pickbox_caption.id);
            if slider.changed() || field.changed() {
                changes.insert("PICKBOX".into(), json!(pickbox));
            }
            preview_square(ui, (pickbox * 3.0) as f32, t.crosshair);
        });
        left.add_space(8.0);
        heading(left, crate::tl!("Selection modes"));
        let mut pickfirst = st.pickfirst;
        if left.checkbox(&mut pickfirst, crate::tl!("Select objects first, then choose a command")).changed() {
            changes.insert("PICKFIRST".into(), json!(i32::from(pickfirst)));
        }
        let mut shift_adds = !st.pickadd;
        if left.checkbox(&mut shift_adds, crate::tl!("Hold Shift to add to the selection")).changed() {
            changes.insert("PICKADD".into(), json!(i32::from(!shift_adds)));
        }
        let mut grouping = st.pickstyle & 1 != 0;
        let mut two_clicks = !st.pickdrag;
        if left
            .checkbox(&mut two_clicks, crate::tl!("Select using two clicks only"))
            .on_hover_text(crate::tl!("Define each corner of the selection window with a separate click."))
            .changed()
        {
            changes.insert("PICKDRAG".into(), json!(if two_clicks { 0 } else { 2 }));
        }
        let mut deselects = st.pickdeselect;
        if left
            .checkbox(&mut deselects, crate::tl!("Click empty space to clear the selection"))
            .on_hover_text(crate::tl!("Turned off, the click starts a selection window and keeps what is selected."))
            .changed()
        {
            changes.insert("PICKDESELECT".into(), json!(i32::from(deselects)));
        }
        if left.checkbox(&mut grouping, crate::tl!("Object grouping")).changed() {
            changes.insert("PICKSTYLE".into(), json!((st.pickstyle & !1) | u8::from(grouping)));
        }
        let mut qp = st.qpmode;
        if left.checkbox(&mut qp, crate::tl!("Show Quick Properties for selected objects")).changed() {
            changes.insert("QPMODE".into(), json!(i32::from(qp)));
        }
        let mut cycling = st.selection_cycling;
        if left.checkbox(&mut cycling, crate::tl!("Cycle overlapping objects")).changed() {
            let mode = i32::from(st.selection_cycling_display.max(1));
            changes.insert("SELECTIONCYCLING".into(), json!(if cycling { mode } else { -mode }));
        }
        let mut list = st.selection_cycling_display == 2;
        if left.add_enabled(cycling, egui::Checkbox::new(&mut list, crate::tl!("Show selection cycling list"))).changed() {
            changes.insert("SELECTIONCYCLING".into(), json!(if list { 2 } else { 1 }));
        }
        left.add_space(4.0);
        let selection_caption = left.label(crate::tl!("Selection effect color"));
        color_row(
            left,
            app.options.selection_color,
            crate::theme::Tokens::of(crate::theme::active()).selection,
            "selectionColor",
            changes,
            selection_caption.id,
        );

        heading(left, crate::tl!("Select Similar properties"));
        left.horizontal_wrapped(|ui| {
            for (bit, label) in [
                (1, crate::tl!("Color")),
                (2, crate::tl!("Layer")),
                (4, crate::tl!("Linetype")),
                (8, crate::tl!("Linetype scale")),
                (16, crate::tl!("Lineweight")),
                (32, crate::tl!("Plot style")),
                (64, crate::tl!("Object style")),
                (128, crate::tl!("Name")),
            ] {
                let mut on = st.selectsimilarmode & bit != 0;
                if ui.checkbox(&mut on, label).changed() {
                    changes.insert("SELECTSIMILARMODE".into(), json!(st.selectsimilarmode ^ bit));
                }
            }
        });
        // Right: grips and the preview under the cursor.
        let grip_caption = heading(right, crate::tl!("Grip size"));
        right.horizontal(|ui| {
            let mut grip = st.gripsize;
            let slider = ui.add(egui::Slider::new(&mut grip, 1.0..=20.0).integer().show_value(false)).labelled_by(grip_caption.id);
            let field = ui.add(egui::DragValue::new(&mut grip).range(1.0..=20.0).max_decimals(0).suffix(" px")).labelled_by(grip_caption.id);
            if slider.changed() || field.changed() {
                changes.insert("GRIPSIZE".into(), json!(grip));
            }
            preview_square(ui, (grip * 2.0) as f32, t.grip);
        });
        right.add_space(8.0);
        heading(right, crate::tl!("Grips"));
        let mut grips = st.grips > 0;
        if right.checkbox(&mut grips, crate::tl!("Show grips")).changed() {
            changes.insert("GRIPS".into(), json!(u8::from(grips)));
        }
        right.horizontal(|ui| {
            let mut limit = st.gripobjlimit;
            let field = ui.add_enabled(st.grips > 0, egui::DragValue::new(&mut limit).range(0..=32_767));
            let caption = ui.label(crate::tl!("Object selection limit for display of grips"));
            if field.labelled_by(caption.id).changed() {
                changes.insert("GRIPOBJLIMIT".into(), json!(limit));
            }
        });
        right.add_space(8.0);
        right.horizontal(|ui| {
            let label = ui.label(crate::tl!("Group grips"));
            let choices = [crate::tl!("Individual grips"), crate::tl!("Center and bounding box"), crate::tl!("Both")];
            egui::ComboBox::from_id_salt("cc_group_grips")
                .selected_text(choices[usize::from(st.groupdisplaymode.min(2))])
                .show_ui(ui, |ui| {
                    for (i, label) in choices.into_iter().enumerate() {
                        if ui.selectable_label(i == usize::from(st.groupdisplaymode), label).clicked() {
                            changes.insert("GROUPDISPLAYMODE".into(), json!(i));
                        }
                    }
                })
                .response
                .labelled_by(label.id);
        });
        right.add_space(5.);
        heading(right, crate::tl!("Preview"));
        right.label(crate::tl!("Selection preview"));
        let (mut asking, mut idle) = (st.selectionpreview & 2 != 0, st.selectionpreview & 1 != 0);
        let a = right.checkbox(&mut asking, crate::tl!("When a command is active")).changed();
        let b = right.checkbox(&mut idle, crate::tl!("When no command is active")).changed();
        if a || b {
            changes.insert("SELECTIONPREVIEW".into(), json!(u8::from(idle) | (u8::from(asking) << 1)));
        }
        check(right, changes, "SELECTIONANNODISPLAY", st.selectionannodisplay, crate::tl!("Show other scales of selected annotations"));
        let mut details = app.options.hover_details;
        if right.checkbox(&mut details, crate::tl!("Show object details when the cursor rests on an object")).changed() {
            changes.insert("hoverDetails".into(), json!(details));
        }
        if right.button(crate::tl!("Visual Effect Settings...")).clicked() {
            effects = true;
        }
    });
    if effects {
        visual_effects(ui.ctx(), st, &mut effects, changes);
    }
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(VISUAL_EFFECTS), effects));
}

/// Whether the Visual Effect Settings window is open (egui temp data).
const VISUAL_EFFECTS: &str = "cc_options_visual_effects";

/// Strong (bold) label for section headings in the Options Selection tab and the Visual Effect Settings window.
fn heading(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text).strong())
}

/// Visual Effect Settings: how the object under the cursor is highlighted (PREVIEWEFFECT: Dash,
/// Thicken or Both, as AutoCAD offers it) and how selected objects are (SELECTIONEFFECT: dashed
/// or redrawn in the selection colour), the selection area (window and crossing fills) and the
/// objects the cursor never highlights (PREVIEWFILTER). Changes apply at once, as on the Options
/// tabs.
fn visual_effects(ctx: &egui::Context, st: &cadcraft_engine::Settings, open: &mut bool, changes: &mut Map<String, Value>) {
    let mut close = false;
    egui::Window::new(crate::tl!("Visual Effect Settings"))
        .id(egui::Id::unique("cc_visual_effects"))
        .open(open)
        .resizable(false)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.columns(2, |cols| {
                let [left, right] = cols else { return };
                heading(left, crate::tl!("Selection Preview Effect"));
                left.horizontal(|ui| {
                    for (v, label) in [(0u8, crate::tl!("Dash")), (1, crate::tl!("Thicken")), (2, crate::tl!("Both"))] {
                        if ui.radio(st.previeweffect == v, label).clicked() {
                            changes.insert("PREVIEWEFFECT".into(), json!(v));
                        }
                    }
                });
                heading(left, crate::tl!("Selected Objects Effect"));
                check(left, changes, "HIGHLIGHT", st.highlight, crate::tl!("Highlight selected objects"));
                left.horizontal(|ui| {
                    for (v, label) in [(0u8, crate::tl!("Dashed")), (1, crate::tl!("Selection color"))] {
                        if ui.radio(st.selectioneffect == v, label).clicked() {
                            changes.insert("SELECTIONEFFECT".into(), json!(v));
                        }
                    }
                });
                left.add_space(6.0);
                heading(left, crate::tl!("Selection Area Effect"));
                let mut area = st.selectionarea;
                if left.checkbox(&mut area, crate::tl!("Indicate selection area")).changed() {
                    changes.insert("SELECTIONAREA".into(), json!(i32::from(area)));
                }
                left.add_enabled_ui(st.selectionarea, |ui| {
                    let window_caption = ui.label(crate::tl!("Window selection color:"));
                    aci_row(ui, st.windowareacolor, "WINDOWAREACOLOR", changes, window_caption.id);
                    let crossing_caption = ui.label(crate::tl!("Crossing selection color:"));
                    aci_row(ui, st.crossingareacolor, "CROSSINGAREACOLOR", changes, crossing_caption.id);
                    let opacity_caption = ui.label(crate::tl!("Selection area opacity:"));
                    ui.horizontal(|ui| {
                        let mut opacity = st.selectionareaopacity;
                        let slider = ui.add(egui::Slider::new(&mut opacity, 0..=100).show_value(false)).labelled_by(opacity_caption.id);
                        let field = ui.add(egui::DragValue::new(&mut opacity).range(0..=100)).labelled_by(opacity_caption.id);
                        if slider.changed() || field.changed() {
                            changes.insert("SELECTIONAREAOPACITY".into(), json!(opacity));
                        }
                    });
                });

                heading(right, crate::tl!("Selection Preview Filter"));
                right.label(crate::tl!("Exclude:"));
                for (bit, label) in [
                    (1u8, crate::tl!("Objects on locked layers")),
                    (2, crate::tl!("Xrefs")),
                    (4, crate::tl!("Tables")),
                    (32, crate::tl!("Groups")),
                    (8, crate::tl!("Multiline text")),
                    (16, crate::tl!("Hatches")),
                ] {
                    let mut on = st.previewfilter & bit != 0;
                    if right.checkbox(&mut on, label).changed() {
                        changes.insert("PREVIEWFILTER".into(), json!(if on { st.previewfilter | bit } else { st.previewfilter & !bit }));
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::tl!("Close")).clicked() {
                        close = true;
                    }
                });
            });
        });
    if close {
        *open = false;
    }
}

/// A colour by its index (ACI 1-255): a swatch and the number; a change goes into `changes`.
fn aci_row(ui: &mut egui::Ui, current: u8, key: &str, changes: &mut Map<String, Value>, label: egui::Id) {
    ui.horizontal(|ui| {
        let c = cadcraft_color::aci_rgb(current);
        let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 2.0, Color32::from_rgb(c.0, c.1, c.2));
        let mut v = current;
        if ui.add(egui::DragValue::new(&mut v).range(1..=255).prefix(format!("{} ", crate::tl!("Color")))).labelled_by(label).changed() {
            changes.insert(key.into(), json!(v));
        }
    });
}

/// Preferences tab: interface language, largest-array limit, time-sensitive right-click and the Right-Click Customization window; edits accumulate in `changes`.
fn preferences(app: &CadApp, ui: &mut egui::Ui, changes: &mut Changes, start: &mut Option<&'static str>) {
    let mut right_click = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique(RIGHT_CLICK)).unwrap_or(false));
    let st = &app.session.settings;
    ui.columns(2, |cols| {
        let [left, right] = cols else { return };
        group(left, crate::tl!("General settings"), |ui| {
            grid(ui, "options_preferences", |ui| {
                let language_caption = ui.label(crate::tl!("Interface language"));
                let mut lang = app.ui.interface_language;
                let language_combo = egui::ComboBox::from_id_salt("options_language").selected_text(lang.name()).show_ui(ui, |ui| {
                    for p in crate::i18n::Preference::for_picker() {
                        ui.selectable_value(&mut lang, p, p.name());
                    }
                });
                language_combo.response.labelled_by(language_caption.id);
                if lang != app.ui.interface_language {
                    changes.insert("interfaceLanguage".into(), json!(lang.code()));
                }
                ui.end_row();

                let array_caption = ui.label(crate::tl!("Largest array"));
                let mut max = app.session.settings.maxarray;
                if ui
                    .add(egui::DragValue::new(&mut max).range(100..=10_000_000).speed(1000.0).suffix(format!(" {}", crate::tl!("objects"))))
                    .labelled_by(array_caption.id)
                    .changed()
                {
                    changes.insert("MAXARRAY".into(), json!(max));
                }
                ui.end_row();
            });
            hint(ui, crate::tl!("An array that would create more objects than this is refused."));
        });
        group(left, crate::tl!("Mouse actions"), |ui| {
            check(ui, changes, "doubleClickEdit", app.options.double_click_edit, crate::tl!("Double-click to edit text and hatches"));
            let mut timed = app.options.time_sensitive_right_click;
            if ui.checkbox(&mut timed, crate::tl!("Time-sensitive right-click: a quick click is Enter, holding opens the menu")).changed() {
                changes.insert("timeSensitiveRightClick".into(), json!(timed));
            }
            hint(ui, crate::tl!("Turned off, a right-click while a command runs does what Right-Click Customization sets for Command mode."));
            if ui.button(crate::tl!("Right-Click Customization...")).clicked() {
                right_click = true;
            }
        });
        group(right, crate::tl!("Editing and insertion"), |ui| {
            check(ui, changes, "COPYMODE", st.copymode, crate::tl!("Finish COPY after one copy"));
            check(ui, changes, "ATTREQ", st.attreq, crate::tl!("Prompt for attributes when inserting blocks"));
            ui.add_enabled_ui(st.attreq, |ui| {
                check(ui, changes, "ATTDIA", st.attdia, crate::tl!("Edit attributes in a dialog"));
            });
        });
        group(right, crate::tl!("Command customization"), |ui| {
            action(ui, start, "ui.shortcuts", crate::tl!("Keyboard Shortcuts..."));
            action(ui, start, "aliasedit", crate::tl!("Command Aliases..."));
        });
        #[cfg(not(target_arch = "wasm32"))]
        if app.updates_rt.enabled {
            group(right, crate::tl!("Updates"), |ui| {
                check(ui, changes, "checkUpdatesAtStart", app.options.check_updates_at_start, crate::tl!("Check for updates when CADCraft starts"));
                hint(ui, crate::tl!("Turned off, CADCraft never offers an update on its own; Help ▸ Check for Updates… still looks."));
            });
        }
    });
    if right_click {
        right_click_window(&app.options, ui.ctx(), &mut right_click, changes);
    }
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(RIGHT_CLICK), right_click));
}

/// Whether the Right-Click Customization window is open (egui temp data).
const RIGHT_CLICK: &str = "cc_options_right_click";

/// Right-Click Customization (Options ▸ User Preferences): the time-sensitive right-click and its
/// duration, and what a right-click does in Default, Edit and Command modes. Changes apply at
/// once, as on the Options tabs.
fn right_click_window(o: &super::UiOptions, ctx: &egui::Context, open: &mut bool, changes: &mut Map<String, Value>) {
    use super::{CommandClick, IdleClick};
    let mut close = false;
    egui::Window::new(crate::tl!("Right-Click Customization"))
        .id(egui::Id::unique("cc_right_click"))
        .open(open)
        .resizable(false)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_width(460.0);
            let mut timed = o.time_sensitive_right_click;
            if ui.checkbox(&mut timed, crate::tl!("Turn on time-sensitive right-click")).changed() {
                changes.insert("timeSensitiveRightClick".into(), json!(timed));
            }
            ui.add_enabled_ui(o.time_sensitive_right_click, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    let caption = ui.label(crate::tl!("Longer click duration:"));
                    let mut ms = o.right_click_hold_ms;
                    let range = super::RIGHT_CLICK_DURATIONS;
                    if ui.add(egui::DragValue::new(&mut ms).range(range).speed(10.0)).labelled_by(caption.id).changed() {
                        changes.insert("rightClickDuration".into(), json!(ms));
                    }
                    ui.label(crate::tl!("milliseconds"));
                });
                hint(ui, crate::tl!("While a command runs, a quick click is Enter and a longer click opens the shortcut menu."));
                hint(ui, crate::tl!("With no command running, a quick click repeats the last command or runs what was typed."));
            });
            ui.add_space(6.0);
            // Like Command mode, Default and Edit modes decide only with the time-sensitive
            // right-click off: with it on, a quick click is Enter and a longer one the menu.
            ui.add_enabled_ui(!o.time_sensitive_right_click, |ui| {
                for (title, note, key, current) in [
                    (
                        crate::tl!("Default Mode"),
                        crate::tl!("No objects selected and no command running:"),
                        "rightClickDefault",
                        o.right_click_default,
                    ),
                    (crate::tl!("Edit Mode"), crate::tl!("Objects selected and no command running:"), "rightClickEdit", o.right_click_edit),
                ] {
                    heading(ui, title);
                    ui.group(|ui| {
                        ui.set_width(ui.available_width());
                        hint(ui, note);
                        for (choice, label) in
                            [(IdleClick::Repeat, crate::tl!("Repeat last command")), (IdleClick::Menu, crate::tl!("Shortcut Menu"))]
                        {
                            if ui.radio(current == choice, label).clicked() && current != choice {
                                changes.insert(key.into(), json!(choice.as_str()));
                            }
                        }
                    });
                }
            });
            ui.add_enabled_ui(!o.time_sensitive_right_click, |ui| {
                heading(ui, crate::tl!("Command Mode"));
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    hint(ui, crate::tl!("While a command runs:"));
                    for (choice, label) in [
                        (CommandClick::Enter, crate::tl!("ENTER")),
                        (CommandClick::Menu, crate::tl!("Shortcut Menu: always enabled")),
                        (CommandClick::MenuWithOptions, crate::tl!("Shortcut Menu: enabled when command options are present")),
                    ] {
                        if ui.radio(o.right_click_command == choice, label).clicked() && o.right_click_command != choice {
                            changes.insert("rightClickCommand".into(), json!(choice.as_str()));
                        }
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::tl!("Close")).clicked() {
                        close = true;
                    }
                });
            });
        });
    if close {
        *open = false;
    }
}

fn profiles(app: &mut CadApp, ui: &mut egui::Ui, changes: &mut Changes) {
    let id = ui.scope_id().with("named_profiles");
    let (mut selected, mut name, mut deleting) = ui.data(|d| d.get_temp::<(String, String, bool)>(id)).unwrap_or_default();
    group(ui, crate::tl!("Available profiles"), |ui| {
        ui.horizontal(|ui| {
            let label = ui.label(crate::tl!("Profile name"));
            ui.add(egui::TextEdit::singleline(&mut name).char_limit(super::NAME_CHARS).desired_width(300.)).labelled_by(label.id);
            let key = name.trim();
            let unique = super::valid_name(key) && !app.option_profiles.contains_key(key);
            if ui
                .add_enabled(unique && app.option_profiles.len() < super::MAX_NAMED, egui::Button::new(crate::tl!("Save current settings")))
                .clicked()
            {
                let snapshot = super::snapshot(app);
                app.option_profiles.insert(key.to_owned(), snapshot);
                selected = key.to_owned();
                deleting = false;
            }
            if ui.add_enabled(unique && app.option_profiles.contains_key(&selected), egui::Button::new(crate::tl!("Rename"))).clicked()
                && let Some(preset) = app.option_profiles.remove(&selected)
            {
                app.option_profiles.insert(key.to_owned(), preset);
                selected = key.to_owned();
                deleting = false;
            }
        });
        ui.horizontal_top(|ui| {
            let width = ui.available_width() - 150.;
            ui.allocate_ui(vec2(width, 152.), |ui| {
                egui::ScrollArea::vertical().id_salt("profile_list").max_height(152.).auto_shrink([false, false]).show(ui, |ui| {
                    if app.option_profiles.is_empty() {
                        hint(ui, crate::tl!("Enter a name to save a copy of the current settings."));
                    }
                    for key in app.option_profiles.keys() {
                        if ui.add(egui::Button::selectable(selected == *key, key).truncate()).clicked() {
                            selected.clone_from(key);
                            name.clone_from(key);
                            deleting = false;
                        }
                    }
                });
            });
            ui.vertical(|ui| {
                ui.set_width(132.);
                ui.add_enabled_ui(app.option_profiles.contains_key(&selected), |ui| {
                    if ui.button(crate::tl!("Apply")).clicked()
                        && let Some(values) = app.option_profiles.get(&selected)
                    {
                        changes.clone_from(values);
                        deleting = false;
                    }
                    if ui.button(crate::tl!("Update from current")).clicked() {
                        let snapshot = super::snapshot(app);
                        app.option_profiles.insert(selected.clone(), snapshot);
                        deleting = false;
                    }
                    if deleting {
                        if ui.button(crate::tl!("Confirm deletion")).clicked() {
                            app.option_profiles.remove(&selected);
                            selected.clear();
                            name.clear();
                            deleting = false;
                        }
                        if ui.button(crate::tl!("Cancel")).clicked() {
                            deleting = false;
                        }
                    } else if ui.button(crate::tl!("Delete")).clicked() {
                        deleting = true;
                    }
                });
            });
        });
        hint(ui, crate::tl!("Profiles do not change file paths or the drawing's grid and snap spacing."));
    });
    ui.data_mut(|d| d.insert_temp(id, (selected, name, deleting)));
    ui.add_space(6.);
    ui.label(crate::tl!(
        "CADCraft keeps these preferences, object snap modes and drafting toggles for your user account and restores them when it starts."
    ));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button(crate::tl!("Reset to Defaults")).clicked() {
            changes.insert("reset".into(), json!(true));
        }
        if ui.button(crate::tl!("Copy as JSON")).clicked() {
            ui.ctx().copy_text(serde_json::to_string_pretty(&super::report(app)).unwrap_or_default());
        }
    });
    hint(ui, crate::tl!("Reset keeps the interface language."));
}
