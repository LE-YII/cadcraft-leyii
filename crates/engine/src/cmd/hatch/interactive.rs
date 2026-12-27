//! HATCH, -HATCH and GRADIENT prompt state. LISP answers the published pattern
//! questions first; interactive and script input start with boundary selection.
use super::create::{add_hatches, push_objects};
use super::patfile;
use super::settings::{HatchSettings, ORIGIN_KW, OriginMode};
use super::trace::{loops_at, loops_from_handles};
use crate::cmd::machines::number;
use crate::{Accept, Input, Interactive, Picker, Prompt, Result, Session, Step};
use cadcraft_doc::library::{MIN_HATCH_PATTERN_SCALE, is_supported_hatch_pattern_scale};
use cadcraft_doc::{EntityKind, HatchLoop};
use cadcraft_geom::Vec2;
use serde_json::Value;

/// Whether `t` answers the pattern prompt with the user-defined form (U, User, User defined), as
/// AutoCAD's HATCH takes it from an AutoLISP routine.
fn user_pattern_keyword(t: &str) -> bool {
    matches!(t.trim().to_ascii_lowercase().replace([' ', '-', '_'], "").as_str(), "u" | "user" | "userdefined")
}

/// What a HATCH sub-prompt asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HatchAsk {
    Pattern,
    Scale,
    Angle,
    /// The user-defined pattern's line angle: the same answer as [`HatchAsk::Angle`], asked as
    /// AutoCAD's user-defined hatch asks it.
    UserAngle,
    /// The user-defined pattern's spacing between its lines (stored as the hatch's scale).
    Spacing,
    /// "Double hatch area?": a second family of lines at right angles.
    Double,
    Origin,
}

pub(super) struct HatchM {
    gradient: bool,
    /// An AutoLISP routine's `(command …)` call started HATCH ([`Session::lisp_program_input`]): the
    /// published command-line sequence (the pattern or the user-defined form, then its values, then the
    /// objects) rather than a boundary picked first, as a person and a script's own HATCH line do.
    legacy: bool,
    settings: HatchSettings,
    /// Loops by pick (one hatch each when separate).
    loops: Vec<Vec<HatchLoop>>,
    asking: Option<HatchAsk>,
    /// The pattern was asked by the Pattern option: its scale and angle follow, as at AutoCAD's
    /// -HATCH Properties.
    properties: bool,
    /// "Select objects" mode instead of "Pick internal point"; the next HATCH starts in it again.
    selecting: bool,
}

impl HatchM {
    pub(super) fn new(s: &Session, gradient: bool, legacy: bool) -> Self {
        HatchM {
            gradient,
            legacy: legacy && !gradient,
            settings: HatchSettings::from(s, &Value::Null, gradient),
            loops: Vec::new(),
            asking: None,
            properties: false,
            selecting: s.person_input() && s.last_used.hatch_select,
        }
    }
    /// Switch the boundary mode. Only a person's choice is remembered: a routine's would change
    /// where the person's next HATCH starts.
    fn set_mode(&mut self, s: &mut Session, selecting: bool) {
        self.selecting = selecting;
        if s.person_input() {
            s.last_used.hatch_select = selecting;
        }
    }
    fn finish(&mut self, s: &mut Session) -> Result<Step> {
        add_hatches(s, &self.settings, std::mem::take(&mut self.loops), false)?;
        Ok(Step::Done)
    }
    fn set_origin(&mut self, s: &mut Session, origin: Option<Vec2>, mode: OriginMode) -> Result<()> {
        let h = &mut s.doc_mut()?.header;
        if let Some(o) = origin.filter(|o| o.is_finite()) {
            self.settings.origin = o;
            h.set("HPORIGIN", cadcraft_doc::HVal::Point(o.to3(0.0)));
        }
        self.settings.origin_mode = mode;
        h.set_i64("HPORIGINMODE", mode.index());
        Ok(())
    }
    /// Take an answer to sub-prompt `a`; false when it was refused.
    fn answer(&mut self, s: &mut Session, a: HatchAsk, t: &str) -> Result<bool> {
        match a {
            HatchAsk::Pattern => {
                let t = t.trim();
                // "?": the patterns there are, as AutoCAD lists them; the pattern is asked again.
                if t == "?" {
                    s.echo(format!("Available patterns: {}", patfile::names().join(", ")));
                    return Ok(false);
                }
                // The user-defined form asks for its lines next, not a named pattern's scale and angle.
                if self.legacy && user_pattern_keyword(t) {
                    self.settings.pattern = cadcraft_doc::library::USER_PATTERN.to_string();
                    self.settings.user_spacing = s.last_used.hatch_spacing;
                    self.settings.double = s.last_used.hatch_double;
                    return Ok(true);
                }
                let file = patfile::typed_file(s, t);
                let explicit = file.is_some();
                let up = match file {
                    // Nothing loaded from it: the pattern is asked again.
                    Some(n) if n.is_empty() => return Ok(false),
                    Some(n) => n,
                    None => t.to_ascii_uppercase(),
                };
                let local = if explicit { None } else { patfile::drawing_lines(s.doc()?, &up) };
                if local.is_some() || patfile::pattern_exists(&up) {
                    self.settings.lines = local.unwrap_or_else(|| patfile::lines_for(&up));
                    self.settings.pattern = up.clone();
                    // A named pattern, SOLID included, is not the user-defined one.
                    self.settings.double = false;
                    s.doc_mut()?.header.set_str("HPNAME", &up);
                } else {
                    s.echo(format!("Unknown pattern {up}. Available: {}", patfile::names().join(", ")));
                    return Ok(false);
                }
            }
            HatchAsk::Scale => {
                let Some(v) = number(t).filter(|v| v.is_finite() && *v > 0.0) else {
                    s.echo("Value must be positive and nonzero.");
                    return Ok(false);
                };
                s.doc_mut()?.header.set_f64("HPSCALE", v);
                self.settings.scale = v;
            }
            HatchAsk::Spacing => {
                let Some(spacing) = number(t).filter(|v| is_supported_hatch_pattern_scale(*v)) else {
                    s.echo(format!("Hatch spacing must be greater than {MIN_HATCH_PATTERN_SCALE:e} drawing units."));
                    return Ok(false);
                };
                self.settings.user_spacing = spacing;
                s.last_used.hatch_spacing = spacing;
            }
            HatchAsk::Angle | HatchAsk::UserAngle => {
                // Turns the pattern from the X axis (not from ANGBASE), clockwise when ANGDIR is 1.
                let Some(a) = s.angle_settings().rotation(t).filter(|a| a.is_finite()) else { return Ok(false) };
                self.settings.angle = a;
                s.doc_mut()?.header.set_f64("HPANG", a);
            }
            HatchAsk::Double => {
                self.settings.double = match t.trim().to_ascii_lowercase().as_str() {
                    "y" | "yes" => true,
                    "n" | "no" => false,
                    _ => return Ok(false),
                };
                s.last_used.hatch_double = self.settings.double;
            }
            HatchAsk::Origin => {
                let mode = match t {
                    "Bottom left" => OriginMode::BottomLeft,
                    "bottom Right" => OriginMode::BottomRight,
                    "Top left" => OriginMode::TopLeft,
                    "top riGht" => OriginMode::TopRight,
                    "Center" => OriginMode::Center,
                    _ => OriginMode::Current,
                };
                self.set_origin(s, None, mode)?;
            }
        }
        Ok(true)
    }

    /// The angle prompt `msg` with the current angle as its default, offered as it would be typed.
    fn angle_prompt(&self, s: &Session, msg: &str) -> Prompt {
        let (au, ap) = s.try_doc().map(|d| (d.header.i64("AUNITS", 0), d.header.i64("AUPREC", 0))).unwrap_or((0, 0));
        // Offered as it would be typed: clockwise is positive when ANGDIR is 1.
        let a = if s.angle_settings().clockwise { -self.settings.angle } else { self.settings.angle };
        Prompt::new(msg, Accept::NUMBER).default(crate::units::format_angle(a, au, ap))
    }

    /// The sub-prompt that follows `a` (`taken`: its answer was taken). The Pattern option goes
    /// on, as AutoCAD 2024's -HATCH Properties does, from the pattern name to its scale and then
    /// its angle (a solid fill has neither), and asks again for a pattern or a value it refused.
    /// The user-defined form goes instead to its lines' angle, their spacing and the double answer.
    fn after(&self, a: HatchAsk, taken: bool) -> Option<HatchAsk> {
        if !self.properties {
            return None;
        }
        match a {
            _ if !taken => Some(a),
            HatchAsk::Pattern if cadcraft_doc::library::is_user_pattern(&self.settings.pattern) => Some(HatchAsk::UserAngle),
            HatchAsk::UserAngle => Some(HatchAsk::Spacing),
            HatchAsk::Spacing => Some(HatchAsk::Double),
            HatchAsk::Pattern if self.settings.pattern != "SOLID" => Some(HatchAsk::Scale),
            HatchAsk::Scale => Some(HatchAsk::Angle),
            _ => None,
        }
    }
}

impl Interactive for HatchM {
    fn name(&self) -> &'static str {
        if self.gradient { "GRADIENT" } else { "HATCH" }
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        s.echo(format!(
            "Current pattern: {}  Scale: {:.4}  Angle: {:.0}",
            self.settings.pattern,
            self.settings.scale,
            self.settings.angle.to_degrees()
        ));
        if self.legacy {
            // A routine answers the published questions first: the pattern, how it is drawn, then the
            // boundary objects. A person picks the boundary first, and so does a script's own line.
            self.asking = Some(HatchAsk::Pattern);
            self.properties = true;
            self.selecting = true;
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        // The sub-prompts offer the current value: Enter keeps it.
        match self.asking {
            Some(HatchAsk::Pattern) => {
                let p = Prompt::new("Enter a pattern name", Accept::TEXT)
                    .default(self.settings.pattern.clone())
                    .picker(Picker::HatchPattern(self.settings.pattern.clone()));
                return if self.gradient {
                    p
                } else if self.legacy {
                    // The published command-line answers: a pattern, a solid fill, the user-defined
                    // form, or the pattern list.
                    p.kw(&["?", "Solid", "User defined"])
                } else {
                    p.kw(&["Solid"])
                };
            }
            Some(HatchAsk::Scale) => {
                return Prompt::new("Specify a scale for the hatch pattern", Accept::NUMBER).default(format!("{:.4}", self.settings.scale));
            }
            Some(HatchAsk::Angle) => return self.angle_prompt(s, "Specify an angle for the hatch pattern"),
            Some(HatchAsk::UserAngle) => return self.angle_prompt(s, "Specify an angle for the hatch lines"),
            Some(HatchAsk::Spacing) => {
                return Prompt::new("Specify a spacing between the lines", Accept::NUMBER).default(self.settings.user_spacing.to_string());
            }
            Some(HatchAsk::Double) => {
                return Prompt::new("Double hatch area?", Accept::TEXT).kw(&["Yes", "No"]).default(if self.settings.double { "Y" } else { "N" });
            }
            Some(HatchAsk::Origin) => return Prompt::new("Specify the pattern origin", Accept::POINT).kw(&ORIGIN_KW).default("Use current"),
            None => {}
        }
        // The pattern picker stays offered while boundaries are picked: a choice sets the pattern.
        let picker = |p: Prompt| if self.gradient { p } else { p.picker(Picker::HatchPattern(self.settings.pattern.clone())) };
        if self.selecting {
            return picker(Prompt::new("Select objects", Accept::SELECT).kw(&[
                "picK internal point",
                "Undo",
                "seTtings",
                "sCale",
                "Angle",
                "Origin",
                "sEparate",
            ]));
        }
        picker(Prompt::new("Pick internal point", Accept::POINT).kw(&[
            "Select objects",
            "Undo",
            "seTtings",
            "Pattern",
            "sCale",
            "Angle",
            "Origin",
            "sEparate",
        ]))
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Some(a) = self.asking.take() {
            let taken = match &i {
                Input::Point(p) if a == HatchAsk::Origin => {
                    self.set_origin(s, Some(*p), OriginMode::Current)?;
                    true
                }
                Input::Keyword(k) if a == HatchAsk::Pattern && k == "Solid" => self.answer(s, a, "SOLID")?,
                Input::Text(t) | Input::Keyword(t) => self.answer(s, a, t)?,
                // Enter keeps the current value; a point or a pick answers none of these prompts.
                Input::Enter => true,
                _ => false,
            };
            self.asking = self.after(a, taken);
            self.properties &= self.asking.is_some();
            return Ok(Step::Continue);
        }
        match i {
            Input::Point(p) if !self.selecting => {
                match loops_at(s, p) {
                    Ok(l) => {
                        s.echo(format!("Analyzing the selected data... {} loop(s)", l.len()));
                        self.loops.push(l);
                    }
                    Err(e) => s.echo(e.to_string()),
                }
                Ok(Step::Continue)
            }
            Input::Pick(hs) => {
                match loops_from_handles(s, &hs) {
                    Ok(l) => {
                        s.echo(format!("{} found", hs.len()));
                        push_objects(&mut self.loops, l, self.settings.separate);
                    }
                    Err(e) => s.echo(e.to_string()),
                }
                Ok(Step::Continue)
            }
            Input::Keyword(k) => {
                match k.as_str() {
                    "Select objects" => self.set_mode(s, true),
                    "picK internal point" => self.set_mode(s, false),
                    "Undo" => self.loops.clear(),
                    "Pattern" | "seTtings" => {
                        self.asking = Some(HatchAsk::Pattern);
                        self.properties = !self.gradient;
                    }
                    "sCale" => {
                        let ask = if cadcraft_doc::library::is_user_pattern(&self.settings.pattern) { HatchAsk::Spacing } else { HatchAsk::Scale };
                        self.asking = Some(ask);
                    }
                    "Angle" => self.asking = Some(HatchAsk::Angle),
                    "Origin" => self.asking = Some(HatchAsk::Origin),
                    "sEparate" => {
                        self.settings.separate = !self.settings.separate;
                        s.doc_mut()?.header.set_i64("HPSEPARATE", i64::from(self.settings.separate));
                        s.echo(if self.settings.separate { "Separate hatches: on" } else { "Separate hatches: off" });
                    }
                    _ => {}
                }
                Ok(Step::Continue)
            }
            // A pattern chosen in the picker while boundaries are picked.
            Input::Text(t) if !self.gradient => {
                let _ = self.answer(s, HatchAsk::Pattern, &t)?;
                Ok(Step::Continue)
            }
            // Enter ends boundary picking in either mode and creates the hatch.
            Input::Enter => self.finish(s),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, _c: Vec2) -> Vec<EntityKind> {
        if self.loops.is_empty() {
            return Vec::new();
        }
        if self.settings.separate {
            return self.loops.iter().filter(|g| !g.is_empty()).map(|g| self.settings.hatch(s, g.clone())).collect();
        }
        vec![self.settings.hatch(s, self.loops.iter().flatten().cloned().collect())]
    }
}
