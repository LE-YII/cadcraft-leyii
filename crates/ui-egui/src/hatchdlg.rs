//! The Hatch and Gradient dialog (HATCH, GRADIENT) and, on existing hatches, the Hatch Edit
//! dialog (HATCHEDIT, double-click): one window in two modes. It never edits the drawing itself:
//! picks go through HATCHPICK, and OK runs one HATCH, GRADIENT or HATCHEDIT call.

use cadcraft_color::Color;
use cadcraft_doc::library::{USER_PATTERN, is_user_pattern};
use cadcraft_doc::{Drawing, EntityKind, Handle, Space};
use cadcraft_engine::{HatchPicks, PickMode};
use serde_json::{Value, json};

use egui::vec2;

use crate::CadApp;
use crate::theme::Tokens;

/// The gradient shapes the dialog offers; each can also be inverted (`INV` + name).
pub(crate) const SHAPES: [&str; 5] = ["LINEAR", "CYLINDER", "CURVED", "SPHERICAL", "HEMISPHERICAL"];

/// HPORIGINMODE 1–5, by the names HATCH's `originMode` takes.
pub(crate) const ORIGIN_MODES: [&str; 5] = ["bottomLeft", "bottomRight", "topRight", "topLeft", "center"];

/// The fill and options the dialog shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub gradient: bool,
    pub pattern: String,
    pub scale: f64,
    pub user_defined: bool,
    pub spacing: f64,
    pub double: bool,
    /// Pattern or gradient angle, degrees.
    pub angle: f64,
    /// One of [`SHAPES`].
    pub shape: String,
    pub inverted: bool,
    pub color1: Color,
    pub color2: Color,
    pub centered: bool,
    /// "Specified origin" rather than "Use current origin".
    pub specified: bool,
    /// A clicked origin; when `None` a specified origin is `origin_mode` of the extents.
    pub origin: Option<[f64; 2]>,
    /// One of [`ORIGIN_MODES`].
    pub origin_mode: String,
    pub associative: bool,
    /// Island detection: 0 normal, 1 outer, 2 ignore.
    pub style: u8,
}

/// The dialog while open (and while a pick it started runs).
#[derive(Clone, Debug, PartialEq)]
pub struct HatchDlgState {
    choices: Vec<cadcraft_engine::PatternChoice>,
    gallery: bool,
    layer: Option<String>,
    color: Option<Color>,
    transparency: Option<u8>,
    front: bool,
    pub fill: Fill,
    custom: Option<CustomPattern>,
    saved_source: Option<String>,
    /// The fill as the dialog opened: edit mode sends only what changed.
    pub opened: Fill,
    /// The hatches being edited; empty in create mode.
    pub edit: Vec<Handle>,
    pub separate: bool,
    /// Internal points and boundary objects picked so far (create mode).
    pub points: Vec<[f64; 2]>,
    pub handles: Vec<Handle>,
    /// The loops of the first edited hatch; geometry edits require exactly one hatch.
    pub loop_outer: Vec<bool>,
    /// Zero-based loop numbers to remove on OK.
    pub remove_loops: Vec<usize>,
    /// A HATCHPICK the dialog started that hasn't ended yet.
    pub picking: Option<PickMode>,
    /// The next point pick defines a repeating tile for the custom pattern.
    capture_tile: bool,
    /// The last command error, shown in the dialog.
    pub error: Option<String>,
    /// The drawing the dialog belongs to (`DocState::uid`).
    pub uid: u64,
    /// The space its picks were made in (`DocState::edit_space`, where HATCH adds the hatch): a
    /// switch to another layout drops the dialog.
    pub space: Space,
}

#[derive(Clone, Debug, PartialEq)]
struct CustomPattern {
    name: String,
    families: Vec<PatternFamily>,
}

#[derive(Clone, Debug, PartialEq)]
struct PatternFamily {
    origin: (f64, f64),
    shift: f64,
    angle: f64,
    spacing: f64,
    dashes: String,
}

impl Default for PatternFamily {
    fn default() -> Self {
        Self { origin: (0., 0.), shift: 0., angle: 45.0, spacing: 5.0, dashes: String::new() }
    }
}

fn available_name(base: &str) -> String {
    let choices = cadcraft_engine::pattern_choices();
    let used = |name: &str| choices.iter().any(|p| p.name.eq_ignore_ascii_case(name));
    let mut name = base.to_owned();
    let mut suffix = 2;
    while used(&name) {
        name = format!("{base}_{suffix}");
        suffix += 1;
    }
    name
}

impl Default for CustomPattern {
    fn default() -> Self {
        Self { name: available_name("MY_PATTERN"), families: vec![PatternFamily::default()] }
    }
}

impl CustomPattern {
    fn encode(&self) -> Option<(String, String)> {
        let name = self.name.trim().to_ascii_uppercase();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') || cadcraft_doc::library::is_reserved_pattern_name(&name)
        {
            return None;
        }
        let mut text = format!("*{name}, Custom pattern\n");
        for family in &self.families {
            if !family.angle.is_finite() || !family.spacing.is_finite() || family.spacing <= 0.0 {
                return None;
            }
            text.push_str(&format!("{},{},{},{},{}", family.angle, family.origin.0, family.origin.1, family.shift, family.spacing));
            if !family.dashes.trim().is_empty() {
                let dashes: Vec<_> =
                    family.dashes.split_whitespace().map(|value| value.parse::<f64>().ok().filter(|v| v.is_finite())).collect::<Option<_>>()?;
                if dashes.iter().all(|d| *d == 0.0) {
                    return None;
                }
                for dash in dashes {
                    text.push_str(&format!(",{dash}"));
                }
            }
            text.push('\n');
        }
        let parsed = cadcraft_doc::library::files::parse_pat(&text);
        (parsed.items.len() == 1 && parsed.warnings.is_empty()).then_some((name, text))
    }
}

/// Create mode, from the drawing's HATCH settings (HPNAME, HPSCALE, HPANG, HPASSOC, HPSEPARATE,
/// HPORIGINMODE, HPISLANDDETECTION); values a file got wrong fall back to the defaults.
pub fn create_state(d: &Drawing, uid: u64, gradient: bool) -> HatchDlgState {
    cadcraft_engine::register_drawing_patterns(d);
    let h = &d.header;
    let scale = Some(h.f64("HPSCALE", 1.0)).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
    let angle = Some(h.f64("HPANG", 0.0).to_degrees()).filter(|v| v.is_finite()).unwrap_or(0.0);
    let mode = h.i64("HPORIGINMODE", 0);
    let origin_mode = mode.checked_sub(1).and_then(|i| usize::try_from(i).ok()).and_then(|i| ORIGIN_MODES.get(i)).copied().unwrap_or("bottomLeft");
    let pattern = h.str("HPNAME", "ANSI31");
    let user_defined = is_user_pattern(&pattern);
    let fill = Fill {
        gradient,
        pattern: if user_defined { "ANSI31".into() } else { pattern },
        user_defined,
        spacing: if user_defined { scale } else { 1.0 },
        double: false,
        scale,
        angle,
        shape: "LINEAR".into(),
        inverted: false,
        color1: Color::Index(5),
        color2: Color::Index(7),
        centered: true,
        // As HATCH reads HPORIGINMODE: 1–5 a corner or the centre, anything else the current origin.
        specified: (1..=5).contains(&mode),
        origin: None,
        origin_mode: origin_mode.into(),
        associative: h.i64("HPASSOC", 1) != 0,
        style: u8::try_from(h.i64("HPISLANDDETECTION", 0).clamp(0, 2)).unwrap_or(0),
    };
    HatchDlgState {
        choices: cadcraft_engine::pattern_choices_in(d),
        gallery: false,
        layer: None,
        color: None,
        transparency: None,
        front: false,
        opened: fill.clone(),
        fill,
        custom: None,
        saved_source: None,
        edit: Vec::new(),
        separate: h.i64("HPSEPARATE", 0) != 0,
        points: Vec::new(),
        handles: Vec::new(),
        loop_outer: Vec::new(),
        remove_loops: Vec::new(),
        picking: None,
        capture_tile: false,
        error: None,
        uid,
        space: Space::Model,
    }
}

/// Edit mode on the hatches among `handles`, showing the first one; `None` when there are none.
pub fn edit_state(d: &Drawing, uid: u64, handles: Vec<Handle>) -> Option<HatchDlgState> {
    let hatches: Vec<Handle> = handles.into_iter().filter(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Hatch(_)))).collect();
    let first = hatches.first().and_then(|h| match &d.entity(*h)?.kind {
        EntityKind::Hatch(x) => Some(x.clone()),
        _ => None,
    })?;
    let mut st = create_state(d, uid, first.gradient.is_some());
    let f = &mut st.fill;
    // A gradient's own pattern is SOLID; its Pattern tab offers the current pattern (HPNAME).
    let scale = cadcraft_doc::library::effective_hatch_pattern_scale(first.scale);
    if first.gradient.is_none() {
        f.user_defined = is_user_pattern(&first.pattern);
        if f.user_defined {
            f.spacing = scale;
            f.double = first.pattern_lines.len() > 1;
        } else {
            f.pattern = first.pattern.clone();
            f.scale = scale;
        }
    } else {
        f.scale = scale;
    }
    f.angle = Some(first.angle.to_degrees()).filter(|a| a.is_finite()).unwrap_or(0.0);
    f.associative = first.associative;
    f.style = first.style.min(2);
    f.specified = false;
    f.origin = None;
    if let Some(g) = &first.gradient {
        let up = g.name.trim().to_ascii_uppercase();
        let (inverted, base) = match up.strip_prefix("INV") {
            Some(b) => (true, b.to_string()),
            None => (false, up.clone()),
        };
        f.shape = if SHAPES.contains(&base.as_str()) { base } else { "LINEAR".into() };
        f.inverted = inverted;
        f.color1 = g.color1;
        f.color2 = g.color2;
        f.angle = Some(g.angle.to_degrees()).filter(|a| a.is_finite()).unwrap_or(0.0);
        f.centered = g.centered;
    }
    st.opened = st.fill.clone();
    st.edit = hatches;
    if st.edit.len() == 1 {
        st.loop_outer = first.loops.iter().map(|l| l.outer).collect();
    }
    st.separate = false;
    Some(st)
}

fn style_name(s: u8) -> &'static str {
    match s {
        1 => "outer",
        2 => "ignore",
        _ => "normal",
    }
}

fn gradient_name(f: &Fill) -> String {
    format!("{}{}", if f.inverted { "INV" } else { "" }, f.shape)
}

fn hexes(hs: &[Handle]) -> Value {
    json!(hs.iter().map(|h| h.hex()).collect::<Vec<_>>())
}

// Shared by live picking and the final command. No boundary is required for preview.
fn create_params(st: &HatchDlgState) -> Option<serde_json::Map<String, Value>> {
    let f = &st.fill;
    let mut p = serde_json::Map::new();
    if f.gradient {
        p.insert("name".into(), json!(gradient_name(f)));
        p.insert("color1".into(), json!(f.color1.name()));
        p.insert("color2".into(), json!(f.color2.name()));
        p.insert("centered".into(), json!(f.centered));
    } else if f.user_defined {
        p.insert("pattern".into(), json!(USER_PATTERN));
        p.insert("scale".into(), json!(f.spacing));
        p.insert("double".into(), json!(f.double));
    } else {
        let pattern = if let Some(custom) = &st.custom {
            let (name, text) = custom.encode()?;
            p.insert("patternText".into(), json!(text));
            name
        } else {
            if let Some(text) = &st.saved_source {
                p.insert("patternText".into(), json!(text));
            }
            f.pattern.clone()
        };
        p.insert("pattern".into(), json!(pattern));
        p.insert("scale".into(), json!(f.scale));
    }
    p.insert("angle".into(), json!(f.angle));
    p.insert("associative".into(), json!(f.associative));
    p.insert("separate".into(), json!(st.separate));
    if let Some(layer) = &st.layer {
        p.insert("layer".into(), json!(layer));
    }
    if !f.gradient
        && let Some(color) = st.color
    {
        p.insert("color".into(), json!(color.name()));
    }
    if let Some(value) = st.transparency {
        p.insert("transparency".into(), json!(value));
    }
    if st.front {
        p.insert("drawOrder".into(), json!("front"));
    }
    p.insert("style".into(), json!(style_name(f.style)));
    match (f.specified, f.origin) {
        (true, Some(o)) => p.insert("origin".into(), json!(o)),
        (true, None) => p.insert("originMode".into(), json!(f.origin_mode)),
        (false, _) => p.insert("originMode".into(), json!("current")),
    };
    Some(p)
}

/// The command OK runs: HATCH or GRADIENT with the picks (create mode), or HATCHEDIT with what
/// changed (edit mode). `None` when there is nothing to run.
pub fn ok_call(st: &HatchDlgState) -> Option<(&'static str, Value)> {
    let f = &st.fill;
    let mut p = serde_json::Map::new();
    if st.edit.is_empty() {
        if st.points.is_empty() && st.handles.is_empty() {
            return None;
        }
        if !st.points.is_empty() {
            p.insert("points".into(), json!(st.points));
        }
        if !st.handles.is_empty() {
            p.insert("handles".into(), hexes(&st.handles));
        }
        p.extend(create_params(st)?);
        return Some((if f.gradient { "gradient" } else { "hatch" }, Value::Object(p)));
    }
    let o = &st.opened;
    if !st.points.is_empty() {
        p.insert("addPoints".into(), json!(st.points));
    }
    if !st.handles.is_empty() {
        p.insert("addBoundary".into(), hexes(&st.handles));
    }
    if !st.remove_loops.is_empty() {
        p.insert("removeLoops".into(), json!(st.remove_loops));
    }
    if f.gradient {
        let changed = !o.gradient
            || f.shape != o.shape
            || f.inverted != o.inverted
            || f.color1 != o.color1
            || f.color2 != o.color2
            || f.angle != o.angle
            || f.centered != o.centered;
        if changed {
            p.insert(
                "gradient".into(),
                json!({ "name": gradient_name(f), "color1": f.color1.name(), "color2": f.color2.name(), "angle": f.angle, "centered": f.centered }),
            );
        }
    } else {
        let switched = o.gradient || f.user_defined != o.user_defined;
        if f.user_defined {
            if switched || f.double != o.double {
                p.insert("pattern".into(), json!(USER_PATTERN));
                p.insert("double".into(), json!(f.double));
            }
            if switched || f.spacing != o.spacing {
                p.insert("scale".into(), json!(f.spacing));
            }
        } else {
            if switched || f.pattern != o.pattern {
                p.insert("pattern".into(), json!(f.pattern));
            }
            if switched || f.scale != o.scale {
                p.insert("scale".into(), json!(f.scale));
            }
        }
        if f.angle != o.angle {
            p.insert("angle".into(), json!(f.angle));
        }
    }
    if f.associative != o.associative {
        p.insert("associative".into(), json!(f.associative));
    }
    if f.style != o.style {
        p.insert("style".into(), json!(style_name(f.style)));
    }
    if f.specified {
        match f.origin {
            Some(q) => p.insert("origin".into(), json!(q)),
            None => p.insert("originMode".into(), json!(f.origin_mode)),
        };
    }
    if p.is_empty() {
        return None;
    }
    p.insert("handles".into(), hexes(&st.edit));
    Some(("hatchedit", Value::Object(p)))
}

/// Take a HATCHPICK's picks into the dialog (Hatch picks are taken by `resume`).
pub fn merge_picks(st: &mut HatchDlgState, picks: HatchPicks) {
    match picks.mode {
        PickMode::Points | PickMode::TileRect | PickMode::Objects => {
            st.points.extend(picks.points.iter().map(|q| [q.x, q.y]));
            for h in picks.handles {
                if !st.handles.contains(&h) {
                    st.handles.push(h);
                }
            }
        }
        PickMode::Origin => {
            if let Some(q) = picks.origin {
                st.fill.origin = Some([q.x, q.y]);
                st.fill.specified = true;
            }
        }
        PickMode::Hatch => {}
    }
    st.error = None;
}

/// Whether typed or menu HATCH and GRADIENT open the dialog (HPDLGMODE, default 1).
pub fn dialog_on(app: &CadApp) -> bool {
    app.session.doc().is_ok_and(|d| d.header.i64("HPDLGMODE", 1) != 0)
}

// The dialog starts no engine command of its own. Keep its entry point as the repeat
// target even while HATCHPICK runs. A later -HATCHEDIT shares HATCHEDIT's id but
// advances commands_started, so it retains the command-line repeat path.
fn remember_dialog(app: &mut CadApp, id: &str) {
    app.session.last_command = Some(id.to_owned());
    app.hatch_repeat_at = Some(app.session.commands_started);
}

pub(super) fn owns_repeat(app: &CadApp, id: &str) -> bool {
    app.hatch_repeat_at == Some(app.session.commands_started) && matches!(id, "hatch" | "gradient" | "hatchedit")
}

/// Runtime only. HATCH and GRADIENT remember their own last successful creation.
#[derive(Default)]
pub(super) struct SessionDefaults {
    pattern: Option<Settings>,
    gradient: Option<Settings>,
}

struct Settings {
    fill: Fill,
    custom: Option<CustomPattern>,
    saved_source: Option<String>,
    separate: bool,
    layer: Option<String>,
    color: Option<Color>,
    transparency: Option<u8>,
    front: bool,
    uid: u64,
    space: Space,
}

impl SessionDefaults {
    fn remember(&mut self, st: HatchDlgState) {
        if !st.edit.is_empty() {
            return;
        }
        let slot = if st.fill.gradient { &mut self.gradient } else { &mut self.pattern };
        *slot = Some(Settings {
            fill: st.fill,
            custom: st.custom,
            saved_source: st.saved_source,
            separate: st.separate,
            layer: st.layer,
            color: st.color,
            transparency: st.transparency,
            front: st.front,
            uid: st.uid,
            space: st.space,
        });
    }

    fn restore(&self, dlg: &mut HatchDlgState, drawing: &Drawing) {
        let Some(last) = (if dlg.fill.gradient { &self.gradient } else { &self.pattern }) else { return };
        let mut fill = last.fill.clone();
        if last.uid != dlg.uid || last.space != dlg.space {
            fill.origin = None;
        }
        if !dlg.choices.iter().any(|c| c.name.eq_ignore_ascii_case(&fill.pattern)) {
            fill.pattern.clone_from(&dlg.fill.pattern);
        } else {
            dlg.saved_source.clone_from(&last.saved_source);
        }
        dlg.opened = fill.clone();
        dlg.fill = fill;
        dlg.custom.clone_from(&last.custom);
        dlg.separate = last.separate;
        dlg.layer = last.layer.as_ref().filter(|name| drawing.layer(name).is_some_and(|l| !l.locked)).cloned();
        dlg.color = last.color;
        dlg.transparency = last.transparency;
        dlg.front = last.front;
    }
}

/// Create mode (HATCH, GRADIENT): the dialog from the drawing's hatch settings.
pub fn open_create(app: &mut CadApp, gradient: bool) {
    let Ok(st) = app.session.state() else { return };
    let mut dlg = create_state(&st.doc, st.uid, gradient);
    dlg.space = st.edit_space();
    app.hatch_defaults.restore(&mut dlg, &st.doc);
    remember_dialog(app, if gradient { "gradient" } else { "hatch" });
    app.hatch_dlg = Some(dlg);
    app.ui.dialog = Some("hatch".into());
}

/// Edit mode (HATCHEDIT, right-click, double-click) on the selected hatches; with none selected,
/// pick a hatch first.
pub fn open_edit(app: &mut CadApp) {
    let Ok(st) = app.session.state() else { return };
    let (mut edit, mut create) = (edit_state(&st.doc, st.uid, st.shown_selection()), create_state(&st.doc, st.uid, false));
    create.space = st.edit_space();
    if let Some(e) = edit.as_mut() {
        e.space = st.edit_space();
    }
    remember_dialog(app, "hatchedit");
    match edit {
        Some(e) => {
            app.hatch_dlg = Some(e);
            app.ui.dialog = Some("hatch".into());
        }
        None => {
            app.hatch_dlg = Some(create);
            start_pick(app, PickMode::Hatch);
        }
    }
}

pub(super) fn preview_properties(st: &HatchDlgState, entities: &mut [cadcraft_doc::Entity]) {
    for e in entities {
        if let Some(layer) = &st.layer {
            e.common.layer.clone_from(layer);
        }
        if let Some(color) = st.color
            && !st.fill.gradient
        {
            e.common.color = color;
        }
    }
}

/// Hide the dialog and run HATCHPICK in `mode`; [`resume`] brings the dialog back.
pub fn start_pick(app: &mut CadApp, mode: PickMode) {
    let Some(st) = app.hatch_dlg.as_mut() else { return };
    st.picking = Some(mode);
    st.error = None;
    app.session.hatch_picks = None;
    app.ui.dialog = None;
    let owner = if mode == PickMode::Hatch || !st.edit.is_empty() {
        "hatchedit"
    } else if st.opened.gradient {
        "gradient"
    } else {
        "hatch"
    };
    let params = create_params(st).map(Value::Object).unwrap_or(Value::Null);
    if let Err(e) = app.session.start_hatch_pick(mode, &params, st.fill.gradient) {
        st.picking = None;
        st.error = Some(e.to_string());
        app.ui.dialog = Some("hatch".into());
        return;
    }
    remember_dialog(app, owner);
}

/// Convert the engine's PAT result into editable fields in the dialog.
fn capture_draft(app: &mut CadApp, a: cadcraft_geom::Vec2, b: cadcraft_geom::Vec2) -> Result<CustomPattern, String> {
    let params = json!({"first":[a.x,a.y], "second":[b.x,b.y], "name":available_name("CAPTURED_TILE")});
    let result = app.run("hatch.capture", params)?;
    let text = result["patternText"].as_str().ok_or_else(|| crate::tl!("Missing captured PAT definition").to_owned())?;
    let parsed = cadcraft_doc::library::files::parse_pat(text);
    let pattern = parsed.items.into_iter().next().ok_or_else(|| crate::tl!("Invalid captured PAT definition").to_owned())?;
    let families = pattern
        .lines
        .into_iter()
        .map(|line| PatternFamily {
            origin: line.origin,
            shift: line.delta.0,
            angle: line.angle,
            spacing: line.delta.1,
            dashes: line.dashes.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "),
        })
        .collect();
    Ok(CustomPattern { name: pattern.name, families })
}

/// Every frame: once a HATCHPICK the dialog started has ended, take its picks and bring the
/// dialog back (unchanged when the pick was cancelled). A different drawing by then drops the
/// dialog and its picks; a Hatch pick that found none closes it.
pub fn resume(app: &mut CadApp) {
    let Some(mode) = app.hatch_dlg.as_ref().and_then(|s| s.picking) else { return };
    if app.session.running.is_some() {
        return;
    }
    let picks = app.session.hatch_picks.take();
    let here = app.session.state().ok().map(|s| (s.uid, s.edit_space()));
    let Some(mut st) = app.hatch_dlg.take() else { return };
    if here != Some((st.uid, st.space.clone())) {
        return;
    }
    st.picking = None;
    if mode == PickMode::Hatch {
        let next = picks.and_then(|p| app.session.doc().ok().and_then(|d| edit_state(d, st.uid, p.handles)));
        let Some(mut next) = next else { return };
        next.space = st.space.clone();
        st = next;
    } else if let Some(p) = picks {
        if st.capture_tile && mode == PickMode::TileRect {
            st.capture_tile = false;
            if let [a, b] = p.points.as_slice() {
                match capture_draft(app, *a, *b) {
                    Ok(pattern) => st.custom = Some(pattern),
                    Err(message) => st.error = Some(message),
                }
            }
        } else {
            merge_picks(&mut st, p);
        }
    }
    app.hatch_dlg = Some(st);
    app.ui.dialog = Some("hatch".into());
}

/// OK: run the dialog's command. True when the dialog closes; a failed command keeps it open
/// with the error (the drawing is unchanged).
pub fn ok(app: &mut CadApp) -> bool {
    let Some(call) = app.hatch_dlg.as_ref().map(ok_call) else { return true };
    let Some((cmd, p)) = call else {
        app.hatch_dlg = None;
        return true;
    };
    let authored = p["pattern"].as_str().zip(p["patternText"].as_str()).map(|(n, t)| (n.to_owned(), t.to_owned()));
    match app.run(cmd, p) {
        Ok(_) => {
            if let Some((name, text)) = authored {
                app.ui.hatch_patterns.insert(name, text);
            }
            if let Some(st) = app.hatch_dlg.take() {
                app.hatch_defaults.remember(st);
            }
            true
        }
        Err(e) => {
            if let Some(st) = app.hatch_dlg.as_mut() {
                st.error = Some(e);
            }
            false
        }
    }
}

/// Register a finished draft even when the user has not picked a surface to fill.
fn save_pattern(app: &mut CadApp) {
    let Some((name, text)) = app.hatch_dlg.as_ref().and_then(|s| s.custom.as_ref()).and_then(CustomPattern::encode) else { return };
    let result = app.run("hatch.patterns", json!({"text": text}));
    let Some(st) = app.hatch_dlg.as_mut() else { return };
    match result {
        Ok(value) if value["added"].as_array().is_some_and(|a| a.iter().any(|n| n.as_str() == Some(&name))) => {
            st.saved_source = Some(text.clone());
            app.ui.hatch_patterns.insert(name.clone(), text);
            st.fill.pattern = name;
            if let Ok(d) = app.session.doc() {
                st.choices = cadcraft_engine::pattern_choices_in(d);
            }
            st.custom = None;
            st.error = None;
        }
        Ok(value) => {
            st.error = Some(value["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"));
        }
        Err(error) => st.error = Some(error),
    }
}

enum Action {
    SavePattern,
    None,
    Ok,
    Cancel,
    Pick(PickMode),
}

fn shape_label(name: &str) -> &'static str {
    match name {
        "CYLINDER" => crate::tl!("Cylinder"),
        "CURVED" => crate::tl!("Curved"),
        "SPHERICAL" => crate::tl!("Spherical"),
        "HEMISPHERICAL" => crate::tl!("Hemispherical"),
        _ => crate::tl!("Linear"),
    }
}

fn origin_label(mode: &str) -> &'static str {
    match mode {
        "bottomRight" => crate::tl!("Bottom right"),
        "topRight" => crate::tl!("Top right"),
        "topLeft" => crate::tl!("Top left"),
        "center" => crate::tl!("Center"),
        _ => crate::tl!("Bottom left"),
    }
}

fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// The Hatch and Gradient / Hatch Edit window (`app.ui.dialog == "hatch"`).
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let here = app.session.state().ok().map(|s| (s.uid, s.edit_space()));
    // Opened by name (control channel) with no state: create mode from the header.
    if app.hatch_dlg.is_none() {
        open_create(app, false);
    }
    // No drawing, or another drawing or layout than the one the dialog was opened on: close.
    let Some(mut st) = app.hatch_dlg.take().filter(|s| here.as_ref() == Some(&(s.uid, s.space.clone()))) else {
        *open = false;
        return;
    };
    let title = if st.edit.is_empty() { crate::tl!("Hatch and Gradient") } else { crate::tl!("Hatch Edit") };
    let mut action = if !st.gallery && crate::dialogs::dismiss_on_escape(ctx) { Action::Cancel } else { Action::None };
    let Ok(d) = app.session.doc() else {
        *open = false;
        return;
    };
    egui::Window::new(title)
        .id(egui::Id::unique("hatch_dialog"))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            let screen = ctx.content_rect().size();
            ui.set_width((screen.x - 48.).clamp(280., 610.));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut st.fill.gradient, false, crate::tl!("Hatch"));
                ui.selectable_value(&mut st.fill.gradient, true, crate::tl!("Gradient"));
            });
            ui.separator();
            let height = (screen.y - 163.).clamp(90., 480.);
            egui::ScrollArea::both().id_salt("hatch_form").max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show(
                ui,
                |ui| {
                    ui.set_width(596.);
                    ui.spacing_mut().item_spacing = vec2(10., 8.);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(350.);
                            fill_ui(ui, &mut st, &mut action, d);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(236.);
                            options_ui(ui, &mut st, &mut action, d);
                        });
                    });
                },
            );
            // OK is greyed until there is something to fill: say what is missing (#3512).
            if st.edit.is_empty() && st.points.is_empty() && st.handles.is_empty() {
                // The buttons are named as they are labelled, in the interface language.
                let hint = ui.label(crate::tf!(
                    "Add a boundary to enable OK: use {pick} or {select}.",
                    pick = crate::tl!("Add: Pick points"),
                    select = crate::tl!("Add: Select objects"),
                ));
                ui.ctx().accesskit_node_builder(hint.id, |node| node.set_live(egui::accesskit::Live::Polite));
            }
            if let Some(e) = &st.error {
                ui.colored_label(Tokens::get().warn, e);
            }
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let valid = st.fill.gradient || st.custom.as_ref().is_none_or(|draft| draft.encode().is_some());
                let ready = valid && !(st.edit.is_empty() && st.points.is_empty() && st.handles.is_empty());
                if ui.add_sized([85., 25.], egui::Button::new(crate::tl!("Cancel"))).clicked() {
                    action = Action::Cancel;
                }
                let confirm = ui.add_enabled(ready, egui::Button::new(crate::tl!("OK")).min_size(vec2(85., 25.)));
                // On return from the canvas, focus OK after drawing it. The Space that finished
                // picking must not also submit, and later frames must respect manual focus changes.
                if ready && !st.gallery && !ctx.memory(|m| m.areas().visible_last_frame(&ui.layer_id())) {
                    confirm.request_focus();
                }
                if confirm.clicked() {
                    action = Action::Ok;
                }
            });
        });
    if st.gallery {
        let modal = crate::modal::instant(ctx, egui::Id::unique("hatch_library")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 70.).clamp(250., 500.));
            ui.heading(crate::tl!("Hatch Patterns"));
            ui.separator();
            if let Some(name) = crate::palettes::patterns::manager(ui, &st.fill.pattern, &st.choices) {
                st.fill.pattern = name;
                st.saved_source = None;
                st.gallery = false;
            }
            ui.separator();
            if ui.button(crate::tl!("Close")).clicked() {
                st.gallery = false;
            }
        });
        if modal.should_close() {
            st.gallery = false;
        }
    }
    app.hatch_dlg = Some(st);
    match action {
        Action::Ok => {
            if ok(app) {
                *open = false;
            }
        }
        Action::Cancel => {
            app.hatch_dlg = None;
            *open = false;
        }
        Action::SavePattern => save_pattern(app),
        Action::Pick(mode) => start_pick(app, mode),
        Action::None => {
            if !*open {
                app.hatch_dlg = None;
            }
        }
    }
}

fn custom_pattern_ui(ui: &mut egui::Ui, custom: &mut Option<CustomPattern>, capture_tile: &mut bool, action: &mut Action) {
    let Some(draft) = custom else { return };
    if ui
        .button(crate::tl!("Capture square tile from drawing"))
        .on_hover_text(crate::tl!("Pick two opposite corners to define the repeating tile"))
        .clicked()
    {
        // The two corners become the horizontal and vertical repeat steps.
        // The normal boundary picker remains available separately.
        *capture_tile = true;
        *action = Action::Pick(PickMode::TileRect);
    }
    let name = ui.label(crate::tl!("Pattern name"));
    ui.add(egui::TextEdit::singleline(&mut draft.name).char_limit(31)).labelled_by(name.id);
    ui.label(crate::tl!("Use spaces between dashes: positive draws, negative skips, zero marks a dot."));
    let mut remove = None;
    egui::ScrollArea::vertical().id_salt("custom-hatch-families").max_height(125.0).show(ui, |ui| {
        for (index, family) in draft.families.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    let angle = ui.label(crate::tl!("Angle"));
                    ui.add(egui::DragValue::new(&mut family.angle).suffix("°")).labelled_by(angle.id);
                    let spacing = ui.label(crate::tl!("Spacing"));
                    ui.add(egui::DragValue::new(&mut family.spacing).range(0.0001..=1e6).clamp_existing_to_range(false)).labelled_by(spacing.id);
                    let dashes = ui.label(crate::tl!("Dashes"));
                    ui.add(egui::TextEdit::singleline(&mut family.dashes).char_limit(120).desired_width(70.0)).labelled_by(dashes.id);
                    if ui.small_button("×").on_hover_text(crate::tl!("Remove")).clicked() {
                        remove = Some(index);
                    }
                })
            });
        }
    });
    if let Some(index) = remove
        && draft.families.len() > 1
    {
        draft.families.remove(index);
    }
    if ui.add_enabled(draft.families.len() < 16, egui::Button::new(crate::tl!("Add line family"))).clicked() {
        draft.families.push(PatternFamily::default());
    }
    let valid = draft.encode().is_some();
    if ui.add_enabled(valid, egui::Button::new(crate::tl!("Save pattern"))).clicked() {
        *action = Action::SavePattern;
    }
    if !valid {
        ui.colored_label(Tokens::get().warn, crate::tl!("Check the pattern name, spacing and dash values."));
    }
}

fn group(ui: &mut egui::Ui, title: &str, min_height: f32, body: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    egui::Frame::group(ui.style()).inner_margin(9).stroke(egui::Stroke::new(1., Tokens::get().border)).show(ui, |ui| {
        ui.set_width(width - 20.);
        ui.set_min_height(min_height - 20.);
        ui.spacing_mut().item_spacing = vec2(6., 6.);
        ui.strong(title);
        body(ui);
    });
}

fn fill_ui(ui: &mut egui::Ui, st: &mut HatchDlgState, action: &mut Action, drawing: &Drawing) {
    let f = &mut st.fill;
    if f.gradient {
        group(ui, crate::tl!("Gradient"), 265., |ui| {
            egui::Grid::new("hatch_gradient").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
                ui.label(crate::tl!("Color 1"));
                if let Some(c) = crate::layers::color_button(ui, egui::Id::unique("hatch_color1"), f.color1, false, 160.0) {
                    f.color1 = c;
                }
                ui.end_row();
                ui.label(crate::tl!("Color 2"));
                if let Some(c) = crate::layers::color_button(ui, egui::Id::unique("hatch_color2"), f.color2, false, 160.0) {
                    f.color2 = c;
                }
                ui.end_row();
                ui.label(crate::tl!("Shape"));
                egui::ComboBox::from_id_salt("hatch_shape").selected_text(shape_label(&f.shape)).show_ui(ui, |ui| {
                    for name in SHAPES {
                        ui.selectable_value(&mut f.shape, name.to_string(), shape_label(name));
                    }
                });
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut f.inverted, crate::tl!("Inverted"));
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut f.centered, crate::tl!("Centered"));
                ui.end_row();
                ui.label(crate::tl!("Angle"));
                ui.add(egui::DragValue::new(&mut f.angle).speed(1.0).range(-360.0..=360.0).clamp_existing_to_range(false).suffix("°"));
                ui.end_row();
            });
        });
    } else {
        group(ui, crate::tl!("Type and pattern"), 168., |ui| {
            egui::Grid::new("hatch_pattern").num_columns(2).min_col_width(75.).spacing(vec2(10., 7.)).show(ui, |ui| {
                let label = ui.label(crate::tl!("Type"));
                let mut custom = st.custom.is_some();
                let title = if custom {
                    crate::tl!("Custom")
                } else if f.user_defined {
                    crate::tl!("User defined")
                } else {
                    crate::tl!("Predefined")
                };
                egui::ComboBox::from_id_salt("hatch_type")
                    .width(202.)
                    .selected_text(title)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(!custom && !f.user_defined, crate::tl!("Predefined")).clicked() {
                            custom = false;
                            f.user_defined = false;
                        }
                        if ui.selectable_label(f.user_defined, crate::tl!("User defined")).clicked() {
                            custom = false;
                            f.user_defined = true;
                        }
                        if st.edit.is_empty() && ui.selectable_label(custom, crate::tl!("Custom")).clicked() {
                            custom = true;
                            f.user_defined = false;
                        }
                    })
                    .response
                    .labelled_by(label.id);
                if custom != st.custom.is_some() {
                    st.custom = custom.then(CustomPattern::default);
                }
                ui.end_row();
                if st.custom.is_none() && !f.user_defined {
                    let label = ui.label(crate::tl!("Pattern"));
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("hatch_pattern_name")
                            .width(166.)
                            .truncate()
                            .selected_text(&f.pattern)
                            .show_ui(ui, |ui| {
                                for choice in &st.choices {
                                    let text = if choice.description.is_empty() {
                                        choice.name.clone()
                                    } else {
                                        format!("{}    {}", choice.name, crate::i18n::t(&choice.description))
                                    };
                                    if ui.selectable_label(choice.name.eq_ignore_ascii_case(&f.pattern), text).clicked() {
                                        f.pattern.clone_from(&choice.name);
                                        st.saved_source = None;
                                    }
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        if ui.add_sized([30., 22.], egui::Button::new("...")).on_hover_text(crate::tl!("Browse hatch patterns")).clicked() {
                            st.gallery = true;
                        }
                    });
                    ui.end_row();
                }
                if st.edit.is_empty() {
                    ui.label(crate::tl!("Color"));
                    ui.horizontal(|ui| {
                        let hdr = &drawing.header;
                        let layer = st.layer.clone().unwrap_or_else(|| hdr.str("CLAYER", "0"));
                        let layer_color = drawing.layer(&layer).map_or(Color::WHITE, |l| l.color);
                        let color = st.color.unwrap_or_else(|| {
                            if let Some(rgb) = hdr.get("CECOLOR_RGB").and_then(|v| v.as_i64()) {
                                Color::True(cadcraft_color::Rgb::from_u32(rgb as u32))
                            } else {
                                Color::from_aci(hdr.i64("CECOLOR", 256) as i16)
                            }
                        });
                        let name = match st.color {
                            None => crate::tl!("Use current").to_owned(),
                            Some(Color::ByLayer) => crate::tl!("By layer").to_owned(),
                            Some(Color::ByBlock) => crate::tl!("By block").to_owned(),
                            Some(c) => c.name(),
                        };
                        if let Some(c) = crate::layers::color_button_resolved(
                            ui,
                            egui::Id::unique("hatch_color"),
                            color,
                            color.resolve(layer_color, Color::WHITE),
                            &name,
                            true,
                            120.,
                        ) {
                            st.color = Some(c);
                        }
                        if st.color.is_some() && ui.small_button(crate::tl!("Use current")).clicked() {
                            st.color = None;
                        }
                    });
                    ui.end_row();
                }
                if f.user_defined {
                    ui.label(crate::tl!("Swatch"));
                    // Fit several repeats in the short sample strip regardless of drawing units.
                    let (rect, _) = ui.allocate_exact_size(vec2(202., 45.), egui::Sense::hover());
                    let painter = ui.painter().with_clip_rect(rect.shrink(1.));
                    let t = Tokens::get();
                    painter.rect_filled(rect, 3., t.field);
                    for family in 0..=u8::from(f.double) {
                        let angle = f.angle.to_radians() as f32 + f32::from(family) * std::f32::consts::FRAC_PI_2;
                        let along = vec2(angle.cos(), -angle.sin());
                        let across = vec2(-along.y, along.x);
                        for i in -9..=9 {
                            let center = rect.center() + across * (i as f32 * 12.);
                            painter.line_segment([center - along * 110., center + along * 110.], egui::Stroke::new(1., t.text));
                        }
                    }
                    ui.end_row();
                } else if st.custom.is_none() {
                    ui.label(crate::tl!("Swatch"));
                    if crate::palettes::patterns::sample(ui, &st.choices, &f.pattern, 202.)
                        .on_hover_text(crate::tl!("Browse hatch patterns"))
                        .clicked()
                    {
                        st.gallery = true;
                    }
                    ui.end_row();
                }
            });
            custom_pattern_ui(ui, &mut st.custom, &mut st.capture_tile, action);
        });
        let heading = if f.user_defined { crate::tl!("Angle and spacing") } else { crate::tl!("Angle and scale") };
        group(ui, heading, 89., |ui| {
            ui.add_enabled_ui(f.user_defined || st.custom.is_some() || !f.pattern.eq_ignore_ascii_case("SOLID"), |ui| {
                ui.columns(2, |cols| {
                    if let [left, right] = cols {
                        let a = left.label(crate::tl!("Angle"));
                        left.add_sized(
                            [130., 22.],
                            egui::DragValue::new(&mut f.angle).speed(1.).range(-360.0..=360.0).clamp_existing_to_range(false).suffix("°"),
                        )
                        .labelled_by(a.id);
                        let (label, value) = if f.user_defined {
                            left.checkbox(&mut f.double, crate::tl!("Double hatch"));
                            (crate::tl!("Spacing"), &mut f.spacing)
                        } else {
                            (crate::tl!("Pattern scale"), &mut f.scale)
                        };
                        let b = right.label(label);
                        right
                            .add_sized(
                                [130., 22.],
                                egui::DragValue::new(value)
                                    .speed(if f.user_defined { 1. } else { 0.05 })
                                    .range(0.0001..=1.0e6)
                                    .clamp_existing_to_range(false),
                            )
                            .labelled_by(b.id);
                    }
                });
            });
        });
    }
    group(ui, crate::tl!("Hatch origin"), 194., |ui| {
        ui.radio_value(&mut f.specified, false, crate::tl!("Use current origin"));
        ui.radio_value(&mut f.specified, true, crate::tl!("Specified origin"));
        ui.add_enabled_ui(f.specified, |ui| {
            if ui.button(crate::tl!("Click to set new origin")).clicked() {
                *action = Action::Pick(PickMode::Origin);
            }
            if let Some([x, y]) = f.origin {
                ui.label(crate::tf!("Origin: {x}, {y}", x = num(x), y = num(y)));
            }
            let mut extents = f.origin.is_none();
            if ui.add_enabled(f.origin.is_some(), egui::Checkbox::new(&mut extents, crate::tl!("Default to boundary extents"))).changed() && extents {
                f.origin = None;
            }
            ui.add_enabled_ui(f.origin.is_none(), |ui| {
                egui::ComboBox::from_id_salt("hatch_origin_mode").selected_text(origin_label(&f.origin_mode)).show_ui(ui, |ui| {
                    for m in ORIGIN_MODES {
                        ui.selectable_value(&mut f.origin_mode, m.to_string(), origin_label(m));
                    }
                });
            });
        });
    });
}

fn options_ui(ui: &mut egui::Ui, st: &mut HatchDlgState, action: &mut Action, d: &Drawing) {
    if st.edit.len() <= 1 {
        group(ui, crate::tl!("Boundaries"), 150., |ui| {
            let pick = ui.add_sized([ui.available_width(), 30.], egui::Button::new(crate::tl!("Add: Pick points")));
            // Only set the initial focus, leaving subsequent Tab navigation alone.
            if st.edit.is_empty()
                && st.points.is_empty()
                && st.handles.is_empty()
                && !st.gallery
                && !ui.ctx().memory(|m| m.areas().visible_last_frame(&ui.layer_id()))
            {
                pick.request_focus();
            }
            if pick.clicked() {
                *action = Action::Pick(PickMode::Points);
            }
            if ui.add_sized([ui.available_width(), 30.], egui::Button::new(crate::tl!("Add: Select objects"))).clicked() {
                *action = Action::Pick(PickMode::Objects);
            }
            ui.horizontal(|ui| {
                ui.label(crate::tf!("Boundaries picked: {n}", n = st.points.len() + st.handles.len()));
                let any = !(st.points.is_empty() && st.handles.is_empty());
                if ui.add_enabled(any, egui::Button::new(crate::tl!("Clear"))).clicked() {
                    st.points.clear();
                    st.handles.clear();
                }
            });
            if !st.edit.is_empty() {
                egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    for (i, outer) in st.loop_outer.iter().enumerate() {
                        let mut remove = st.remove_loops.contains(&i);
                        let label =
                            format!("{} {} ({})", crate::tl!("Boundary"), i + 1, if *outer { crate::tl!("Outer") } else { crate::tl!("Island") });
                        if ui.checkbox(&mut remove, label).changed() {
                            if remove {
                                st.remove_loops.push(i);
                            } else {
                                st.remove_loops.retain(|n| *n != i);
                            }
                        }
                    }
                });
                ui.label(crate::tl!("Select boundaries to remove"));
            }
        });
    }
    group(ui, crate::tl!("Options"), 307., |ui| {
        ui.checkbox(&mut st.fill.associative, crate::tl!("Associative"));
        if st.edit.is_empty() {
            ui.checkbox(&mut st.separate, crate::tl!("Create separate hatches"));
            let label = ui.label(crate::tl!("Draw Order"));
            let back = crate::tl!("Send to back");
            let front = crate::tl!("Bring to front");
            egui::ComboBox::from_id_salt("hatch_order")
                .width(ui.available_width())
                .selected_text(if st.front { front } else { back })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.front, false, back);
                    ui.selectable_value(&mut st.front, true, front);
                })
                .response
                .labelled_by(label.id);
            let label = ui.label(crate::tl!("Layer"));
            egui::ComboBox::from_id_salt("hatch_layer")
                .width(ui.available_width())
                .truncate()
                .selected_text(st.layer.as_deref().unwrap_or(crate::tl!("Use current")))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.layer, None, crate::tl!("Use current"));
                    for l in d.layers.iter().filter(|l| !l.locked) {
                        if ui.selectable_label(st.layer.as_ref() == Some(&l.name), &l.name).clicked() {
                            st.layer = Some(l.name.clone());
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            ui.horizontal(|ui| {
                ui.label(crate::tl!("Transparency"));
                let mut current = st.transparency.is_none();
                if ui.checkbox(&mut current, crate::tl!("Use current")).changed() {
                    st.transparency = (!current).then_some(0);
                }
            });
            let mut value = st.transparency.unwrap_or(0);
            if ui
                .add_enabled(st.transparency.is_some(), egui::Slider::new(&mut value, 0..=90).suffix("%"))
                .accessible_name(crate::tl!("Transparency"))
                .changed()
            {
                st.transparency = Some(value);
            }
        }
        ui.separator();
        ui.label(crate::tl!("Island detection"));
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut st.fill.style, 0, crate::tl!("Normal"));
            ui.radio_value(&mut st.fill.style, 1, crate::tl!("Outer"));
            ui.radio_value(&mut st.fill.style, 2, crate::tl!("Ignore"));
        });
    });
}

#[cfg(test)]
mod tests;
