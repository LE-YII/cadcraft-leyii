//! BOUNDARY materialises traced loops as polylines; REGION replaces closed objects
//! in place. Neither operation creates or edits a hatch.
use super::trace::{closed_loop, loops_at};
use crate::cmd::helpers::lwpoly;
use crate::cmd::{bad, points_param, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::{EntityKind, Handle};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

fn boundary_at(s: &mut Session, q: Vec2) -> Result<Vec<Handle>> {
    let loops = loops_at(s, q)?;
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
        if let Some(vs) = s.doc()?.entity(h).and_then(|e| closed_loop(e)) {
            s.doc_mut()?.modify_entity(h, |e| e.kind = EntityKind::Region(cadcraft_doc::Region::from_loop(vs)))?;
            n += 1;
        }
    }
    Ok(json!({ "message": format!("{n} Region(s) created.") }))
}

pub(super) struct BoundaryM;

impl Interactive for BoundaryM {
    fn name(&self) -> &'static str {
        "BOUNDARY"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Pick internal point", Accept::POINT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Point(p) => {
                match boundary_at(s, p) {
                    Ok(hs) => s.echo(format!("BOUNDARY created {} polyline(s)", hs.len())),
                    Err(e) => s.echo(e.to_string()),
                }
                Ok(Step::Continue)
            }
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}
