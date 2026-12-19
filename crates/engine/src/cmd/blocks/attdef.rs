//! ATTDEF: JSON creation and shared text placement.
//! -ATTDEF at the command line, as AutoCAD 2024 runs it (accoreconsole): the attribute modes
//! (kept in AFLAGS), the tag, prompt and default value (a constant attribute's value instead),
//! then the text's point, justification, style, height and rotation.

use crate::cmd::curves::KW;
use crate::cmd::draw::justify;
use crate::cmd::helpers::v3;
use crate::cmd::machines::number;
use crate::cmd::{bad, bool_or, f64_or, point_req, str_param};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::{Attrib, AttribModes, EntityKind, HAlign, Text, VAlign};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

/// The current text style (TEXTSTYLE).
fn current_text_style(s: &Session) -> String {
    s.doc().map(|d| d.header.str("TEXTSTYLE", "Standard")).unwrap_or_else(|_| "Standard".into())
}

/// A text style's name as the table spells it, with the width factor, the oblique angle and the
/// Backwards and Upside down effects an attribute definition takes from it (the renderer uses the
/// entity's own values).
type StyleValues = (String, f64, f64, (bool, bool));

/// The [`StyleValues`] of the style named `name`. `None` when the drawing has no such style.
fn style_values(s: &Session, name: &str) -> Result<Option<StyleValues>> {
    Ok(s.doc()?.text_style(name).map(|t| (t.name.clone(), t.width_factor, t.oblique, (t.backwards, t.upside_down))))
}

/// The current text style (TEXTSTYLE) with its width factor and oblique angle.
fn current_style_values(s: &Session) -> StyleValues {
    let name = current_text_style(s);
    style_values(s, &name).ok().flatten().unwrap_or((name, 1.0, 0.0, (false, false)))
}

/// A justification code as `-ATTDEF` takes it, typed or in `justify`. Align and Fit run between
/// two baseline points; `attdef` has one, so it can't express them.
fn attdef_justify(code: &str) -> Result<(HAlign, VAlign)> {
    let j = justify(code.trim()).ok_or_else(|| bad("attdef", "unknown justification"))?;
    if matches!(j.0, HAlign::Aligned | HAlign::Fit) {
        return Err(bad("attdef", "Align and Fit need two points, which attdef doesn't take yet; use L, C, R, M or TL … BR"));
    }
    Ok(j)
}

/// The named text style with its width factor and oblique angle, or the error both the JSON form
/// and the typed `Style` option give for a style the drawing doesn't have.
fn resolve_style(s: &Session, name: &str) -> Result<StyleValues> {
    style_values(s, name)?.ok_or_else(|| bad("attdef", format!("no text style \"{name}\"")))
}

/// An optional string parameter: absent or null is `None`, a string is `Some`, anything else is
/// an error rather than being ignored.
fn opt_str_param<'a>(cmd: &str, p: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(v)) => Ok(Some(v)),
        Some(v) => Err(bad(cmd, format!("`{key}` must be a string, got {v}"))),
    }
}

/// Justified text keeps its insertion point as the alignment point, just as TEXT does.
fn attribute_text(at: Vec2, height: f64, value: String, rotation: f64, j: (HAlign, VAlign), style: StyleValues) -> Text {
    let (halign, valign) = j;
    let (style, width_factor, oblique, (backwards, upside_down)) = style;
    let left = halign == HAlign::Left && valign == VAlign::Baseline;
    Text {
        insert: v3(at),
        align_pt: if left { None } else { Some(v3(at)) },
        height,
        value,
        rotation,
        width_factor,
        oblique,
        style,
        halign,
        valign,
        backwards,
        upside_down,
    }
}

pub(super) fn run_attdef(s: &mut Session, p: &Value) -> Result<Value> {
    let tag = str_param(p, "tag").ok_or_else(|| bad("attdef", "`tag` is required"))?;
    if tag.contains(' ') || tag.is_empty() {
        return Err(bad("attdef", "tag must be non-empty without spaces"));
    }
    let at = point_req("attdef", p, "at")?;
    let h = f64_or(p, "height", s.doc()?.header.f64("TEXTSIZE", 0.2));
    // Justification and text style as TEXT and MTEXT take them (#1658).
    let j = attdef_justify(opt_str_param("attdef", p, "justify")?.unwrap_or("L"))?;
    let style = match opt_str_param("attdef", p, "style")? {
        Some(n) => resolve_style(s, n)?,
        None => current_style_values(s),
    };
    let (prompt, default) = (str_param(p, "prompt").unwrap_or(tag), str_param(p, "default").unwrap_or(""));
    let k = EntityKind::AttDef(Attrib {
        tag: tag.to_ascii_uppercase(),
        text: attribute_text(at, h, default.into(), 0.0, j, style),
        invisible: bool_or(p, "invisible", false),
        constant: false,
        prompt: prompt.into(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    });
    Ok(json!({ "handle": s.add_entity(k)?.hex() }))
}

/// AFLAGS bits, as AutoCAD numbers the modes.
const INVISIBLE: i64 = 1;
const CONSTANT: i64 = 2;
const VERIFY: i64 = 4;
const PRESET: i64 = 8;
const LOCK: i64 = 16;
const MULTILINE: i64 = 32;

const MODES: [&str; 7] = ["Invisible", "Constant", "Verify", "Preset", "Lock position", "Annotative", "Multiple lines"];
const JUSTIFY: [&str; 15] = ["Left", "Center", "Right", "Align", "Middle", "Fit", "TL", "TC", "TR", "ML", "MC", "MR", "BL", "BC", "BR"];

/// Where -ATTDEF is in its prompts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Ask {
    #[default]
    Modes,
    Tag,
    Prompt,
    Value,
    Point,
    Justify,
    Style,
    Height,
    Rotation,
}

pub(super) struct AttdefM {
    ask: Ask,
    flags: i64,
    tag: String,
    prompt: String,
    value: String,
    justify: (HAlign, VAlign),
    style: String,
    at: Vec2,
    height: f64,
}

impl Default for AttdefM {
    fn default() -> Self {
        AttdefM {
            ask: Ask::Modes,
            flags: LOCK,
            tag: String::new(),
            prompt: String::new(),
            value: String::new(),
            justify: (HAlign::Left, VAlign::Baseline),
            style: "Standard".into(),
            at: Vec2::ZERO,
            height: 0.0,
        }
    }
}

impl AttdefM {
    fn echo_modes(&self, s: &mut Session) {
        let yn = |bit: i64| if self.flags & bit != 0 { "Y" } else { "N" };
        s.echo("Current attribute modes:");
        s.echo(format!(
            "Invisible={}  Constant={}  Verify={}  Preset={}  Lock position={}  Annotative=N  Multiple line={}",
            yn(INVISIBLE),
            yn(CONSTANT),
            yn(VERIFY),
            yn(PRESET),
            yn(LOCK),
            yn(MULTILINE)
        ));
    }

    fn echo_style(&self, s: &mut Session) -> Result<()> {
        let th = s.doc()?.header.f64("TEXTSIZE", 0.2);
        s.echo(format!("Current text style:  \"{}\"  Text height:  {th:.4}  Justify:  {}", self.style, justify_name(self.justify)));
        Ok(())
    }

    fn point_prompt(&self) -> &'static str {
        match self.justify {
            (HAlign::Center, VAlign::Baseline) => "Specify center point of text",
            (HAlign::Right, VAlign::Baseline) => "Specify right endpoint of text baseline",
            (HAlign::Middle, _) | (HAlign::Center, VAlign::Middle) => "Specify middle point of text",
            (HAlign::Left, VAlign::Top) => "Specify top-left point of text",
            (HAlign::Center, VAlign::Top) => "Specify top-center point of text",
            (HAlign::Right, VAlign::Top) => "Specify top-right point of text",
            (HAlign::Left, VAlign::Middle) => "Specify middle-left point of text",
            (HAlign::Right, VAlign::Middle) => "Specify middle-right point of text",
            (HAlign::Left, VAlign::Bottom) => "Specify bottom-left point of text",
            (HAlign::Center, VAlign::Bottom) => "Specify bottom-center point of text",
            (HAlign::Right, VAlign::Bottom) => "Specify bottom-right point of text",
            _ => "Specify start point of text",
        }
    }

    fn finish(&mut self, s: &mut Session, rotation: f64) -> Result<Step> {
        let style = resolve_style(s, &self.style)?;
        s.add_entity(EntityKind::AttDef(Attrib {
            tag: self.tag.to_uppercase(),
            text: attribute_text(self.at, self.height, std::mem::take(&mut self.value), rotation, self.justify, style),
            invisible: self.flags & INVISIBLE != 0,
            constant: self.flags & CONSTANT != 0,
            prompt: std::mem::take(&mut self.prompt),
            props: Default::default(),
            multiline: None,
            modes: AttribModes {
                verify: self.flags & VERIFY != 0,
                preset: self.flags & PRESET != 0,
                lock_position: self.flags & LOCK != 0,
                hidden: false,
            },
        }))?;
        Ok(Step::Done)
    }
}

/// The justification's name in "Current text style: … Justify: …".
fn justify_name(j: (HAlign, VAlign)) -> &'static str {
    JUSTIFY.into_iter().find(|k| justify(k) == Some(j)).unwrap_or("Left")
}

impl Interactive for AttdefM {
    fn name(&self) -> &'static str {
        "ATTDEF"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let d = s.doc()?;
        self.flags = d.header.i64("AFLAGS", LOCK);
        self.style = d.header.str("TEXTSTYLE", "Standard");
        self.echo_modes(s);
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match self.ask {
            Ask::Modes => Prompt::new("Enter an option to change", KW).kw(&MODES).default("done"),
            Ask::Tag => Prompt::new("Enter attribute tag name", Accept::TEXT),
            Ask::Prompt => Prompt::new("Enter attribute prompt", Accept::TEXT),
            Ask::Value if self.flags & CONSTANT != 0 => Prompt::new("Enter attribute value", Accept::TEXT),
            Ask::Value => Prompt::new("Enter default attribute value", Accept::TEXT),
            // Once a justification is chosen AutoCAD asks for its point alone.
            Ask::Point if self.justify == (HAlign::Left, VAlign::Baseline) => {
                Prompt::new(self.point_prompt(), Accept::POINT).kw(&["Justify", "Style"])
            }
            Ask::Point => Prompt::new(self.point_prompt(), Accept::POINT),
            Ask::Justify => crate::cmd::draw::justify_prompt(false),
            Ask::Style => Prompt::new("Enter style name", Accept::TEXT).kw(&["?"]).default(self.style.clone()),
            Ask::Height => {
                let th = s.doc().map(|d| d.header.f64("TEXTSIZE", 0.2)).unwrap_or(0.2);
                Prompt::new("Specify height", Accept::POINT_OR_NUMBER).default(format!("{th:.4}")).base(self.at)
            }
            Ask::Rotation => Prompt::new("Specify rotation angle of text", Accept::POINT_OR_NUMBER).default("0").base(self.at),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.ask {
            Ask::Modes => match &i {
                Input::Keyword(k) => {
                    let bit = match k.as_str() {
                        "Invisible" => INVISIBLE,
                        "Constant" => CONSTANT,
                        "Verify" => VERIFY,
                        "Preset" => PRESET,
                        "Lock position" => LOCK,
                        _ => {
                            s.echo(format!("{k} attributes are not available yet."));
                            return Ok(Step::Continue);
                        }
                    };
                    self.flags ^= bit;
                    s.doc_mut()?.header.set_i64("AFLAGS", self.flags);
                    self.echo_modes(s);
                }
                Input::Enter => self.ask = Ask::Tag,
                Input::Text(_) => s.echo("Invalid option keyword."),
                _ => {}
            },
            Ask::Tag => match &i {
                // AutoCAD takes spaces in a tag here, and upper-cases it.
                Input::Text(t) if !t.trim().is_empty() => {
                    self.tag = t.trim().to_string();
                    self.ask = if self.flags & CONSTANT != 0 { Ask::Value } else { Ask::Prompt };
                }
                Input::Text(_) | Input::Enter => s.echo("Tag cannot be null"),
                _ => {}
            },
            Ask::Prompt | Ask::Value => {
                let t = match i {
                    Input::Text(t) => t,
                    Input::Enter => String::new(),
                    _ => return Ok(Step::Continue),
                };
                if self.ask == Ask::Prompt {
                    self.prompt = t;
                    self.ask = Ask::Value;
                } else {
                    self.value = t;
                    self.echo_style(s)?;
                    self.ask = Ask::Point;
                }
            }
            Ask::Point => match i {
                Input::Point(p) => {
                    self.at = p;
                    self.ask = Ask::Height;
                }
                Input::Keyword(k) if k == "Justify" => self.ask = Ask::Justify,
                Input::Keyword(_) => self.ask = Ask::Style,
                _ => {}
            },
            Ask::Justify => {
                // A justification goes on to its point; anything else is asked again.
                if let Input::Keyword(k) | Input::Text(k) = &i {
                    match justify(k) {
                        // Aligned and fitted text take two points: not here yet.
                        Some((HAlign::Aligned | HAlign::Fit, _)) => s.echo("Align and Fit are not available here yet."),
                        Some(j) => {
                            self.justify = j;
                            self.ask = Ask::Point;
                        }
                        None => s.echo("Invalid option keyword."),
                    }
                }
            }
            Ask::Style => {
                let name = match i {
                    Input::Enter => self.style.clone(),
                    Input::Text(t) | Input::Keyword(t) => t.trim().to_string(),
                    _ => return Ok(Step::Continue),
                };
                if name == "?" {
                    let names: Vec<String> = s.doc()?.text_styles.iter().map(|st| st.name.clone()).collect();
                    s.echo(format!("Text styles: {}", names.join(", ")));
                    return Ok(Step::Continue);
                }
                match s.doc()?.text_style(&name).map(|st| st.name.clone()) {
                    Some(n) => {
                        self.style = n;
                        self.echo_style(s)?;
                        self.ask = Ask::Point;
                    }
                    None => s.echo(format!("Cannot find text style \"{name}\".")),
                }
            }
            Ask::Height => {
                let th = s.doc()?.header.f64("TEXTSIZE", 0.2);
                let h = match &i {
                    Input::Enter => th,
                    Input::Point(p) => self.at.dist(*p),
                    // A distance, as TEXT takes its height (1'6" in feet and inches, too).
                    Input::Text(t) => number(t).unwrap_or(0.0),
                    _ => return Ok(Step::Continue),
                };
                if !(h.is_finite() && h > 0.0) {
                    s.echo("Requires a positive height.");
                    return Ok(Step::Continue);
                }
                self.height = h;
                s.doc_mut()?.header.set_f64("TEXTSIZE", h);
                self.ask = Ask::Rotation;
            }
            Ask::Rotation => {
                let r = match &i {
                    Input::Enter => 0.0,
                    Input::Point(p) => self.at.angle_to(*p),
                    Input::Text(t) => match s.angle_settings().direction(t) {
                        Some(a) => a,
                        None => {
                            s.echo("Requires an angle.");
                            return Ok(Step::Continue);
                        }
                    },
                    _ => return Ok(Step::Continue),
                };
                return self.finish(s, r);
            }
        }
        Ok(Step::Continue)
    }
}
