//! Review exactly which external files will be shared before choosing a ZIP.
use crate::{CadApp, Pick, icons, theme::Tokens};
use egui::{Align, Button, Frame, Label, Layout, RichText, Ui, vec2};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

use cadcraft_doc::read_control::ReadControl;
use cadcraft_engine::cmd::file::archive::{self, Staged};
use std::sync::{Arc, Mutex, mpsc};

#[derive(Default)]
pub(super) struct State {
    uid: Option<u64>,
    plan: Value,
    job: Option<Job>,
    failed_copy: Option<String>,
}

struct Job {
    control: ReadControl,
    progress: Arc<Mutex<(usize, String)>>,
    result: mpsc::Receiver<cadcraft_engine::Result<Staged>>,
    path: Option<String>,
    organized: bool,
    total: Option<usize>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

fn failed(app: &mut CadApp, err: &cadcraft_engine::EngineError) -> String {
    let detail = match err {
        cadcraft_engine::EngineError::BadParams { msg, .. } => crate::i18n::t(msg).to_owned(),
        _ => CadApp::command_error(err),
    };
    let text = crate::tf!("Archive failed: {error}", error = detail);
    app.session.echo(text.clone());
    app.set_status(text.clone());
    text
}

fn start(app: &mut CadApp, args: Value) -> Result<Value, String> {
    let task = archive::prepare(&app.session, &args).map_err(|e| failed(app, &e))?;
    let control = ReadControl::new();
    let progress = Arc::new(Mutex::new((0, String::new())));
    let (tx, result) = mpsc::channel();
    let (cancel, latest) = (control.clone(), progress.clone());
    std::thread::Builder::new()
        .name("drawing-archive".into())
        .spawn(move || {
            let built = task.build(&cancel, |n, name| {
                if let Ok(mut p) = latest.lock() {
                    *p = (n, name.to_string());
                }
            });
            let _ = tx.send(built);
        })
        .map_err(|e| failed(app, &cadcraft_engine::EngineError::Other(e.to_string())))?;
    let job = Job {
        control,
        progress,
        result,
        path: args["path"].as_str().map(str::to_owned),
        organized: args["organized"] == true,
        total: args["files"].as_array().map(Vec::len),
    };
    // Keep the review in place while a changed option is being checked.
    let plan = if job.path.is_none() { std::mem::take(&mut app.archive.plan) } else { Value::Null };
    app.archive = State { uid: app.session.state().ok().map(|s| s.uid), plan, job: Some(job), failed_copy: None };
    app.ui.dialog = Some("archive".into());
    Ok(Value::Null)
}

pub(super) fn open(app: &mut CadApp) -> Result<Value, String> {
    if app.archive.job.is_some() {
        return Ok(Value::Null);
    }
    app.archive.plan = Value::Null;
    start(app, json!({}))
}

fn window<'a>(ctx: &egui::Context, open: &'a mut bool) -> egui::Window<'a> {
    egui::Window::new(crate::tl!("Archive drawing"))
        .id(egui::Id::unique("archive_drawing"))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(open)
        .collapsible(false)
        .resizable(false)
        .frame(Frame::window(&ctx.global_style()).inner_margin(egui::Margin::symmetric(18, 10)))
}

fn progress(ui: &mut Ui, job: &Job) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.strong(if job.path.is_some() { crate::tl!("Creating ZIP...") } else { crate::tl!("Checking archive files...") });
    });
    if let Ok(p) = job.progress.try_lock()
        && p.0 > 0
    {
        if let Some(total) = job.total.filter(|n| *n > 0) {
            ui.add(egui::ProgressBar::new((p.0 - 1) as f32 / total as f32).text(format!("{} / {total}", p.0)));
        }
        ui.add(Label::new(format!("{} · {}", p.0, p.1)).truncate()).on_hover_text(&p.1);
    }
}

fn poll(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Some(job) = app.archive.job.as_ref() else { return };
    // Process cancellation before accepting a completed temporary ZIP, even
    // if the worker finished during this very frame.
    if !*open {
        app.archive = State::default();
        app.set_status(crate::tl!("Archive cancelled."));
        return;
    }
    let built = match job.result.try_recv() {
        Err(mpsc::TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
            return;
        }
        Err(mpsc::TryRecvError::Disconnected) => Err(cadcraft_engine::EngineError::Other(crate::tl!("Archive worker stopped.").into())),
        Ok(result) => result,
    };
    let result = built.and_then(|staged| staged.finish(&app.session));
    let Some(job) = app.archive.job.take() else { return };
    match result {
        Ok(plan) => {
            if let Some(path) = &job.path {
                let msg = crate::tf!("Archive created: {path}", path = path);
                app.session.echo(msg.clone());
                app.set_status(msg);
                *open = false;
            } else {
                app.archive.plan = plan;
                ctx.request_repaint();
            }
        }
        Err(err) => {
            if job.organized
                && job.path.is_some()
                && let Some(detail) = archive::copy_failure(&err)
            {
                app.archive.failed_copy = Some(detail.to_owned());
                ctx.request_repaint();
            } else {
                failed(app, &err);
                *open = false;
            }
        }
    }
}

// Keep canonical paths for approval. Only hide the Windows drive prefix in labels.
fn display_path(path: &str) -> &str {
    #[cfg(windows)]
    if let Some(drive) = path.strip_prefix(r"\\?\")
        && drive.as_bytes().get(1) == Some(&b':')
    {
        return drive;
    }
    path
}

fn paths<'a>(plan: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    plan[key].as_array().into_iter().flatten().filter_map(Value::as_str)
}

fn options(ui: &mut Ui, shx: &mut bool, plots: &mut bool, system: &mut bool) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 18.;
        ui.strong(crate::tl!("Support files"));
        ui.checkbox(shx, crate::tl!("SHX fonts"));
        ui.checkbox(plots, crate::tl!("Plot styles and PC3"));
        ui.checkbox(system, crate::tl!("System fonts"));
    });
    if *shx || *system {
        ui.colored_label(Tokens::get().text_dim, crate::tl!("Include only fonts you are licensed to share."));
    }
}

// Show the file name first. A directory relative to the host is usually enough
// to distinguish two sources; keep the exact source available for review.
fn file_row(ui: &mut Ui, path: &str, root: &str, selection: Option<&mut bool>) -> bool {
    let t = Tokens::get();
    let source = display_path(path);
    let name = Path::new(source).file_name().and_then(|s| s.to_str()).unwrap_or(source);
    let dir = Path::new(source).parent();
    let base = Path::new(display_path(root)).parent();
    let folder = match (dir, base) {
        (Some(parent), Some(host)) if parent == host => crate::tl!("Drawing folder"),
        (Some(parent), Some(host)) => parent.strip_prefix(host).unwrap_or(parent).to_str().unwrap_or(source),
        _ => source,
    };
    let data = selection.is_some();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.;
        let (rect, _) = ui.allocate_exact_size(vec2(21., 21.), egui::Sense::hover());
        let icon = if data {
            icons::Icon::Table
        } else if path == root {
            icons::Icon::New
        } else {
            icons::Icon::Attach
        };
        icons::paint(ui.painter(), rect, icon, false);
        let width = (ui.available_width() - 134.).max(60.);
        ui.allocate_ui_with_layout(vec2(width, 34.), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 1.;
            ui.add(Label::new(RichText::new(name).strong().size(14.)).truncate()).on_hover_text(source);
            ui.add(Label::new(RichText::new(folder).color(t.text_faint).size(12.)).truncate()).on_hover_text(source);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(checked) = selection {
                changed = ui.checkbox(checked, crate::tl!("Include table data")).on_hover_text(source).changed();
            } else {
                ui.colored_label(t.text_dim, if path == root { crate::tl!("Main drawing") } else { crate::tl!("Referenced file") });
            }
        });
    });
    changed
}

fn manifest<'a>(ui: &mut Ui, plan: &'a Value, root: &str, selected: &BTreeSet<&str>) -> Option<&'a str> {
    let t = Tokens::get();
    let mut toggled = None;
    ui.horizontal(|ui| {
        ui.strong(crate::tl!("Archive contents"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let count = plan["files"].as_array().map_or(0, Vec::len);
            ui.colored_label(t.text_dim, crate::tf!("Files included: {count}", count = count));
        });
    });
    ui.add_space(2.);
    Frame::new().fill(t.list_bg).stroke((1., t.border)).corner_radius(5.).inner_margin(egui::Margin::symmetric(12, 9)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.;
        if paths(plan, "files").any(|path| path == root) {
            file_row(ui, root, root, None);
        }
        for path in paths(plan, "availableDataLinks") {
            ui.separator();
            let mut checked = selected.contains(path);
            if file_row(ui, path, root, Some(&mut checked)) {
                toggled = Some(path);
            }
        }
        for path in paths(plan, "files").filter(|&p| p != root && !selected.contains(p)) {
            ui.separator();
            file_row(ui, path, root, None);
        }
    });
    if let Some(list) = plan["omittedDataLinks"].as_array().filter(|v| !v.is_empty()) {
        ui.collapsing(crate::tf!("Excluded data links: {count}", count = list.len()), |ui| {
            ui.colored_label(t.text_dim, crate::tl!("Data links not included (unselected, missing or unsupported):"));
            for path in paths(plan, "omittedDataLinks") {
                ui.label(path);
            }
        });
    }
    if paths(plan, "missing").next().is_some() {
        ui.colored_label(t.warn, crate::tl!("Missing support files (listed in report only):"));
        for path in paths(plan, "missing") {
            ui.label(path);
        }
    }
    toggled
}

fn instructions(ui: &mut Ui, plan: &Value, failed_copy: Option<&str>, organized: &mut bool) {
    let t = Tokens::get();
    if plan["unsupportedVersion"] == true || failed_copy.is_some() || !*organized {
        if let Some(detail) = failed_copy {
            ui.colored_label(t.warn, crate::tl!("The modified copy could not be verified. No ZIP was created."));
            ui.add(Label::new(detail).truncate()).on_hover_text(detail);
        } else if *organized {
            ui.colored_label(t.warn, crate::tl!("This drawing version does not support updating reference paths."));
        }
        let mut unchanged = !*organized;
        ui.checkbox(&mut unchanged, crate::tl!("Pack original files without updating paths"));
        *organized = !unchanged;
        ui.colored_label(t.text_dim, crate::tl!("All files go in one folder. You may need to relink them after extraction."));
    } else {
        ui.colored_label(t.text_dim, crate::tl!("Files are grouped by type. Only the copies use relative paths. Your drawings stay unchanged."));
    }
    ui.add_space(6.);
    if paths(plan, "issues").next().is_some() {
        if plan["unsupportedVersion"] != true {
            ui.colored_label(ui.visuals().error_fg_color, crate::tl!("Resolve missing, unsupported or conflicting references before archiving:"));
        }
        for path in paths(plan, "issues") {
            ui.label(display_path(path));
        }
    }
}

pub(super) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    if crate::dialogs::dismiss_on_escape(ctx) || app.archive.uid != app.session.state().ok().map(|s| s.uid) {
        *open = false;
    }
    let width = (ctx.content_rect().width() - 62.).clamp(280., 520.);
    let plan = &app.archive.plan;
    let exporting = app.archive.job.as_ref().is_some_and(|j| j.path.is_some());
    let Some(root) = plan["root"].as_str().filter(|_| !exporting) else {
        let Some(job) = &app.archive.job else {
            *open = false;
            return;
        };
        let mut cancel = false;
        window(ctx, open).show(ctx, |ui| {
            ui.set_width(width);
            progress(ui, job);
            ui.add_space(8.);
            ui.allocate_ui_with_layout(vec2(width, 30.), Layout::right_to_left(Align::Center), |ui| {
                cancel = ui.add(Button::new(crate::tl!("Cancel")).min_size(vec2(82., 30.))).clicked();
            });
        });
        *open &= !cancel;
        poll(app, ctx, open);
        return;
    };
    let t = Tokens::get();
    let blocked = paths(plan, "issues").next().is_some() || app.archive.failed_copy.is_some();
    let refreshing = app.archive.job.is_some();
    let mut organized = plan["organized"].as_bool().unwrap_or(true);
    let mut shx = plan["shx"].as_bool().unwrap_or(true);
    let mut system = plan["systemFonts"].as_bool().unwrap_or(false);
    let mut plots = plan["plotStyles"].as_bool().unwrap_or(true);
    let mut data_links = paths(plan, "dataLinks").collect();
    let mut toggled = None;
    let before = (organized, shx, system, plots);
    let mut save = false;
    let mut cancel = false;
    window(ctx, open).show(ctx, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(10., 6.);
        ui.add_space(5.);
        egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 158.).clamp(100., 460.)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if refreshing {
                ui.disable();
            }
            instructions(ui, plan, app.archive.failed_copy.as_deref(), &mut organized);
            toggled = manifest(ui, plan, root, &data_links);
            ui.add_space(8.);
            options(ui, &mut shx, &mut plots, &mut system);
        });
        ui.add_space(4.);
        ui.separator();
        ui.add_space(4.);
        ui.allocate_ui_with_layout(vec2(width, 32.), Layout::right_to_left(Align::Center), |ui| {
            let create =
                Button::new(RichText::new(crate::tl!("Create ZIP...")).color(Tokens::DARK.paper).strong()).min_size(vec2(124., 32.)).fill(t.accent);
            save = ui.add_enabled(!blocked && !refreshing, create).clicked();
            cancel = ui.add(Button::new(crate::tl!("Cancel")).min_size(vec2(82., 32.))).clicked();
            if refreshing {
                ui.spinner();
            }
        });
        ui.add_space(4.);
    });
    *open &= !cancel;
    if refreshing {
        poll(app, ctx, open);
        return;
    }
    let changed = toggled.is_some() || before != (organized, shx, system, plots);
    if !*open || (!changed && !save) {
        return;
    }
    if let Some(path) = toggled
        && !data_links.remove(path)
    {
        data_links.insert(path);
    }
    let settings = json!({"organized":organized,"shx":shx,"systemFonts":system,"plotStyles":plots,"dataLinks":data_links});
    if changed {
        let _ = start(app, settings);
        return;
    }
    if save {
        let stem = Path::new(root).file_stem().and_then(|s| s.to_str()).unwrap_or("drawing");
        // A deferred file picker can outlive the dialog. Retain the reviewed
        // list so a verification failure can return to it without publishing.
        let pick = Pick::Save(format!("{stem}.zip"));
        let reviewed = std::mem::take(&mut app.archive.plan);
        *open = false;
        let _ = app.pick_then(pick, move |app, mut path| {
            if !path.to_ascii_lowercase().ends_with(".zip") {
                path.push_str(".zip");
            }
            if Path::new(&path).exists() {
                let msg = crate::tl!("Archive already exists. Choose a new file name.").to_string();
                app.session.echo(msg.clone());
                app.set_status(msg.clone());
                return Err(msg);
            }
            let mut request = settings;
            request["path"] = json!(path);
            request["files"] = reviewed["files"].clone();
            request["snapshot"] = reviewed["snapshot"].clone();
            let result = start(app, request)?;
            app.archive.plan = reviewed;
            Ok(result)
        });
        *open = app.archive.job.is_some();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_dialog_cancels_an_active_zip_job() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let control = ReadControl::new();
        let (_sender, result) = mpsc::channel();
        app.archive.uid = app.session.state().ok().map(|s| s.uid);
        app.archive.job = Some(Job {
            control: control.clone(),
            progress: Arc::new(Mutex::new((1, "host.dxf".into()))),
            result,
            path: Some("archive.zip".into()),
            organized: true,
            total: Some(2),
        });
        app.ui.dialog = Some("archive".into());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        ctx.run_ui(egui::RawInput::default(), |ui| crate::dialogs::show(&mut app, ui.ctx())).textures_delta.clear();
        assert!(!control.cancelled());
        app.close_dialog = crate::dialogs::Close::Now;
        ctx.run_ui(egui::RawInput::default(), |ui| crate::dialogs::show(&mut app, ui.ctx())).textures_delta.clear();
        assert!(control.cancelled());
        assert!(app.ui.dialog.is_none());
        assert!(app.archive.job.is_none());
    }

    #[test]
    fn archive_command_requires_save_and_review_shows_conflicts() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.cmdline("ARCHIVE");
        assert!(app.status.is_some());
        assert!(app.ui.dialog.is_none());
        app.archive.uid = app.session.state().ok().map(|s| s.uid);
        app.archive.plan = json!({"root":"host.dwg","files":["host.dwg"],"issues":["host.dwg → site.png"]});
        app.ui.dialog = Some("archive".into());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| crate::dialogs::show(&mut app, ui.ctx()));
        output.textures_delta.clear();
        assert_eq!(app.ui.dialog.as_deref(), Some("archive"));
        assert!(!output.shapes.is_empty());
    }
}
