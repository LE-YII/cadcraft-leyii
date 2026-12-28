//! Asking before a save throws content away. DWG can't yet hold everything a drawing read from
//! another program keeps (`cadcraft_engine::cmd::file::not_saved_as`), a DXF can't hold every solid
//! or proxy of every version (`cadcraft_engine::cmd::file::loss_on_save`), and QSAVE replaces the file
//! that still has it, so File ▸ Save, its shortcut or typing QSAVE says what would go first:
//! Save Anyway / Save As... / Cancel. For supported legacy DWGs also offer a checked
//! DWG 2018 copy. Regular Save As from a DWG warning suggests DXF; File ▸ Save As
//! suggests the user's default format. Converting native records to DXF asks before
//! writing the selected file. Agreeing lasts for that same loss
//! on that same file, so later saves in the session don't ask again; the file no longer holds
//! what was agreed to.
//!
//! Programmatic saves (`engine.execute`, the control channel, MCP, scripts) never ask: they keep
//! reporting the loss in the result's `notSaved` and on the command line.

use std::collections::BTreeMap;

use egui::{RichText, vec2};
use serde_json::{Value, json};

use cadcraft_engine::autosave::isavebak;
use cadcraft_engine::cmd::file::{
    DWG_NATIVE_RECORDS, Version, backup_path, drawing_version, dwg_notes, dxf_lost, loss_on_save_as, not_saved_as, save_keeps_current,
};

use crate::CadApp;
use crate::theme::Tokens;

/// How many object types the warning lists; a file can name as many as it likes.
const MAX_LISTED: usize = 8;
/// How many characters of a type name the warning shows; a file chooses these too.
const MAX_NAME_CHARS: usize = 40;

/// The user's answer to the warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    SaveAnyway,
    CheckedDwgCopy,
    SaveAs,
    Cancel,
}

/// A loss the user agreed to: this drawing, this file and version, these objects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accepted {
    uid: u64,
    path: String,
    /// The version the file would be saved in: which objects a DXF loses depends on it, even when
    /// their count is the same.
    version: Version,
    lost: BTreeMap<String, usize>,
}

/// A save held back until the user answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    loss: Accepted,
    /// The version the file would be saved in: which DXF keeps what it loses depends on it.
    version: Version,
    checked_copy: bool,
    /// The exact picker result for a conversion, never a QSAVE of the original.
    save_as: Option<Value>,
}

impl Pending {
    /// The file the save would replace.
    pub fn path(&self) -> &str {
        &self.loss.path
    }

    /// The objects the file wouldn't keep, as "2 MLINE, 1 3DSOLID".
    pub fn summary(&self) -> String {
        let lost = &self.loss.lost;
        let item = |(t, n): (&String, &usize)| {
            if t == DWG_NATIVE_RECORDS {
                crate::tl!("Native DWG records").to_owned()
            } else {
                format!("{n} {}", t.chars().take(MAX_NAME_CHARS).collect::<String>())
            }
        };
        let mut parts: Vec<String> = lost.iter().take(MAX_LISTED).map(item).collect();
        if lost.len() > MAX_LISTED {
            parts.push(crate::tf!("{count} more types", count = lost.len() - MAX_LISTED));
        }
        parts.join(", ")
    }
}

impl CadApp {
    /// Hold a user's QSAVE of the active drawing if it would lose content the user hasn't agreed
    /// to lose, and ask. Returns whether it was held.
    pub fn hold_lossy_save(&mut self) -> bool {
        let Some(loss) = self.qsave_loss() else { return false };
        if loss.lost.is_empty() || self.save_loss_accepted.as_ref() == Some(&loss) {
            return false;
        }
        let Ok(st) = self.session.state() else { return false };
        let version = loss.version;
        // Preflight once, not on each paint. The engine checks the current host
        // drawing again when the picker returns, then reopens the actual bytes.
        let checked_copy = !cfg!(target_arch = "wasm32")
            && self.services.pick_save.is_some()
            && version < Version::R2013
            && std::path::Path::new(&loss.path).extension().is_some_and(|e| e.eq_ignore_ascii_case("dwg"))
            && loss.lost.keys().all(|k| cadcraft_doc::foreign::protected_dwg_loss(k))
            && not_saved_as(st.drawing(), Version::R2018).is_empty()
            && dwg_notes(st.drawing()).is_empty();
        self.save_loss = Some(Pending { loss, version, checked_copy, save_as: None });
        true
    }

    /// No DXF version can preserve a native DWG snapshot. Ask before the
    /// picker continuation writes anything, including a brand new file.
    pub(crate) fn hold_native_dxf_conversion(&mut self, path: &str, params: &Value) -> bool {
        if cadcraft_doc::Format::from_path(path) != Some(cadcraft_doc::Format::Dxf) {
            return false;
        }
        let Ok(st) = self.session.state() else { return false };
        let version = params.get("version").and_then(Value::as_str).and_then(Version::parse).unwrap_or_else(|| drawing_version(&self.session, path));
        let lost = dxf_lost(st.drawing(), version);
        if !lost.contains_key(DWG_NATIVE_RECORDS) {
            return false;
        }
        let loss = Accepted { uid: st.uid, path: path.to_owned(), lost, version };
        self.save_loss = Some(Pending { loss, version, checked_copy: false, save_as: Some(params.clone()) });
        true
    }

    /// What QSAVE of the active drawing would lose now, `lost` being empty when nothing; `None`
    /// when the drawing has no file.
    fn qsave_loss(&self) -> Option<Accepted> {
        let st = self.session.state().ok()?;
        let path = st.path.clone()?;
        let version = self.dwg_save_target(&path).unwrap_or_else(|| drawing_version(&self.session, &path));
        let lost = loss_on_save_as(&self.session, &path, version);
        Some(Accepted { uid: st.uid, version, lost, path })
    }

    fn dwg_save_target(&self, path: &str) -> Option<Version> {
        if cadcraft_doc::Format::from_path(path) != Some(cadcraft_doc::Format::Dwg) {
            return None;
        }
        Version::parse(&self.ui.save_version)
    }

    pub(crate) fn changing_dwg_version(&self, path: &str) -> Option<Version> {
        self.dwg_save_target(path).filter(|v| *v != drawing_version(&self.session, path))
    }

    /// Only interactive DWG saves inherit preferences. Preserve the normal same-version
    /// writer and its diagnostics, including when resuming an overwrite prompt.
    pub(crate) fn finish_user_save(&mut self, path: &str, overwrite: bool) -> Result<Value, String> {
        if let Some(version) = self.changing_dwg_version(path) {
            return self.run("saveas", json!({"path":path, "version":version.year(), "overwrite":overwrite}));
        }
        self.run("qsave", json!({"overwrite":overwrite}))
    }

    /// Whether the active drawing is still saved to `path`, the file a question named. A save under
    /// another name while the question was up (the control channel, a script) moves it, and QSAVE
    /// would write there; when it moved, say that nothing was saved.
    pub(crate) fn still_saved_to(&mut self, path: &str) -> bool {
        if self.session.state().is_ok_and(|st| st.path.as_deref() == Some(path)) {
            return true;
        }
        self.session
            .echo(crate::tf!("Save cancelled: the drawing is no longer saved to {path}. Save again to check the file it uses now.", path = path));
        false
    }

    /// Answer the open warning (no-op without one).
    pub fn answer_save_loss(&mut self, choice: Choice) {
        let Some(Pending { loss, checked_copy, save_as, .. }) = self.save_loss.take() else { return };
        // The drawing can go away, or stop being the active one, while the warning is up.
        let i = self.session.docs.iter().position(|d| d.uid == loss.uid);
        match (choice, i) {
            (Choice::Cancel, _) | (_, None) => self.session.echo(crate::tf!("Save cancelled: {path} was not changed.", path = loss.path)),
            (Choice::CheckedDwgCopy, Some(i)) => {
                if !checked_copy {
                    return;
                }
                self.activate_doc(i);
                let stem = std::path::Path::new(&loss.path).file_stem().and_then(|s| s.to_str()).unwrap_or("Drawing");
                let answer = self.pick_then(crate::Pick::Save(format!("{stem}-2018.dwg")), move |app, path| {
                    if !app.session.state().is_ok_and(|st| st.uid == loss.uid && st.path.as_ref() == Some(&loss.path)) {
                        return Err(crate::tl!("The active drawing changed. Start the save again.").to_string());
                    }
                    if std::path::Path::new(&path).extension().is_none_or(|ext| !ext.eq_ignore_ascii_case("dwg"))
                        || std::path::Path::new(&path).exists()
                    {
                        return Err(crate::tl!("Choose a new .dwg file name. The original was not changed.").to_string());
                    }
                    let saved = app
                        .run("saveas", json!({"path":path,"version":2018,"checkedDwgCopy":true}))
                        .map_err(|_| crate::tl!("The checked DWG copy was not saved. See the command history for details.").to_string())?;
                    app.set_status(crate::tl!("DWG 2018 copy saved. Check its appearance and editing in the original application."));
                    Ok(saved)
                });
                if let Some(Err(message)) = answer {
                    self.set_status(message);
                }
            }
            (Choice::SaveAs, Some(i)) => {
                self.activate_doc(i);
                // Suggest a format that can carry the data without changing preferences.
                let params = if loss.lost.contains_key(DWG_NATIVE_RECORDS) {
                    json!({ "format": "dwg" })
                } else if cadcraft_doc::Format::from_path(&loss.path) == Some(cadcraft_doc::Format::Dxf) {
                    Value::Null
                } else {
                    json!({ "format": "dxf" })
                };
                let _ = self.run("ui.saveas", params);
            }
            (Choice::SaveAnyway, Some(i)) => {
                self.activate_doc(i);
                let path = loss.path.clone();
                if let Some(params) = save_as {
                    if !self.hold_changed_save(&path, crate::save_changed::Save::SaveAs(params.clone())) && self.run("saveas", params).is_ok() {
                        self.save_loss_accepted = Some(loss);
                    }
                    return;
                }
                self.save_loss_accepted = (self.qsave_loss().as_ref() == Some(&loss)).then_some(loss);
                if self.hold_lossy_save() || !self.still_saved_to(&path) {
                    return;
                }
                // A file another program changed meanwhile is asked about next.
                if !self.hold_changed_save(&path, crate::save_changed::Save::Qsave) {
                    let _ = self.finish_user_save(&path, false);
                }
            }
        }
    }

    pub(crate) fn activate_doc(&mut self, i: usize) {
        if self.session.active != i {
            let _ = self.run("document.switch", json!({ "index": i }));
        }
    }
}

/// Which files keep what a save would lose: the hint under the warning.
#[derive(Debug, PartialEq, Eq)]
enum Keeps {
    /// A DXF before 2007 leaves out proxies whose strings it can't hold (#3229).
    Dxf2007,
    /// A DXF of 2013 or later leaves out a solid's SAT text and visual styles in the older layout.
    Dxf2010,
    /// A DXF before 2013 leaves out a solid whose geometry only the data store holds (#2334), and
    /// 2013 keeps the proxies a file before 2007 leaves out too.
    Dxf2013,
    /// Any other file: DXF keeps everything.
    Dxf,
}

/// The hint for saving to `path` at `version` and losing `lost`. A path names a DXF the way the
/// save does (`Format::from_path`), so a name without an extension is a DXF too.
fn keeps_hint(path: &std::path::Path, lost: &BTreeMap<String, usize>, version: Version) -> Keeps {
    if cadcraft_doc::Format::from_path(path) != Some(cadcraft_doc::Format::Dxf) {
        return Keeps::Dxf;
    }
    // A 2013 or later file only leaves out solids with SAT text alone and visual styles in the
    // layout from before 2013 (#4785); 2010 keeps both. Before 2013 it leaves out solids whose
    // geometry is in the data store, and before 2007 also proxies, with what they own (an XRECORD,
    // a DICTIONARY).
    if version >= Version::R2013 {
        Keeps::Dxf2010
    } else if lost.keys().any(|k| ["3DSOLID", "REGION", "BODY"].iter().any(|m| k.eq_ignore_ascii_case(m))) {
        Keeps::Dxf2013
    } else {
        Keeps::Dxf2007
    }
}

/// The warning, while a save waits for an answer. Cancel is what Escape does.
pub fn prompt(app: &mut CadApp, ctx: &egui::Context) {
    let Some(pending) = app.save_loss.clone() else { return };
    let t = Tokens::get();
    let path = std::path::Path::new(pending.path());
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| pending.path().to_string());
    let backup = backup_path(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut choice = None;
    crate::modal::instant(ctx, egui::Id::unique("cc_save_loss_prompt")).show(ctx, |ui| {
        ui.set_width(if pending.checked_copy { 510.0 } else { 420.0 });
        ui.label(RichText::new(crate::tf!("Saving {name} will remove content", name = file)).strong());
        ui.add_space(4.0);
        let is_dwg = path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dwg"));
        if is_dwg {
            ui.label(crate::tf!("Saving as DWG {version} would omit: {objects}.",version = pending.version.year(), objects = pending.summary()));
        } else {
            ui.label(crate::tf!("This format can't keep these objects yet: {objects}.", objects = pending.summary()));
        }
        let keeps = if pending.loss.lost.contains_key(DWG_NATIVE_RECORDS) {
            crate::tl!("DXF cannot preserve native DWG records such as document properties, file dependencies or plug-in data. A visible preview does not guarantee editing in the original plug-in. Keep the original DWG.")
        } else if pending.checked_copy {
            crate::tl!("Save under a new name as DWG 2018. Proxy data and visual style names and types are checked before writing. Verify the result in the original application.")
        } else if is_dwg && pending.loss.lost.keys().any(|k| cadcraft_doc::foreign::is_proxy(k)) {
            crate::tl!("Some proxy data may not survive conversion. Keep the original and verify a separate copy in the original application.")
        } else {
            match keeps_hint(path, &pending.loss.lost, pending.version) {
                Keeps::Dxf2007 => crate::tl!("DXF 2007 and later keep them. Use Save As to keep them in the drawing."),
                Keeps::Dxf2013 => crate::tl!("DXF 2013 and later keep them. Use Save As to keep them in the drawing."),
                Keeps::Dxf2010 => crate::tl!("DXF 2010 and earlier keep them. Use Save As to keep them in the drawing."),
                Keeps::Dxf => crate::tl!("DXF keeps them. Use Save As to keep them in the drawing."),
            }
        };
        ui.label(RichText::new(keeps).color(t.text_dim));
        let protected = is_dwg && pending.loss.lost.keys().any(|k| cadcraft_doc::foreign::protected_dwg_loss(k));
        if protected {
            ui.label(crate::tl!("This DWG version would discard proxy objects, visual styles or table style dependencies. Keep the original and save a separate copy."));
        } else if pending.save_as.is_none() || path.exists() {
            let on_disk = if save_keeps_current(path) {
                crate::tf!("The current file is kept as {name} until the next save.", name = backup)
            } else if isavebak() {
                crate::tf!("The current file doesn't look whole, so {name} stays as it is and the current file will be replaced.", name = backup)
            } else {
                crate::tl!("Backup copies are off, so the current file will be replaced.").to_string()
            };
            let on_disk = if pending.checked_copy { crate::tf!("If you choose Save Anyway: {backup}", backup = on_disk) } else { on_disk };
            ui.label(RichText::new(on_disk).color(t.text_dim));
        }
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let size = vec2(96.0, 22.0);
            let primary = |label| egui::Button::new(RichText::new(label).color(t.text)).fill(t.accent).min_size(size);
            let save_as = if pending.checked_copy {
                if ui.add(primary(crate::tl!("Save as DWG 2018..."))).clicked() {
                    choice = Some(Choice::CheckedDwgCopy);
                }
                egui::Button::new(crate::tl!("Save as DXF..."))
            } else {
                primary(crate::tl!("Save As..."))
            };
            if ui.add(save_as.min_size(size)).clicked() {
                choice = Some(Choice::SaveAs);
            }
            if ui.add(egui::Button::new(crate::tl!("Cancel")).min_size(size)).clicked() {
                choice = Some(Choice::Cancel);
            }
            if !protected && ui.add(egui::Button::new(crate::tl!("Save Anyway")).min_size(size)).clicked() {
                choice = Some(Choice::SaveAnyway);
            }
        });
        if crate::framework::escape_pressed(ui.ctx()) {
            choice = Some(Choice::Cancel);
        }
    });
    if let Some(c) = choice {
        app.answer_save_loss(c);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lost(kind: &str) -> BTreeMap<String, usize> {
        BTreeMap::from([(kind.to_string(), 1)])
    }

    #[test]
    fn a_name_without_an_extension_is_a_dxf_for_the_hint() {
        let path = std::path::Path::new("plans/site");
        let old = Version::R2000;
        assert_eq!(keeps_hint(path, &lost("ACAD_PROXY_ENTITY"), old), Keeps::Dxf2007);
        assert_eq!(keeps_hint(path, &lost("3DSOLID"), Version::R2018), Keeps::Dxf2010);
        let with_owned = BTreeMap::from([("ACAD_PROXY_OBJECT".to_string(), 1), ("XRECORD".to_string(), 2)]);
        assert_eq!(keeps_hint(path, &with_owned, old), Keeps::Dxf2007);
        assert_eq!(keeps_hint(std::path::Path::new("plans/site.DXF"), &lost("ACAD_PROXY_ENTITY"), old), Keeps::Dxf2007);
        assert_eq!(keeps_hint(std::path::Path::new("plans/site.dwg"), &lost("ACAD_PROXY_ENTITY"), old), Keeps::Dxf);
    }

    /// A DXF before 2013 leaves out solids whose geometry only the data store holds (#2334): 2013
    /// and later keep them, so the hint doesn't send the user to 2010 or earlier, which would lose
    /// them again; with a proxy loss beside them, 2013 keeps both.
    #[test]
    fn a_solid_lost_before_2013_is_kept_from_2013() {
        let path = std::path::Path::new("plans/site.dxf");
        assert_eq!(keeps_hint(path, &lost("3DSOLID"), Version::R2010), Keeps::Dxf2013);
        let both = BTreeMap::from([("ACAD_PROXY_ENTITY".to_string(), 1), ("REGION".to_string(), 1)]);
        assert_eq!(keeps_hint(path, &both, Version::R2000), Keeps::Dxf2013);
    }
}
