//! LAYOUT / -LAYOUT typed at the command line: one option, then the layout name(s) it needs.
//! Every option runs the `layout.*` command bodies, so validation matches the JSON form and the
//! command is one undo step.

use cadcraft_doc::{EntityKind, Space};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::super::find_command;
use super::super::qselect::wildcard;
use super::params::{current_layout, layout_name};
use super::tabs::{self, check_name, next_layout_name, run_new};
use super::template::Source;
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

const OPTIONS: &[&str] = &["Copy", "Delete", "New", "Template", "Rename", "SAveas", "Set", "?"];

/// Keyword-only: spaces separate inputs.
const KW: Accept = Accept { point: false, number: false, text: false, select: false, enter: true };

#[derive(Clone, Debug, Default)]
enum Stage {
    #[default]
    Option,
    CopyFrom,
    CopyTo(String),
    Delete,
    New,
    RenameFrom,
    RenameTo(String),
    Set,
    SaveasLayout,
    SaveasFile(String),
    TemplateFile,
    TemplateLayouts(Source),
    List,
}

#[derive(Default)]
pub struct LayoutM {
    stage: Stage,
}

/// The name typed at a name prompt (`None` for Enter, which takes the default).
fn typed_name(i: &Input) -> Option<String> {
    match i {
        Input::Text(t) | Input::Keyword(t) => Some(t.trim().to_string()).filter(|t| !t.is_empty()),
        _ => None,
    }
}

/// An engine refusal as a re-prompt message (no `invalid parameters for …` prefix).
fn retry(e: EngineError) -> EngineError {
    match e {
        EngineError::BadParams { msg, .. } => EngineError::Other(msg),
        other => other,
    }
}

fn need(name: Option<String>) -> Result<String> {
    name.ok_or_else(|| EngineError::Other("Requires a layout name.".into()))
}

impl LayoutM {
    /// LAYOUT.TEMPLATE: as LAYOUT once Template is chosen.
    pub(super) fn from_template() -> Self {
        LayoutM { stage: Stage::TemplateFile }
    }

    fn option(&mut self, k: &str) -> Result<Step> {
        self.stage = match k {
            "Copy" => Stage::CopyFrom,
            "Delete" => Stage::Delete,
            "New" => Stage::New,
            "Rename" => Stage::RenameFrom,
            "Set" => Stage::Set,
            "SAveas" => Stage::SaveasLayout,
            "Template" => Stage::TemplateFile,
            "?" => Stage::List,
            _ => return Err(EngineError::Other("Invalid option keyword.".into())),
        };
        Ok(Step::Continue)
    }

    fn list(s: &mut Session, pat: &str) -> Result<()> {
        let d = s.doc()?;
        let mut ls: Vec<_> = d.layouts.iter().collect();
        ls.sort_by_key(|l| l.tab_order);
        let pats: Vec<&str> = pat.split(',').map(str::trim).filter(|p| !p.is_empty()).take(1000).collect();
        let pats = if pats.is_empty() { vec!["*"] } else { pats };
        let names: Vec<String> = ls.iter().filter(|l| pats.iter().any(|p| wildcard(p, &l.name))).map(|l| l.name.clone()).collect();
        let current = s.layout_space().tab_name().to_string();
        s.echo(format!("Active Layout: {current}"));
        if names.is_empty() {
            s.echo(format!("No layout matches \"{pat}\"."));
        }
        for n in names {
            s.echo(format!("Layout: {n}"));
        }
        Ok(())
    }
}

impl Interactive for LayoutM {
    fn name(&self) -> &'static str {
        "LAYOUT"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let cur = current_layout(s);
        let with_cur = |p: Prompt| match &cur {
            Some(c) => p.default(c.clone()),
            None => p,
        };
        match &self.stage {
            Stage::Option => Prompt::new("Enter layout option", KW).kw(OPTIONS).default("set"),
            Stage::CopyFrom => with_cur(Prompt::new("Enter name of layout to copy", Accept::TEXT)),
            Stage::CopyTo(from) => {
                let next = s.try_doc().and_then(|d| tabs::next_copy_name(d, from));
                let p = Prompt::new("Enter layout name for copy", Accept::TEXT);
                match next {
                    Some(n) => p.default(n),
                    None => p,
                }
            }
            Stage::Delete => with_cur(Prompt::new("Enter name of layout to delete", Accept::TEXT)),
            Stage::New => new_name_prompt(s),
            Stage::RenameFrom => with_cur(Prompt::new("Enter layout to rename", Accept::TEXT)),
            Stage::RenameTo(_) => Prompt::new("Enter new layout name", Accept::TEXT),
            Stage::Set => {
                let tab = s.layout_space().tab_name().to_string();
                Prompt::new("Enter layout to make current", Accept::TEXT).default(tab)
            }
            Stage::SaveasLayout => with_cur(Prompt::new("Enter layout to save to template", Accept::TEXT)),
            Stage::SaveasFile(layout) => Prompt::new("Enter template file name", Accept::TEXT).default(super::saveas::default_path(s, layout)),
            Stage::TemplateFile => Prompt::new("Enter template or drawing file name", Accept::TEXT),
            Stage::TemplateLayouts(_) => Prompt::new("Enter layout name(s) to add or [?]", Accept::TEXT).default("*"),
            Stage::List => Prompt::new("Enter layout name(s) to list", Accept::TEXT).default("*"),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        let name = typed_name(&i);
        match self.stage.clone() {
            Stage::Option => match i {
                Input::Enter => {
                    self.stage = Stage::Set;
                    Ok(Step::Continue)
                }
                Input::Keyword(k) => self.option(&k),
                _ => Err(EngineError::Other("Invalid option keyword.".into())),
            },
            Stage::CopyFrom => {
                let from = need(name.or_else(|| current_layout(s)))?;
                let from = layout_name("layout.copy", s.doc()?, &from).map_err(retry)?;
                self.stage = Stage::CopyTo(from);
                Ok(Step::Continue)
            }
            Stage::CopyTo(from) => {
                let mut p = json!({ "from": from });
                if let (Some(n), Some(o)) = (name, p.as_object_mut()) {
                    o.insert("to".into(), json!(n));
                }
                let r = tabs::run_copy(s, &p).map_err(retry)?;
                let to = r.get("name").and_then(Value::as_str).unwrap_or_default();
                s.echo(format!("Layout \"{from}\" copied to \"{to}\"."));
                Ok(Step::Done)
            }
            Stage::Delete => {
                let n = need(name.or_else(|| current_layout(s)))?;
                let r = tabs::run_delete(s, &json!({ "name": n })).map_err(retry)?;
                let gone = r.get("deleted").and_then(Value::as_str).unwrap_or_default();
                s.echo(format!("Layout \"{gone}\" deleted."));
                Ok(Step::Done)
            }
            Stage::New => {
                let p = match name {
                    Some(n) => json!({ "name": n }),
                    None => json!({}),
                };
                run_new(s, &p).map_err(retry)?;
                Ok(Step::Done)
            }
            Stage::RenameFrom => {
                let from = need(name.or_else(|| current_layout(s)))?;
                let from = layout_name("layout.rename", s.doc()?, &from).map_err(retry)?;
                self.stage = Stage::RenameTo(from);
                Ok(Step::Continue)
            }
            Stage::RenameTo(from) => {
                let to = need(name)?;
                tabs::run_rename(s, &json!({ "from": from, "to": to })).map_err(retry)?;
                Ok(Step::Done)
            }
            Stage::Set => {
                let n = match name {
                    Some(n) => n,
                    None => s.layout_space().tab_name().to_string(),
                };
                let set = find_command("layout.set").ok_or_else(|| EngineError::UnknownCommand("layout.set".into()))?;
                (set.run)(s, &json!({ "name": n })).map_err(retry)?;
                Ok(Step::Done)
            }
            Stage::SaveasLayout => {
                let n = need(name.or_else(|| current_layout(s)))?;
                let n = layout_name("layout.saveas", s.doc()?, &n).map_err(retry)?;
                self.stage = Stage::SaveasFile(n);
                Ok(Step::Continue)
            }
            Stage::SaveasFile(layout) => {
                let path = name.unwrap_or_else(|| super::saveas::default_path(s, &layout));
                let r = super::saveas::run_saveas(s, &json!({ "name": layout, "path": path })).map_err(retry)?;
                let path = r.get("path").and_then(Value::as_str).unwrap_or_default();
                s.echo(format!("Layout \"{layout}\" saved to template \"{path}\"."));
                Ok(Step::Done)
            }
            Stage::TemplateFile => {
                let path = name.ok_or_else(|| EngineError::Other("Requires a file name.".into()))?;
                self.stage = Stage::TemplateLayouts(Source::open(&path).map_err(retry)?);
                Ok(Step::Continue)
            }
            Stage::TemplateLayouts(source) => {
                let name = name.unwrap_or_else(|| "*".into());
                if name == "?" {
                    for n in source.names() {
                        s.echo(format!("Layout: {n}"));
                    }
                    return Ok(Step::Continue);
                }
                let names = source.matching(&name).map_err(retry)?;
                let r = source.add(s, &names).map_err(retry)?;
                super::template::report(s, &r);
                Ok(Step::Done)
            }
            Stage::List => {
                Self::list(s, name.as_deref().unwrap_or("*"))?;
                Ok(Step::Done)
            }
        }
    }
}

fn new_name_prompt(s: &Session) -> Prompt {
    let next = s.try_doc().map(next_layout_name).unwrap_or_else(|| "Layout1".into());
    Prompt::new("Enter name of new layout", Accept::TEXT).default(next)
}

/// LAYOUT.NEW from the menu or command line: asks for the name (Enter takes the next free one).
pub(super) struct NewLayoutM;

impl Interactive for NewLayoutM {
    fn name(&self) -> &'static str {
        "LAYOUT"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        new_name_prompt(s)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let p = match i {
            Input::Text(t) if !t.trim().is_empty() => json!({ "name": t.trim() }),
            Input::Text(_) | Input::Enter => json!({}),
            _ => return Ok(Step::Continue),
        };
        // A taken or invalid name is an error: the session reports it and asks again.
        run_new(s, &p)?;
        Ok(Step::Done)
    }
}

/// LAYOUT.NEWAREA from the menu or command line: asks for the name (Enter takes the next free one),
/// then for the part of the model the new layout shows. The Model tab is shown for that, so it
/// can be zoomed and panned first; two corners pick the area (Enter takes the whole drawing). The
/// new layout is then shown, zoomed to that area.
#[derive(Default)]
pub(super) struct NewLayoutAreaM {
    /// The checked name, once it has been asked.
    name: Option<String>,
    /// The first corner of the model area.
    first: Option<Vec2>,
    /// The tab the command started in, put back when it is cancelled.
    from: Option<Space>,
}

impl NewLayoutAreaM {
    /// Show tab `space` (`layout.set`).
    pub(super) fn show(s: &mut Session, space: &Space) -> Result<()> {
        let set = find_command("layout.set").ok_or_else(|| crate::EngineError::UnknownCommand("layout.set".into()))?;
        (set.run)(s, &json!({ "name": space.tab_name() }))?;
        Ok(())
    }
}

impl Interactive for NewLayoutAreaM {
    fn name(&self) -> &'static str {
        "LAYOUT"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match (&self.name, self.first) {
            (None, _) => new_name_prompt(s),
            (Some(_), None) => {
                Prompt::new("Specify first corner of the model area to show in the layout, or press ENTER for the whole drawing", Accept::POINT)
            }
            // A window's first corner: with ortho on, the opposite corner is not bent onto it.
            (Some(_), Some(a)) => Prompt::new("Specify opposite corner", Accept::POINT).corner(a),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(name) = self.name.clone() else {
            let name = match i {
                Input::Text(t) if !t.trim().is_empty() => t.trim().to_string(),
                Input::Text(_) | Input::Enter => next_layout_name(s.doc()?),
                _ => return Ok(Step::Continue),
            };
            // A taken or invalid name is an error: the session reports it and asks again.
            let name = check_name("layout.newarea", s.doc()?, &name, None)?;
            // The area is picked in the Model tab, where the drawing can be zoomed and panned.
            self.from = Some(s.layout_space());
            Self::show(s, &Space::Model)?;
            self.name = Some(name);
            return Ok(Step::Continue);
        };
        // The corners are model points. If another tab was shown meanwhile (a tab click, `layout.set`),
        // a point would be read in that space, so the command ends and leaves that choice alone.
        if s.layout_space() != Space::Model {
            self.from = None;
            return Ok(Step::Cancel);
        }
        let window = match (i, self.first) {
            (Input::Point(p), None) => {
                self.first = Some(p);
                return Ok(Step::Continue);
            }
            (Input::Point(p), Some(a)) => Some([a, p]),
            (Input::Enter, None) => None,
            _ => return Ok(Step::Continue),
        };
        let mut p = json!({ "name": name });
        if let (Some([a, b]), Some(o)) = (window, p.as_object_mut()) {
            o.insert("window".into(), json!([[a.x, a.y], [b.x, b.y]]));
        }
        // A window without width or height is an error, reported before any layout is added:
        // the session asks for the first corner again.
        self.first = None;
        run_new(s, &p)?;
        Self::show(s, &Space::Paper(name))?;
        Ok(Step::Done)
    }
    /// Puts back the tab the command started in.
    fn cancelled(&mut self, s: &mut Session) {
        // Only if the Model tab is still shown: a tab the user chose since is left alone.
        if let Some(from) = self.from.take()
            && s.layout_space() == Space::Model
            && let Err(e) = Self::show(s, &from)
        {
            s.echo(e.to_string());
        }
    }
    /// The rectangle following the cursor while the second corner is picked.
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<EntityKind> {
        let Some(a) = self.first else { return Vec::new() };
        let corners = [a, Vec2::new(c.x, a.y), c, Vec2::new(a.x, c.y), a];
        corners
            .windows(2)
            .filter_map(|w| match w {
                [p, q] => Some(crate::cmd::helpers::line(*p, *q)),
                _ => None,
            })
            .collect()
    }
}
