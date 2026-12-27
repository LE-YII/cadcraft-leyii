use super::trace::loops_at_in;
use crate::cmd::machines::{SelOutcome, SelectPhase};
use std::collections::HashSet;
// BOUNDARY materialises traced loops as polylines; REGION replaces closed objects
// in place. Neither operation creates or edits a hatch.
use super::trace::closed_loop;
use crate::cmd::helpers::lwpoly;
use crate::cmd::{bad, points_param, targets};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::{EntityKind, Handle};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

fn boundary_at(s: &mut Session, q: Vec2) -> Result<Vec<Handle>> {
    boundary_at_with(s, q, None, true, false)
}

fn boundary_at_with(s: &mut Session, q: Vec2, only: Option<&HashSet<Handle>>, islands: bool, region: bool) -> Result<Vec<Handle>> {
    let mut loops = loops_at_in(s, q, only, islands, region)?;
    if region {
        // The island pass only knows the depth of the loop it traced: a loop inside an island
        // (a square in a square in a square) is an outer loop again. Nest by depth, and make no
        // region at all rather than one whose area is wrong.
        // The same cap UNION and SUBTRACT keep; checked before the nesting work.
        if loops.len() > cadcraft_doc::MAX_REGION_LOOPS {
            return Err(EngineError::Other(format!(
                "The boundary has {} loops; a region has at most {}.",
                loops.len(),
                cadcraft_doc::MAX_REGION_LOOPS
            )));
        }
        // The loops remember the objects they were traced from for a hatch; a region's loops
        // have no sources (as REGION and the DXF reader make them).
        loops.iter_mut().for_each(|l| l.sources.clear());
        let mut r = cadcraft_doc::Region { loops };
        if !r.renest() {
            return Err(EngineError::Other("The boundary has too many nested loops to make a region.".into()));
        }
        let h = s.add_entity(EntityKind::Region(r))?;
        return Ok(vec![h]);
    }
    let mut out = Vec::new();
    for l in loops {
        out.push(s.add_entity(lwpoly(l.vertices, true))?);
    }
    Ok(out)
}

/// Most internal points one BOUNDARY call accepts (checked before the list is copied).
const MAX_BOUNDARY_POINTS: usize = 256;
/// Most polylines one BOUNDARY call may create. Each pick adds polylines the next pick traces
/// against, so this bounds the aggregate tracing work of the batch.
const MAX_BOUNDARY_OUTPUT: usize = 1024;

pub(super) fn run_boundary(s: &mut Session, p: &Value) -> Result<Value> {
    let raw = p.get("points").and_then(Value::as_array).ok_or_else(|| bad("boundary", "`points` is required"))?;
    if raw.len() > MAX_BOUNDARY_POINTS {
        return Err(bad("boundary", format!("at most {MAX_BOUNDARY_POINTS} points per call (got {})", raw.len())));
    }
    let pts = points_param(p, "points").ok_or_else(|| bad("boundary", "`points` is required"))?;
    let before = s.state()?.doc.clone();
    let mut out = Vec::new();
    for q in pts {
        out.extend(boundary_at(s, q)?.into_iter().map(|h| h.hex()));
        if out.len() > MAX_BOUNDARY_OUTPUT {
            // The refused call leaves no partial result behind. Handles it gave out can
            // be given again, so names of INSERT records end.
            s.state_mut()?.restore_drawing(before);
            return Err(bad("boundary", format!("more than {MAX_BOUNDARY_OUTPUT} boundary polylines in one call; split the work")));
        }
    }
    Ok(json!({ "handles": out, "message": format!("BOUNDARY created {} polyline(s)", out.len()) }))
}

/// REGION: each closed object becomes a region bounded by it (and replaces it).
pub(super) fn run_region(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let mut n = 0;
    for h in hs {
        let d = s.doc()?;
        if let Some(vs) = d.entity(h).and_then(|e| closed_loop(d, e)) {
            s.doc_mut()?.modify_entity(h, |e| e.kind = EntityKind::Region(cadcraft_doc::Region::from_loop(vs)))?;
            n += 1;
        }
    }
    Ok(json!({ "message": format!("{n} Region(s) created.") }))
}

/// What a -BOUNDARY / BOUNDARY Advanced options sub-prompt asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundaryAsk {
    Advanced,
    BoundarySet,
    SelectSet,
    Island,
    ObjectType,
}

pub(super) struct BoundaryM {
    region: bool,
    islands: bool,
    boundary_set: Option<HashSet<Handle>>,
    asking: Option<BoundaryAsk>,
    sel: SelectPhase,
}

impl Default for BoundaryM {
    fn default() -> Self {
        BoundaryM { region: false, islands: true, boundary_set: None, asking: None, sel: SelectPhase::default() }
    }
}

impl Interactive for BoundaryM {
    fn name(&self) -> &'static str {
        if self.region { "REGION" } else { "BOUNDARY" }
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.asking {
            None => Prompt::new("Pick internal point", Accept::POINT).kw(&["Advanced options"]),
            Some(BoundaryAsk::Advanced) => Prompt::new("Enter an option", Accept::TEXT).kw(&["Boundary set", "Island detection", "Object type"]),
            Some(BoundaryAsk::BoundarySet) => {
                let cur = if self.boundary_set.is_some() { "Current" } else { "Everything" };
                Prompt::new("Specify candidate set for boundary", Accept::TEXT).kw(&["New", "Everything"]).default(cur)
            }
            Some(BoundaryAsk::SelectSet) => self.sel.prompt(),
            Some(BoundaryAsk::Island) => {
                Prompt::new("Do you want island detection?", Accept::TEXT).kw(&["Yes", "No"]).default(if self.islands { "Yes" } else { "No" })
            }
            Some(BoundaryAsk::ObjectType) => Prompt::new("Enter type of boundary object", Accept::TEXT)
                .kw(&["Region", "Polyline"])
                .default(if self.region { "Region" } else { "Polyline" }),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.asking {
            None => match i {
                Input::Point(p) => {
                    match boundary_at_with(s, p, self.boundary_set.as_ref(), self.islands, self.region) {
                        Ok(hs) => {
                            let what = if self.region { "region" } else { "polyline" };
                            s.echo(format!("BOUNDARY created {} {what}(s)", hs.len()));
                        }
                        Err(e) => s.echo(e.to_string()),
                    }
                    Ok(Step::Continue)
                }
                Input::Keyword(k) if k == "Advanced options" => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Enter => Ok(Step::Done),
                Input::Text(_) => {
                    s.echo("Point or option keyword required.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Some(BoundaryAsk::Advanced) => match i {
                Input::Keyword(k) => {
                    match k.as_str() {
                        "Boundary set" => self.asking = Some(BoundaryAsk::BoundarySet),
                        "Island detection" => self.asking = Some(BoundaryAsk::Island),
                        "Object type" => self.asking = Some(BoundaryAsk::ObjectType),
                        _ => {}
                    }
                    Ok(Step::Continue)
                }
                Input::Enter => {
                    self.asking = None;
                    Ok(Step::Continue)
                }
                Input::Text(_) => {
                    s.echo("Invalid option keyword.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Some(BoundaryAsk::BoundarySet) => match i {
                Input::Keyword(k) if k == "New" => {
                    self.sel = SelectPhase::default();
                    self.asking = Some(BoundaryAsk::SelectSet);
                    Ok(Step::Continue)
                }
                Input::Keyword(k) if k == "Everything" => {
                    self.boundary_set = None;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Enter => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Text(_) => {
                    s.echo("Invalid option keyword.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Some(BoundaryAsk::SelectSet) => match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Done(hs) => {
                    self.boundary_set = Some(hs.into_iter().collect());
                    s.set_selection(Vec::new());
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                SelOutcome::Empty => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
            },
            Some(BoundaryAsk::Island) => match i {
                Input::Keyword(k) if k == "Yes" => {
                    self.islands = true;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Keyword(k) if k == "No" => {
                    self.islands = false;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Enter => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Text(_) => {
                    s.echo("Invalid option keyword.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Some(BoundaryAsk::ObjectType) => match i {
                Input::Keyword(k) if k == "Region" => {
                    self.region = true;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Keyword(k) if k == "Polyline" => {
                    self.region = false;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Enter => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Text(_) => {
                    s.echo("Invalid option keyword.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
        }
    }
}
