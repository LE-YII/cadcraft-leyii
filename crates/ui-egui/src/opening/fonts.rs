//! Check the style table on the open worker. Only enumerate possible replacements
//! when the user explicitly requests them.
use crate::{CadApp, theme::Tokens};
use cadcraft_doc::{TextStyle, read_control::ReadControl};
use cadcraft_fonts::{BUILTIN_FONT, TextFont, shx, substitution, ttf};
use egui::{Align, Button, RichText, Stroke, Ui, vec2};
use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

// A style can be missing either half of an SHX pair, or both. Ask only once
// for a shared file, at the first style that needs it.
#[derive(Default)]
struct Step {
    style: String,
    names: [String; 2],
    missing: [bool; 2],
}

impl Step {
    fn editable(&self, role: usize) -> bool {
        // A shared missing main font may have been assigned an outline face
        // earlier. Let the user switch it back when pairing a new big font.
        self.missing[role] || (role == 0 && self.missing[1] && substitution::get(&self.names[0], false).is_some_and(|s| ttf::find(&s).is_some()))
    }
}

#[derive(Default)]
pub(crate) struct Report {
    steps: VecDeque<Step>,
    count: usize,
    shx_only: bool,
    editor: Option<Editor>,
    remember: bool,
    partial: bool,
}

pub(super) fn check<'a>(styles: impl Iterator<Item = &'a TextStyle>, control: &ReadControl) -> Report {
    let mut report = Report { shx_only: true, ..Default::default() };
    let mut seen = BTreeSet::new();
    for (i, style) in styles.enumerate() {
        if control.cancelled() {
            return Report::default();
        }
        if i >= 256 {
            report.partial = true;
            break;
        }
        if style.font.len() > 1024 || style.big_font.len() > 1024 {
            report.partial = true;
            continue;
        }
        let mut step = Step { names: [style.font.clone(), style.big_font.clone()], ..Default::default() };
        TextFont::resolve_reporting(&style.font, &style.big_font, style.vertical, |name, _, big| {
            let mut key = name.to_ascii_lowercase();
            let stroke = big || !style.big_font.trim().is_empty() || matches!(key.as_str(), "txt" | "simplex" | "romans");
            if stroke && !key.contains(['.', ' ']) {
                key.push_str(".shx");
            }
            let role = usize::from(big);
            step.missing[role] = seen.insert((big, key.clone()));
            report.shx_only &= key.ends_with(".shx");
            step.names[role] = key;
        });
        if step.missing.contains(&true) {
            step.style = style.name.chars().filter(|c| !c.is_control()).take(96).collect();
            report.steps.push_back(step);
        }
    }
    report.count = seen.len();
    report
}

#[derive(Default)]
pub(crate) struct Notices {
    queue: VecDeque<(u64, Report)>,
    pub(super) quiet: bool,
    auto_choose: bool,
}

impl Notices {
    pub(crate) fn add(&mut self, uid: u64, report: Report) {
        if !self.quiet && !report.steps.is_empty() && self.queue.len() < 32 {
            self.queue.push_back((uid, report));
        }
    }
    pub(crate) fn pending(&self) -> bool {
        !self.queue.is_empty()
    }
}

#[derive(Default)]
struct Editor {
    fonts: [Vec<String>; 2],
    pending: VecDeque<String>,
    outlines: Vec<String>,
    choices: [Option<String>; 2],
    picked: [Option<(String, Arc<shx::ShxFont>)>; 2],
    filter: String,
    error: Option<String>,
    help: bool,
}

fn substitution_error(error: substitution::Error) -> String {
    match error {
        substitution::Error::Conflict(name) => {
            crate::tf!("A different SHX file already uses {name}. Rename the selected file or choose another.", name = name)
        }
        substitution::Error::Changed => crate::tl!("The font list changed. Please try again.").into(),
        substitution::Error::Invalid => crate::tl!("This font cannot be used for the selected font type.").into(),
        substitution::Error::Limit => crate::tl!("The session font substitution limit was reached.").into(),
    }
}

impl Editor {
    fn new() -> Self {
        let outlines = ttf::installed().into_iter().map(|f| f.name).collect();
        Self { fonts: [vec![BUILTIN_FONT.to_owned()], Vec::new()], outlines, pending: shx::installed().into(), ..Default::default() }
    }

    // Classify a few files per frame, rather than parsing a whole font folder
    // on OPEN or offering shape files and incompatible fonts in both lists.
    fn scan(&mut self, ctx: &egui::Context) {
        for _ in 0..4 {
            let Some(stem) = self.pending.pop_front() else { return };
            let name = format!("{stem}.shx");
            if let Some(face) = shx::find(&name).filter(|f| f.is_font()) {
                let role = usize::from(face.kind() == shx::ShxKind::BigFont);
                if !self.fonts[role].iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                    self.fonts[role].push(name);
                }
            }
        }
        if !self.pending.is_empty() {
            ctx.request_repaint();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn browse(&mut self, step: &Step, path: &std::path::Path) -> Result<(), String> {
        let invalid = || crate::tl!("This font cannot be used for the selected font type.").to_owned();
        let name = path.file_name().and_then(|n| n.to_str()).filter(|n| n.to_ascii_lowercase().ends_with(".shx")).ok_or_else(invalid)?;
        let bytes = cadcraft_engine::capped_read::read_capped(path, 16 << 20).map_err(|e| e.to_string())?;
        let font = shx::ShxFont::parse(&bytes).map_err(|_| invalid())?;
        let role = usize::from(font.kind() == shx::ShxKind::BigFont);
        if !font.is_font() || !step.editable(role) {
            return Err(invalid());
        }
        // A basename alone does not identify a file. Keep the parsed selection
        // until OK, when another open may have changed the search folders.
        if shx::find(name).is_some_and(|existing| !existing.same_file(&font))
            || self.picked[1 - role].as_ref().is_some_and(|(other, _)| other.eq_ignore_ascii_case(name))
        {
            return Err(substitution_error(substitution::Error::Conflict(name.to_owned())));
        }
        self.picked[role] = Some((name.to_owned(), Arc::new(font)));
        self.choices[role] = Some(name.to_owned());
        self.filter.clear();
        Ok(())
    }

    fn apply(&mut self, step: &Step) -> Result<(), String> {
        let [main, big] = &step.names;
        let current_main = self.choices[0].clone().or_else(|| substitution::get(main, false));
        let alt = ttf::font_alt();
        let fallback = alt.split_once(',').map(|(_, b)| b.trim());
        let current_big = self.choices[1].clone().or_else(|| substitution::get(big, true));
        if !big.is_empty()
            && current_main.as_deref().is_some_and(|name| ttf::find(name).is_some())
            && (self.choices[1].is_some() || shx::find(big).is_some() || current_big.as_deref().or(fallback).is_some_and(|n| shx::find(n).is_some()))
        {
            return Err(crate::tf!("Choose an SHX main font for {name} to retain its big font.", name = main));
        }
        let edits = self.choices.iter().enumerate().filter_map(|(role, choice)| {
            let name = choice.as_deref()?;
            let picked = self.picked[role].as_ref().filter(|(file, _)| file == name).map(|(_, font)| font);
            Some((step.names[role].as_str(), role == 1, name, picked))
        });
        substitution::apply_with_fonts(edits).map_err(substitution_error)?;
        for (role, file) in self.picked.iter().enumerate() {
            if let Some((name, _)) = file
                && self.choices[role].as_ref() == Some(name)
                && !self.fonts[role].iter().any(|n| n.eq_ignore_ascii_case(name))
            {
                self.fonts[role].insert(0, name.clone());
            }
        }
        self.clear();
        Ok(())
    }

    fn clear(&mut self) {
        self.choices = [None, None];
        self.picked = [None, None];
        self.filter.clear();
        self.error = None;
    }
}

// A command link has one focus/click target for both the heading and explanation.
fn command_link(ui: &mut Ui, title: &str, detail: Option<&str>, primary: bool) -> bool {
    let t = Tokens::get();
    let w = ui.available_width();
    let layout = |label: &str, size, color| ui.painter().layout(label.to_owned(), egui::FontId::proportional(size), color, (w - 48.).max(60.));
    let heading = layout(title, 17., t.icon_accent);
    let note = detail.map(|s| layout(s, 13., t.text_dim));
    let height = heading.size().y + note.as_ref().map_or(0., |n| n.size().y + 3.) + 20.;
    let (r, response) = ui.allocate_exact_size(vec2(w, height), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let hot = response.hovered() || response.has_focus();
    let painter = ui.painter();
    if hot || primary {
        painter.rect(
            r,
            2.,
            if hot { t.control_hover } else { t.panel },
            Stroke::new(1., if hot { t.accent } else { t.icon_accent.gamma_multiply(0.55) }),
            egui::StrokeKind::Inside,
        );
    }
    let pos = r.min + vec2(36., 10.);
    painter.arrow(r.min + vec2(10., 20.), vec2(16., 0.), Stroke::new(1.6, t.icon_accent));
    if let Some(note) = note {
        painter.galley(pos + vec2(0., heading.size().y + 3.), note, t.text_dim);
    }
    painter.galley(pos, heading, t.icon_accent);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn header(ui: &mut Ui, title: &str) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(19., 19.), egui::Sense::hover());
        crate::icons::paint(ui.painter(), r, crate::icons::Icon::Text, false);
        ui.allocate_ui_with_layout(vec2((ui.available_width() - 35.).max(30.), 22.), egui::Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(title).size(14.).strong()).truncate()).on_hover_text(title);
        });
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            close = ui.add(Button::new("×").frame(false).min_size(vec2(24., 22.))).on_hover_text(crate::tl!("Close")).clicked();
        });
    });
    ui.separator();
    close || crate::framework::escape_pressed(ui.ctx())
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    None,
    Choose,
    Ignore,
    Dismiss,
    Paths,
    Back,
    Next,
    Browse,
}

fn paths(ui: &mut Ui) -> bool {
    !cfg!(target_arch = "wasm32") && ui.link(crate::tl!("Font search folders")).clicked()
}

fn prompt(ui: &mut Ui, title: &str, report: &mut Report) -> Action {
    let shx = report.shx_only;
    if header(ui, if shx { crate::tl!("Missing SHX files") } else { crate::tl!("Missing fonts") }) {
        return Action::Dismiss;
    }
    ui.add_space(6.);
    let heading = if shx {
        crate::tl!("One or more SHX files are missing. What would you like to do?")
    } else {
        crate::tl!("One or more fonts are missing. What would you like to do?")
    };
    ui.label(RichText::new(heading).size(18.).color(Tokens::get().icon_accent));
    ui.add_space(8.);
    ui.label(if shx {
        crate::tl!("SHX files define text and symbols. They may not have been sent with the drawing, or may have been moved, renamed or deleted.")
    } else {
        crate::tl!("Some fonts used by this drawing could not be found. They may not be installed or may be outside the font search folders.")
    });
    ui.add_space(6.);
    let count =
        if shx { crate::tf!("Missing SHX files: {count}", count = report.count) } else { crate::tf!("Missing fonts: {count}", count = report.count) };
    ui.label(count).on_hover_text(title);
    if report.partial {
        ui.label(crate::tl!("Only part of the style table was checked."));
    }
    ui.add_space(6.);
    let choose = if shx { crate::tl!("Specify a replacement for each SHX file") } else { crate::tl!("Specify replacement fonts") };
    let ignore = if shx { crate::tl!("Ignore missing SHX files and continue") } else { crate::tl!("Ignore missing fonts and continue") };
    if command_link(ui, choose, None, true) {
        return Action::Choose;
    }
    if command_link(ui, ignore, Some(crate::tl!("Use current fallbacks. Text appearance and spacing may differ.")), false) {
        return Action::Ignore;
    }
    ui.add_space(3.);
    ui.separator();
    let mut action = Action::None;
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut report.remember, crate::tl!("Always use my choice this session"));
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if paths(ui) {
                action = Action::Paths;
            }
        });
    });
    action
}

fn font_list(ui: &mut Ui, step: &Step, editor: &mut Editor, role: usize, search: &str, height: f32) {
    let t = Tokens::get();
    let big = role == 1;
    let name = &step.names[role];
    let active = step.editable(role);
    let current = substitution::get(name, big);
    let selected = editor.choices[role].as_ref().or(current.as_ref());
    let mut choice = None;
    let picked = editor.picked[role].as_ref().map(|(name, _)| name);
    let paired = !step.names[1].is_empty() && (!step.missing[1] || editor.choices[1].is_some());
    let outlines = if big || paired { &[][..] } else { editor.outlines.as_slice() };
    let fonts: Vec<_> = picked
        .into_iter()
        .chain(editor.fonts[role].iter().filter(|n| !picked.is_some_and(|p| p.eq_ignore_ascii_case(n))))
        .chain(outlines)
        .filter(|n| search.is_empty() || n.to_lowercase().contains(search))
        .collect();
    let width = ui.available_width();
    ui.label(if big {
        crate::tl!("Big font:")
    } else if name.ends_with(".shx") && !outlines.is_empty() {
        crate::tl!("SHX / system font:")
    } else if name.ends_with(".shx") {
        crate::tl!("SHX font:")
    } else {
        crate::tl!("Font:")
    });
    egui::Frame::new().inner_margin(3).fill(t.field).stroke(Stroke::new(1., t.border)).show(ui, |ui| {
        ui.set_width((width - 8.).max(24.));
        ui.set_height(height);
        ui.spacing_mut().item_spacing.y = 1.;
        if !active {
            let original = current.as_deref().unwrap_or(name);
            ui.add(egui::Label::new(RichText::new(if original.is_empty() { crate::tl!("None") } else { original }).color(t.text_dim)).truncate())
                .on_hover_text(original);
        } else if fonts.is_empty() {
            let msg = if !editor.pending.is_empty() {
                crate::tl!("Scanning fonts…")
            } else if big && search.is_empty() {
                crate::tl!("No big fonts found. Browse for an SHX file.")
            } else {
                crate::tl!("No matching fonts.")
            };
            ui.label(RichText::new(msg).color(t.text_dim));
        } else {
            egui::ScrollArea::vertical().id_salt((role, name, search, picked)).auto_shrink([false, false]).max_height(height).show_rows(
                ui,
                20.,
                fonts.len(),
                |ui, range| {
                    for font in fonts.get(range).unwrap_or_default() {
                        let active = selected.is_some_and(|s| s.eq_ignore_ascii_case(font));
                        if ui
                            .add_sized(vec2(ui.available_width(), 20.), Button::selectable(active, (font.as_str(), egui::Atom::grow())).truncate())
                            .on_hover_text(font.as_str())
                            .clicked()
                        {
                            choice = Some((*font).clone());
                        }
                    }
                },
            );
        }
    });
    if let Some(font) = choice {
        if font != BUILTIN_FONT && !font.to_ascii_lowercase().ends_with(".shx") && ttf::find(&font).is_none() {
            editor.error = Some(crate::tl!("This font cannot be used for the selected font type.").into());
        } else {
            editor.choices[role] = Some(font);
            editor.error = None;
        }
    }
}

fn picker(ui: &mut Ui, report: &mut Report, browse: bool) -> Action {
    let (Some(editor), Some(step)) = (report.editor.as_mut(), report.steps.front()) else { return Action::Dismiss };
    let t = Tokens::get();
    let title = crate::tf!("Specify font for style {name}", name = &step.style);
    if header(ui, &title) {
        return Action::Dismiss;
    }
    editor.scan(ui.ctx());
    let height = (ui.ctx().content_rect().height() - 240.).clamp(84., 126.);
    let mut action = Action::None;
    let search = editor.filter.trim().to_lowercase();
    let width = (ui.available_width() - 112.).max(150.);
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(width, height + 34.), |ui| {
            let main = (width - 10.) * 0.56;
            ui.horizontal_top(|ui| {
                for (role, w) in [(0, main), (1, width - main - 8.)] {
                    ui.allocate_ui_with_layout(vec2(w, height + 31.), egui::Layout::top_down(Align::Min), |ui| {
                        ui.set_width(w);
                        font_list(ui, step, editor, role, &search, height);
                    });
                }
            });
        });
        ui.vertical(|ui| {
            ui.add_space(19.);
            let size = vec2(ui.available_width(), 25.);
            if ui.add_sized(size, Button::new(crate::tl!("OK")).stroke(Stroke::new(1., t.icon_accent))).clicked() {
                match editor.apply(step) {
                    Ok(()) => action = Action::Next,
                    Err(msg) => editor.error = Some(msg),
                }
            }
            if ui.add_sized(size, Button::new(crate::tl!("Cancel"))).clicked() {
                action = Action::Back;
            }
            if ui.add_sized(size, Button::new(crate::tl!("Help"))).clicked() {
                editor.help = !editor.help;
            }
            if browse {
                ui.add_space(9.);
                if ui.add_sized(size, Button::new(crate::tl!("Browse…"))).clicked() {
                    action = Action::Browse;
                }
            }
        });
    });
    let names = step.names.iter().zip(step.missing).filter_map(|(n, missing)| missing.then_some(n.as_str())).collect::<Vec<_>>().join(", ");
    let label = crate::tf!("Font not found: {name}", name = names);
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 146.).max(90.);
        ui.allocate_ui_with_layout(vec2(width, 22.), egui::Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(&label).truncate()).on_hover_text(&label);
        });
        ui.add(egui::TextEdit::singleline(&mut editor.filter).desired_width(135.).hint_text(crate::tl!("Search available fonts")));
    });
    if let Some(msg) = &editor.error {
        ui.colored_label(t.icon_point, msg);
    }
    if editor.help {
        ui.label(crate::tl!("Select a replacement for each missing font. Unselected fonts keep their current fallback. OK confirms this style and moves to the next one."));
        ui.label(crate::tl!("Replacements apply to matching missing fonts for this session. Drawing styles are not changed."));
        if paths(ui) {
            action = Action::Paths;
        }
    }
    action
}

pub(crate) fn show(app: &mut CadApp, ctx: &egui::Context) {
    let browse = app.services.pick_shx.is_some();
    let waiting = app.pending_pick.is_some();
    let notices = &mut app.opening.fonts;
    notices.queue.retain(|(uid, _)| app.session.docs.iter().any(|d| d.uid == *uid));
    let Some((uid, report)) = notices.queue.front_mut() else { return };
    let uid = *uid;
    let Some(doc) = app.session.docs.iter().find(|d| d.uid == uid) else { return };
    if notices.auto_choose && report.editor.is_none() {
        report.editor = Some(Editor::new());
    }
    let editing = report.editor.is_some();
    let id = egui::Id::unique("cc_font_notice").with(editing);
    let action = crate::modal::instant(ctx, id)
        .frame(egui::Frame::window(&ctx.global_style()).inner_margin(13))
        .show(ctx, |ui| {
            if waiting {
                ui.disable();
            }
            ui.set_width((ctx.content_rect().width() - 55.).clamp(275., if editing { 490. } else { 460. }));
            if editing { picker(ui, report, browse) } else { prompt(ui, &doc.title, report) }
        })
        .inner;
    if waiting {
        return;
    }
    match action {
        Action::None => return,
        Action::Choose => {
            notices.auto_choose = report.remember;
            report.editor = Some(Editor::new());
        }
        Action::Back => {
            notices.auto_choose = false;
            report.editor = None;
        }
        Action::Next => {
            if let Some(step) = report.steps.pop_front() {
                report.count = report.count.saturating_sub(step.missing.iter().filter(|m| **m).count());
            }
            if report.steps.is_empty() {
                notices.queue.pop_front();
            }
        }
        Action::Browse => {
            #[cfg(not(target_arch = "wasm32"))]
            let _ = app.pick_for(
                crate::Pick::Shx,
                false,
                Box::new(move |app, path| {
                    if let Some((id, report)) = app.opening.fonts.queue.front_mut()
                        && *id == uid
                        && let (Some(editor), Some(step)) = (report.editor.as_mut(), report.steps.front())
                    {
                        editor.error = editor.browse(step, std::path::Path::new(&path)).err();
                    }
                    Ok(serde_json::Value::Null)
                }),
            );
        }
        Action::Ignore | Action::Dismiss | Action::Paths => {
            if action == Action::Ignore && report.remember {
                notices.quiet = true;
                notices.queue.clear();
            } else {
                notices.queue.pop_front();
            }
            if action == Action::Paths {
                app.ui.dialog = Some("options:paths".into());
            }
        }
    }
    ctx.request_repaint();
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn browsed_big_font_is_staged_until_confirmed() {
        let path = std::env::temp_dir().join(format!("cc-test-picked-big-{}.shx", std::process::id()));
        let source = "*BIGFONT 2,1,081,09F\n*0,4,cadcraft big\n8,0,0,0\n*082A0,7,square\n1,080,084,088,08C,2,080,0\n";
        let bytes = shx::compile(source).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let mut step = Step { names: [BUILTIN_FONT.into(), "cc-missing-big-browse.shx".into()], missing: [true, false], ..Default::default() };
        let mut editor = Editor::default();
        assert!(editor.browse(&step, &path).is_err());
        step.missing = [false, true];
        editor.browse(&step, &path).unwrap();
        let _ = std::fs::remove_file(&path);
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(shx::find(name).is_none());
        assert_eq!(editor.choices[1].as_deref(), Some(name));
        editor.apply(&step).unwrap();
        assert_eq!(substitution::get(&step.names[1], true).as_deref(), Some(name));
        let original = shx::find(name).unwrap();
        assert!(substitution::apply([(step.names[1].as_str(), true, "")].into_iter()));
        std::fs::write(&path, &bytes).unwrap();
        editor.browse(&step, &path).unwrap();
        editor.apply(&step).unwrap();
        assert!(Arc::ptr_eq(&original, &shx::find(name).unwrap()), "reuse identical files");
        assert_eq!(editor.fonts[1].len(), 1);
        let different = shx::compile(&source.replace("cadcraft big", "different big")).unwrap();
        std::fs::write(&path, &different).unwrap();
        assert!(editor.browse(&step, &path).is_err());
        assert!(editor.choices[1].is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(substitution::apply([(step.names[1].as_str(), true, "")].into_iter()));

        // The name can also become occupied between Browse and OK.
        editor.choices[1] = Some(name.into());
        editor.picked[1] = Some((name.into(), Arc::new(shx::ShxFont::parse(&different).unwrap())));
        assert!(editor.apply(&step).is_err());
        assert!(editor.picked[1].is_some());
        assert_eq!(substitution::get(&step.names[1], true), None);
        assert!(Arc::ptr_eq(&original, &shx::find(name).unwrap()));
    }

    #[test]
    fn only_missing_fonts_are_grouped_by_role_and_style() {
        let ctrl = ReadControl::new();
        let standard = TextStyle::default();
        assert!(check([&standard].into_iter(), &ctrl).steps.is_empty());
        let a = TextStyle { name: "A".into(), font: "CC-test-absent".into(), big_font: "CC-test-big".into(), ..Default::default() };
        let b = TextStyle { name: "B".into(), font: "cc-test-absent.shx".into(), big_font: "cc-test-big.SHX".into(), ..Default::default() };
        let c = TextStyle { name: "C".into(), font: "cc-test-absent.shx".into(), big_font: "cc-test-other.SHX".into(), ..Default::default() };
        let report = check([&standard, &a, &b, &c].into_iter(), &ctrl);
        assert_eq!(report.count, 3);
        assert_eq!(report.steps.len(), 2);
        assert!(report.shx_only);
        assert_eq!(report.steps[0].names, ["cc-test-absent.shx", "cc-test-big.shx"]);
        assert_eq!(report.steps[0].missing, [true, true]);
        assert_eq!(report.steps[1].missing, [false, true]);
        let mut notices = Notices { quiet: true, ..Default::default() };
        notices.add(1, report);
        assert!(!notices.pending());
        ctrl.cancel();
        assert!(check([&a].into_iter(), &ctrl).steps.is_empty());
    }
}
