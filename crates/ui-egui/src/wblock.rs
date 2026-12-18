//! Block Definition (BLOCK) and Write Block (WBLOCK) share base point and object picking.

use egui::vec2;
use serde_json::json;

use crate::CadApp;
use crate::theme::Tokens;

/// Which pick session is pending (dialog is hidden while the user picks on canvas).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pending {
    Objects,
    Base,
}

/// Which objects will be written to the new file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Source {
    /// All entities in model space.
    #[default]
    EntireDrawing,
    /// A named block definition.
    Block,
    /// The current selection or objects picked interactively.
    Objects,
}

#[derive(Default)]
struct Definition {
    keep: Keep,
    description: String,
    edit: bool,
    redefine: bool,
    focus_name: bool,
}

#[derive(Default, PartialEq)]
enum Keep {
    Retain,
    #[default]
    Convert,
    Delete,
}

/// Dialog state while BLOCK or WBLOCK is open.
#[derive(Default)]
pub struct State {
    definition: Option<Definition>,
    pub source: Source,
    pub block_name: String,
    /// Base point X (typed or picked on canvas).
    pub base_x: String,
    /// Base point Y (typed or picked on canvas).
    pub base_y: String,
    pub path: String,
    pub error: Option<String>,
    /// Non-None while the dialog is hidden for a canvas pick.
    pending: Option<Pending>,
    /// Handles collected by a canvas pick.
    pub picked_handles: Vec<String>,
    /// UID of the drawing that was active when the pick started; guards against cross-drawing picks.
    pick_uid: Option<u64>,
    /// The drawing the dialog was opened on (`DocState::uid`). Its source, handles and destination
    /// belong to that drawing: the dialog closes, and OK writes nothing, once another is active.
    uid: Option<u64>,
}

impl State {
    pub fn reset(&mut self) {
        *self = State::default();
    }

    fn dialog_id(&self) -> &'static str {
        if self.definition.is_some() { "block" } else { "wblock" }
    }

    fn base(&self) -> Result<[f64; 2], String> {
        let coord = |s: &str| {
            let s = s.trim();
            if s.is_empty() { Some(0.0) } else { s.parse::<f64>().ok().filter(|v| v.is_finite()) }
        };
        let x = coord(&self.base_x).ok_or_else(|| crate::tl!("Invalid base X coordinate.").to_string())?;
        let y = coord(&self.base_y).ok_or_else(|| crate::tl!("Invalid base Y coordinate.").to_string())?;
        Ok([x, y])
    }
}

pub(crate) fn is_definition(id: &str) -> bool {
    matches!(id, "block" | "b" | "bmake")
}

/// Bare commands open a dialog. Parameterized calls and -BLOCK stay in the engine.
pub fn route(app: &mut CadApp, id: &str, params: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
    let create = is_definition(id);
    if (!create && !matches!(id, "wblock" | "w")) || !params.is_null() {
        return None;
    }
    let st = app.session.state().ok()?;
    app.wblock.reset();
    app.wblock.uid = Some(st.uid);
    app.wblock.picked_handles = st.shown_selection().iter().map(|h| h.hex()).collect();
    if create || !app.wblock.picked_handles.is_empty() {
        app.wblock.source = Source::Objects;
    }
    if create {
        app.wblock.definition = Some(Definition { focus_name: true, ..Default::default() });
        app.session.last_command = Some("block".into());
    }
    app.ui.dialog = Some(app.wblock.dialog_id().into());
    Some(Ok(serde_json::Value::Null))
}

/// Called every frame: if a WBLOCKPICK session just ended, take its results and reopen the dialog.
pub fn resume(app: &mut CadApp) {
    let Some(pending) = app.wblock.pending else { return };
    if app.session.running.is_some() {
        return;
    }
    let picks = app.session.wblock_picks.take();
    // Drop picks that came from a different drawing than the one the pick started in.
    let current_uid = app.session.state().ok().map(|s| s.uid);
    if current_uid != app.wblock.pick_uid {
        app.wblock.pending = None;
        app.wblock.pick_uid = None;
        return;
    }
    app.wblock.pending = None;
    app.wblock.pick_uid = None;
    match (pending, picks) {
        (Pending::Objects, Some(p)) => {
            app.wblock.picked_handles = p.handles.iter().map(|h| h.hex()).collect();
        }
        (Pending::Base, Some(p)) => {
            if let Some(base) = p.base {
                app.wblock.base_x = format!("{}", base.x);
                app.wblock.base_y = format!("{}", base.y);
            }
        }
        // ESC / cancel: don't reopen the dialog, close the whole command.
        _ => return,
    }
    app.ui.dialog = Some(app.wblock.dialog_id().into());
}

/// Start a canvas pick session, hiding the dialog.
fn start_pick(app: &mut CadApp, mode: Pending) {
    app.wblock.pending = Some(mode);
    app.wblock.error = None;
    app.wblock.pick_uid = app.session.state().ok().map(|s| s.uid);
    app.session.wblock_picks = None;
    app.ui.dialog = None;
    app.start("wblockpick");
    if app.wblock.definition.is_some() {
        app.session.last_command = Some("block".into());
    }
    if app.session.running.is_none() {
        // wblockpick failed to start: restore the dialog instead of closing silently.
        app.wblock.pending = None;
        app.wblock.pick_uid = None;
        app.ui.dialog = Some(app.wblock.dialog_id().into());
        return;
    }
    let kw = match mode {
        Pending::Objects => "Objects",
        Pending::Base => "Base",
    };
    if let Err(e) = app.session.input(cadcraft_engine::Input::Keyword(kw.into())) {
        app.session.echo(e.to_string());
    }
}

/// Whether the drawing shown now is the one the dialog was opened on.
fn on_its_drawing(app: &CadApp) -> bool {
    app.wblock.uid.is_some() && app.session.state().ok().map(|s| s.uid) == app.wblock.uid
}

/// Create a definition in this drawing. The engine owns validation, conversion and undo.
fn define(app: &mut CadApp) -> bool {
    let state = &app.wblock;
    let Some(def) = &state.definition else { return false };
    let name = state.block_name.trim().to_owned();
    if !on_its_drawing(app) || name.is_empty() || state.picked_handles.is_empty() {
        return false;
    }
    if !def.redefine && app.session.doc().is_ok_and(|d| d.block(&name).is_some()) {
        return false;
    }
    let base = match state.base() {
        Ok(base) => base,
        Err(e) => {
            app.wblock.error = Some(e);
            return false;
        }
    };
    let keep = match def.keep {
        Keep::Retain => "retain",
        Keep::Convert => "convert",
        Keep::Delete => "delete",
    };
    let edit = def.edit;
    let params = json!({"name": name, "handles": state.picked_handles, "base": base, "keep": keep, "description": def.description});
    if let Err(e) = app.run("block", params) {
        app.wblock.error = Some(e);
        return false;
    }
    if edit && let Err(e) = app.run("bedit", json!({"name": name})) {
        app.set_status(&e);
    }
    true
}

pub(crate) fn definition_dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    if !on_its_drawing(app) {
        *open = false;
        return;
    }
    let state = &mut app.wblock;
    let Some(def) = &mut state.definition else {
        *open = false;
        return;
    };
    let mut pick = None;
    let (mut ok, mut cancel) = (false, false);
    egui::Window::new(crate::tl!("Block Definition"))
        .id(egui::Id::unique("Block Definition"))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_width(416.);
            ui.horizontal(|ui| {
                let label = ui.label(crate::tl!("Block name:"));
                let name = ui.add(egui::TextEdit::singleline(&mut state.block_name).desired_width(f32::INFINITY)).labelled_by(label.id);
                if std::mem::take(&mut def.focus_name) {
                    name.request_focus();
                }
                if name.changed() {
                    def.redefine = false;
                    state.error = None;
                }
            });
            let name = state.block_name.trim();
            let exists = app.session.doc().is_ok_and(|d| d.block(name).is_some());
            if exists {
                ui.checkbox(&mut def.redefine, crate::tl!("Redefine existing block"));
            }
            ui.add_space(3.);
            ui.columns(2, |cols| {
                egui::Frame::group(cols[0].style()).show(&mut cols[0], |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(137.);
                    ui.strong(crate::tl!("Base point"));
                    if ui.button(crate::tl!("Pick point")).clicked() {
                        pick = Some(Pending::Base);
                    }
                    for (label, value) in [("X", &mut state.base_x), ("Y", &mut state.base_y)] {
                        ui.horizontal(|ui| {
                            let label = ui.label(label);
                            let field = ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY).hint_text("0")).labelled_by(label.id);
                            if field.changed() {
                                state.error = None;
                            }
                        });
                    }
                });
                egui::Frame::group(cols[1].style()).show(&mut cols[1], |ui| {
                    ui.set_width(ui.available_width());
                    ui.strong(crate::tl!("Objects"));
                    if ui.button(crate::tl!("Select objects")).clicked() {
                        pick = Some(Pending::Objects);
                    }
                    let n = state.picked_handles.len();
                    ui.label(crate::i18n::count(n as u64, "{n} object selected", "{n} objects selected"));
                    ui.radio_value(&mut def.keep, Keep::Retain, crate::tl!("Retain"));
                    ui.radio_value(&mut def.keep, Keep::Convert, crate::tl!("Convert to block"));
                    ui.radio_value(&mut def.keep, Keep::Delete, crate::tl!("Delete"));
                });
            });
            let label = ui.label(crate::tl!("Description"));
            ui.add(egui::TextEdit::singleline(&mut def.description).desired_width(f32::INFINITY)).labelled_by(label.id);
            ui.checkbox(&mut def.edit, crate::tl!("Open in Block Editor"));
            if let Some(e) = &state.error {
                ui.colored_label(Tokens::get().warn, e);
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let size = vec2(76., 24.);
                    cancel = ui.add(egui::Button::new(crate::tl!("Cancel")).min_size(size)).clicked();
                    let ready = !name.is_empty() && (!exists || def.redefine) && !state.picked_handles.is_empty();
                    ok = ui.add_enabled(ready, egui::Button::new(crate::tl!("OK")).min_size(size)).clicked();
                });
            });
        });
    if cancel || crate::dialogs::dismiss_on_escape(ctx) {
        *open = false;
    } else if let Some(mode) = pick {
        start_pick(app, mode);
    } else if ok && define(app) {
        *open = false;
    }
}

/// The Write Block window.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    // Opened by name (control channel) with no state: it belongs to the drawing shown now.
    if app.wblock.uid.is_none() {
        app.wblock.uid = app.session.state().ok().map(|s| s.uid);
    }
    // Another drawing than the one it was opened on (a file tab, OPEN, NEW): close.
    if !on_its_drawing(app) {
        app.wblock.reset();
        *open = false;
        return;
    }
    let t = Tokens::get();
    let block_names: Vec<String> = app
        .session
        .doc()
        .map(|d| {
            let mut v: Vec<String> = d.blocks.values().filter(|b| !b.anonymous && !b.name.starts_with('*')).map(|b| b.name.clone()).collect();
            v.sort_by_key(|n| n.to_ascii_lowercase());
            v
        })
        .unwrap_or_default();

    let (mut ok, mut cancel) = (false, false);
    let mut pick_objects = false;
    let mut pick_base = false;
    let mut pick_file: Option<String> = None;

    egui::Window::new(crate::tl!("Write Block"))
        .id(egui::Id::unique("Write Block"))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .min_width(420.0)
        .show(ctx, |ui| {
            ui.set_max_width(480.0);

            // ── Source ──────────────────────────────────────────────────────
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.strong(crate::tl!("Source"));
                ui.add_space(4.0);

                // Block radio + dropdown
                ui.horizontal(|ui| {
                    ui.radio_value(&mut app.wblock.source, Source::Block, crate::tl!("Block"));
                    ui.add_space(8.0);
                    ui.add_enabled_ui(app.wblock.source == Source::Block, |ui| {
                        egui::ComboBox::from_id_salt("wblock_block_name")
                            .selected_text(if app.wblock.block_name.is_empty() { crate::tl!("(select)") } else { app.wblock.block_name.as_str() })
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for n in &block_names {
                                    ui.selectable_value(&mut app.wblock.block_name, n.clone(), n);
                                }
                            });
                    });
                });

                ui.radio_value(&mut app.wblock.source, Source::EntireDrawing, crate::tl!("Entire drawing"));
                ui.radio_value(&mut app.wblock.source, Source::Objects, crate::tl!("Objects"));

                ui.add_space(4.0);

                // Objects + base point sub-section (only when Objects selected)
                ui.add_enabled_ui(app.wblock.source == Source::Objects, |ui| {
                    // Base point
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong(crate::tl!("Base point"));
                            ui.add_space(8.0);
                            if ui.small_button(crate::tl!("Pick point")).clicked() {
                                pick_base = true;
                            }
                        });
                        egui::Grid::new("wblock_base").num_columns(2).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
                            ui.label("X");
                            ui.add(egui::TextEdit::singleline(&mut app.wblock.base_x).desired_width(120.0).hint_text("0"));
                            ui.end_row();
                            ui.label("Y");
                            ui.add(egui::TextEdit::singleline(&mut app.wblock.base_y).desired_width(120.0).hint_text("0"));
                            ui.end_row();
                        });
                    });

                    // Object count + Select button
                    ui.horizontal(|ui| {
                        let n = app.wblock.picked_handles.len();
                        if n == 0 {
                            ui.colored_label(t.warn, crate::tl!("No objects selected"));
                        } else {
                            ui.label(crate::i18n::count(n as u64, "{n} object selected", "{n} objects selected"));
                        }
                        ui.add_space(8.0);
                        if ui.button(crate::tl!("Select objects")).clicked() {
                            pick_objects = true;
                        }
                    });
                });
            });

            ui.add_space(6.0);

            // ── Destination ─────────────────────────────────────────────────
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.strong(crate::tl!("Destination"));
                ui.add_space(4.0);
                ui.label(crate::tl!("File name and path"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut app.wblock.path).desired_width(330.0).hint_text(crate::tl!("/path/to/output.dxf")));
                    if ui.button("…").clicked() {
                        pick_file =
                            Some(if app.wblock.path.trim().is_empty() { "untitled.dxf".to_string() } else { app.wblock.path.trim().to_string() });
                    }
                });
            });

            if let Some(e) = &app.wblock.error {
                ui.add_space(4.0);
                ui.colored_label(t.warn, e);
            }

            ui.add_space(6.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(crate::tl!("Cancel")).clicked() {
                        cancel = true;
                    }
                    let can_ok = !app.wblock.path.is_empty()
                        && match app.wblock.source {
                            Source::Block => !app.wblock.block_name.is_empty(),
                            Source::Objects => !app.wblock.picked_handles.is_empty(),
                            Source::EntireDrawing => true,
                        };
                    if ui.add_enabled(can_ok, egui::Button::new(crate::tl!("OK"))).clicked() {
                        ok = true;
                    }
                });
            });
        });

    if crate::framework::escape_pressed(ctx) {
        cancel = true;
    }

    if let Some(name) = pick_file {
        browse(app, name);
    }

    if pick_objects {
        start_pick(app, Pending::Objects);
    } else if pick_base {
        start_pick(app, Pending::Base);
    } else if ok {
        if confirm(app) {
            *open = false;
        }
    } else if cancel {
        *open = false;
    }
}

/// The "…" button. Not `Services::pick_save` directly: on macOS a dialog run inside the frame
/// aborts the app (#1527). The path chosen fills the field and clears an earlier refusal.
fn browse(app: &mut CadApp, name: String) {
    let picked = app.pick_then(crate::Pick::Save(name), |app, path| {
        app.wblock.path = path;
        app.wblock.error = None;
        Ok(serde_json::Value::Null)
    });
    if let Some(Err(e)) = picked {
        app.wblock.error = Some(e);
    }
}

pub fn confirm(app: &mut CadApp) -> bool {
    if !on_its_drawing(app) {
        app.wblock.error = Some(crate::tl!("Write Block was opened on another drawing; open it again.").to_string());
        return false;
    }
    let path = app.wblock.path.trim().to_string();
    if path.is_empty() {
        app.wblock.error = Some(crate::tl!("A file path is required.").to_string());
        return false;
    }

    let params = match app.wblock.source {
        Source::Block => {
            let name = app.wblock.block_name.trim().to_string();
            if name.is_empty() {
                app.wblock.error = Some(crate::tl!("Select a block.").to_string());
                return false;
            }
            json!({ "path": path, "name": name })
        }
        Source::EntireDrawing => {
            json!({ "path": path, "name": "*" })
        }
        Source::Objects => {
            let base = match app.wblock.base() {
                Ok(base) => base,
                Err(e) => {
                    app.wblock.error = Some(e);
                    return false;
                }
            };
            if app.wblock.picked_handles.is_empty() {
                app.wblock.error = Some(crate::tl!("No objects selected").to_string());
                return false;
            }
            let handles: Vec<serde_json::Value> = app.wblock.picked_handles.iter().map(|h| json!(h)).collect();
            json!({ "path": path, "handles": handles, "base": base })
        }
    };

    match app.run("wblock", params) {
        Ok(v) => {
            let n = v["entities"].as_u64().unwrap_or(0);
            app.session.echo(crate::tf!(
                "{objects} written to \"{path}\".",
                objects = crate::i18n::count(n, "{n} object", "{n} objects"),
                path = path
            ));
            app.wblock.error = None;
            true
        }
        Err(e) => {
            app.wblock.error = Some(e);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use cadcraft_engine::geom::Vec2;
    use cadcraft_engine::{Input, Session};
    use serde_json::{Value, json};

    use super::*;
    use crate::Services;

    fn app_with_line() -> (CadApp, cadcraft_doc::Handle) {
        let mut s = Session::new();
        let r = s.execute("line", &json!({ "points": [[10, 20], [15, 20]] })).unwrap();
        let h = cadcraft_doc::Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
        s.set_selection(Vec::new());
        (CadApp::new(s, Services::default()), h)
    }

    #[test]
    fn block_window_accepts_a_name_and_converts_the_preselection() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;

        let (mut app, h) = app_with_line();
        app.session.set_selection(vec![h]);
        app.ui.interface_language = crate::i18n::Preference::Chinese;
        app.cmdline("B");
        let shot_dir = std::env::var_os("CRAFT_UI_SUITE_SHOTS").map(std::path::PathBuf::from);
        let mut builder = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(840., 560.));
        if shot_dir.is_some() {
            builder = builder.wgpu();
        }
        let mut window = builder.build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
        window.run_steps(5);
        window.event(egui::Event::Text("Part".into()));
        window.run_steps(3);
        assert_eq!(window.state().wblock.block_name, "Part");
        if let Some(directory) = shot_dir {
            std::fs::create_dir_all(&directory).unwrap();
            window.render().unwrap().save(directory.join("cadcraft-block-definition.png")).unwrap();
        }
        let ok = crate::i18n::with_language(window.state().language(), || crate::tl!("OK"));
        window.get_by_label(ok).click();
        window.run_steps(3);
        assert!(window.state().ui.dialog.is_none());
        assert!(window.state().session.doc().unwrap().block("Part").is_some());
    }

    #[test]
    fn block_dialog_returns_from_picks_and_creates_an_editable_block() {
        let (mut app, h) = app_with_line();
        assert_eq!(app.cmdline("B"), None);
        assert_eq!(app.ui.dialog.as_deref(), Some("block"));
        assert!(!app.session.prompting());
        app.wblock.block_name = "Part".into();
        start_pick(&mut app, Pending::Objects);
        app.session.input(Input::Pick(vec![h])).unwrap();
        app.session.input(Input::Enter).unwrap();
        resume(&mut app);
        assert_eq!(app.ui.dialog.as_deref(), Some("block"));
        start_pick(&mut app, Pending::Base);
        app.session.input(Input::Point(Vec2::new(10., 20.))).unwrap();
        resume(&mut app);
        assert_eq!(app.ui.dialog.as_deref(), Some("block"));
        assert_eq!(app.wblock.base().unwrap(), [10., 20.]);
        app.wblock.definition.as_mut().unwrap().edit = true;
        assert!(define(&mut app), "{:?}", app.wblock.error);
        assert_eq!(app.session.state().unwrap().block_editor(), Some("Part"));
    }

    #[test]
    fn block_dialog_uses_preselection_and_requires_consent_to_redefine() {
        let (mut app, h) = app_with_line();
        app.session.set_selection(vec![h]);
        app.start("block");
        assert_eq!(app.wblock.picked_handles, vec![h.hex()]);
        app.wblock.block_name = "Part".into();
        app.wblock.definition.as_mut().unwrap().keep = Keep::Retain;
        assert!(define(&mut app));
        assert!(!define(&mut app));
        app.wblock.definition.as_mut().unwrap().redefine = true;
        assert!(define(&mut app));
        app.session.new_drawing(true);
        assert!(!define(&mut app));
    }

    #[test]
    fn inline_and_dash_block_stay_on_the_command_line() {
        for line in ["-BLOCK", "B Part", "BLOCK Part"] {
            let (mut app, _) = app_with_line();
            assert_eq!(app.cmdline(line), None);
            assert_eq!(app.ui.dialog, None);
            assert!(app.session.prompting(), "{line}");
        }
    }

    #[test]
    fn typed_wblock_opens_the_dialog_but_json_calls_do_not() {
        let (mut app, _) = app_with_line();
        assert!(route(&mut app, "wblock", &json!({ "path": "x.dxf" })).is_none());
        assert_eq!(app.ui.dialog, None);
        assert!(route(&mut app, "wblock", &Value::Null).is_some());
        assert_eq!(app.ui.dialog.as_deref(), Some("wblock"));
        assert_eq!(app.wblock.source, Source::EntireDrawing);
    }

    #[test]
    fn a_selection_preselects_objects() {
        let (mut app, h) = app_with_line();
        app.session.set_selection(vec![h]);
        route(&mut app, "wblock", &Value::Null);
        assert_eq!(app.wblock.source, Source::Objects);
        assert_eq!(app.wblock.picked_handles, vec![h.hex()]);
    }

    #[test]
    fn select_objects_hides_the_dialog_and_brings_it_back_with_the_objects() {
        let (mut app, h) = app_with_line();
        route(&mut app, "wblock", &Value::Null);
        start_pick(&mut app, Pending::Objects);
        assert_eq!(app.ui.dialog, None, "hidden while picking");
        resume(&mut app);
        assert_eq!(app.ui.dialog, None, "still picking");
        app.session.input(Input::Pick(vec![h])).unwrap();
        app.session.input(Input::Enter).unwrap();
        resume(&mut app);
        assert_eq!(app.ui.dialog.as_deref(), Some("wblock"));
        assert_eq!(app.wblock.picked_handles, vec![h.hex()]);
    }

    #[test]
    fn pick_point_fills_the_base_point() {
        let (mut app, _) = app_with_line();
        route(&mut app, "wblock", &Value::Null);
        start_pick(&mut app, Pending::Base);
        app.session.input(Input::Point(Vec2::new(10.0, 5.0))).unwrap();
        resume(&mut app);
        assert_eq!(app.ui.dialog.as_deref(), Some("wblock"));
        assert_eq!((app.wblock.base_x.as_str(), app.wblock.base_y.as_str()), ("10", "5"));
    }

    #[test]
    fn the_path_chosen_fills_the_field_and_clears_an_earlier_refusal() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap();
        let services = Services { pick_save: Some(Box::new(|_: &str| Some("/tmp/chosen.dxf".to_string()))), ..Services::default() };
        let mut app = CadApp::new(s, services);
        route(&mut app, "wblock", &Value::Null);
        app.wblock.error = Some("A file dialog is already open; answer it first.".into());
        browse(&mut app, "untitled.dxf".into());
        assert_eq!(app.wblock.path, "/tmp/chosen.dxf");
        assert_eq!(app.wblock.error, None);
    }

    #[test]
    fn escape_while_picking_ends_the_command() {
        let (mut app, _) = app_with_line();
        route(&mut app, "wblock", &Value::Null);
        start_pick(&mut app, Pending::Objects);
        app.session.cancel();
        resume(&mut app);
        assert_eq!(app.ui.dialog, None);
        assert!(app.session.running.is_none());
    }
}
