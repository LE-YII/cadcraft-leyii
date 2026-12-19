//! BLOCK and -BLOCK: validate a definition before changing its source objects.
use super::{description, insert, references_block, valid_block_name};
use crate::cmd::helpers::v3;
use crate::cmd::machines::{SelOutcome, SelectPhase};
use crate::cmd::{bad, bool_or, curves, modify, ok, point_param, point_req, str_param, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::{Block, Entity, Handle};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};
use std::sync::Arc;

/// What BLOCK does with the selected objects once the block is defined (the dialog's Convert to
/// block, Retain and Delete).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keep {
    /// Replace the objects by a reference to the new block.
    Convert,
    /// Leave the objects in the drawing.
    Retain,
    /// Erase the objects.
    Delete,
}

impl Keep {
    /// The `keep` parameter's documented values, in any case; `None` for anything else.
    fn parse(value: &str) -> Option<Keep> {
        match value.trim().to_ascii_lowercase().as_str() {
            "convert" => Some(Keep::Convert),
            "retain" => Some(Keep::Retain),
            "delete" => Some(Keep::Delete),
            _ => None,
        }
    }
}

/// The `keep` parameter of `cmd`, `default` when absent. A value that is not documented is an
/// error (issue #935: a misspelt value used to erase the objects without converting them).
fn keep_param(cmd: &str, p: &Value, default: Keep) -> Result<Keep> {
    match str_param(p, "keep") {
        None => Ok(default),
        Some(v) => Keep::parse(v).ok_or_else(|| bad(cmd, format!("`keep` must be \"convert\", \"retain\" or \"delete\", not {v:?}"))),
    }
}

/// Create a block from entities. Returns the insert handle when converting.
fn make_block(s: &mut Session, name: &str, base: Vec2, hs: &[Handle], keep: Keep, description: &str) -> Result<Option<Handle>> {
    if !valid_block_name(name) {
        return Err(bad("block", "invalid block name"));
    }
    let d = s.doc()?;
    let ents: Vec<Entity> = hs.iter().filter_map(|h| d.entity(*h).map(|e| (**e).clone())).collect();
    if ents.is_empty() {
        return Err(bad("block", "no objects selected"));
    }
    if references_block(d, &ents, name) {
        return Err(bad("block", format!("Block \"{name}\" references itself.")));
    }
    if d.refedit.as_ref().is_some_and(|r| r.block.eq_ignore_ascii_case(name)) {
        return Err(bad("block", format!("Block \"{name}\" is being edited in place; finish with REFCLOSE first.")));
    }
    // Block names are case-insensitive: redefining keeps the existing definition's name.
    let name = d.blocks.keys().find(|k| k.eq_ignore_ascii_case(name)).cloned().unwrap_or_else(|| name.to_string());
    let name = name.as_str();
    let mut b = Block::new(name);
    b.base = v3(base);
    b.description = description.to_string();
    let doc = s.doc_mut()?;
    for mut e in ents {
        e.handle = doc.new_handle();
        b.entities.push(e);
    }
    doc.blocks.insert(name.to_string(), Arc::new(b));
    match keep {
        Keep::Retain => {}
        Keep::Convert => {
            for h in hs {
                doc.remove_entity(*h);
            }
        }
        // As after ERASE, OOPS brings them back.
        Keep::Delete => {
            modify::erase_kept(s, hs)?;
        }
    }
    s.set_selection(Vec::new());
    if keep == Keep::Convert {
        let h = insert(s, name, base, 1.0, 0.0, &serde_json::Map::new())?;
        return Ok(Some(h));
    }
    Ok(None)
}

pub(super) fn run_block(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("block", "`name` is required"))?.to_string();
    let base = point_param(p, "base").unwrap_or(Vec2::ZERO);
    let hs = targets(s, p)?;
    let keep = keep_param("block", p, Keep::Convert)?;
    let description = str_param(p, "description").unwrap_or("");
    description::check_text("block", description)?;
    let r = make_block(s, &name, base, &hs, keep, description)?;
    // An annotative block: its references (the converted selection too) are annotative.
    if bool_or(p, "annotative", false) {
        let d = s.doc_mut()?;
        let cur = d.current_anno_scale();
        if let Some(b) = d.blocks.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&name)).map(|(_, b)| b) {
            Arc::make_mut(b).annotative = true;
        }
        if let Some(h) = r {
            d.modify_entity(h, |e| cadcraft_doc::set_annotative(e, true, &cur))?;
        }
    }
    Ok(json!({ "block": name, "insert": r.map(|h| h.hex()) }))
}

pub(super) fn run_base(s: &mut Session, p: &Value) -> Result<Value> {
    let at = point_req("base", p, "at")?;
    s.doc_mut()?.header.set("INSBASE", cadcraft_doc::HVal::Point(v3(at)));
    ok()
}

/// -BLOCK's JSON form: BLOCK with the selection erased unless `keep` says otherwise.
pub(super) fn run_dash_block(s: &mut Session, p: &Value) -> Result<Value> {
    let mut p = p.clone();
    if let Some(o) = p.as_object_mut() {
        o.entry("keep").or_insert_with(|| json!("delete"));
    }
    run_block(s, &p)
}

/// BLOCK / -BLOCK at the command line. BLOCK converts the selection to a reference to the new
/// block (the dialog's default); -BLOCK erases it.
#[derive(Default)]
pub(super) struct BlockM {
    /// -BLOCK: erase the selection.
    dash: bool,
    /// A name already in use, waiting for the answer to "Redefine it?".
    existing: Option<String>,
    name: Option<String>,
    base: Option<Vec2>,
    sel: SelectPhase,
}

impl Interactive for BlockM {
    fn name(&self) -> &'static str {
        "BLOCK"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match (&self.name, self.base) {
            (None, _) => match &self.existing {
                Some(n) => Prompt::new(format!("Block \"{n}\" already exists. Redefine it?"), curves::KW).kw(&["Yes", "No"]).default("N"),
                None => Prompt::new("Enter block name", Accept::TEXT).kw(&["?"]),
            },
            (Some(_), None) => Prompt::new("Specify insertion base point", Accept::POINT).kw(&["Annotative"]),
            _ => self.sel.prompt(),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (&self.name, self.base) {
            (None, _) if self.existing.is_some() => {
                // Yes redefines the block; No (the default) asks for another name.
                let yes = matches!(&i, Input::Keyword(k) | Input::Text(k) if k.trim().to_ascii_lowercase().starts_with('y'));
                self.name = self.existing.take().filter(|_| yes);
                Ok(Step::Continue)
            }
            (None, _) => {
                if let Input::Text(t) = i {
                    let n = t.trim().to_string();
                    if n == "?" {
                        let names: Vec<String> = s.doc()?.blocks.values().filter(|b| !b.anonymous).map(|b| b.name.clone()).collect();
                        s.echo(format!("Defined blocks: {}", if names.is_empty() { "(none)".into() } else { names.join(", ") }));
                    } else if !valid_block_name(&n) {
                        s.echo("Invalid block name.");
                    } else if s.doc()?.block(&n).is_some() {
                        self.existing = Some(n);
                    } else {
                        self.name = Some(n);
                    }
                }
                Ok(Step::Continue)
            }
            (Some(_), None) => {
                if let Input::Point(p) = i {
                    self.base = Some(p);
                    self.sel = SelectPhase::begin(s);
                    if self.sel.done {
                        let picked = self.sel.picked.clone();
                        return self.finish(s, &picked);
                    }
                }
                Ok(Step::Continue)
            }
            _ => match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Cancel),
                SelOutcome::Done(hs) => self.finish(s, &hs),
            },
        }
    }
}

impl BlockM {
    pub(super) fn dash() -> Self {
        Self { dash: true, ..Self::default() }
    }

    fn finish(&mut self, s: &mut Session, hs: &[Handle]) -> Result<Step> {
        let (Some(name), Some(base)) = (self.name.clone(), self.base) else { return Ok(Step::Cancel) };
        // A definition that can't be made (e.g. one that would reference itself) ends the command.
        let keep = if self.dash { Keep::Delete } else { Keep::Convert };
        if let Err(e) = make_block(s, &name, base, hs, keep, "") {
            s.echo(e.to_string());
            return Ok(Step::Done);
        }
        s.echo(format!("Block \"{name}\" defined with {} object(s).", hs.len()));
        Ok(Step::Done)
    }
}
