//! Human-readable LIST, TIME and STATUS reports.
use super::measure::{fmt_a, fmt_d};
use super::point::entity_z;
use crate::cmd::machines::{SelOutcome, SelectPhase};
use crate::cmd::targets;
use crate::{Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::{EntityKind, Handle};
use cadcraft_geom::{Polyline, Vec2};
use serde_json::{Value, json};

fn list_text(s: &Session, h: Handle) -> String {
    let Ok(d) = s.doc() else { return String::new() };
    let Some(e) = d.entity(h) else { return String::new() };
    let space = if d.model.contains(h) { "Model space" } else { "Paper space" };
    let mut t = format!(
        "                  {}     Layer: \"{}\"\n                            Space: {}\n                   Handle = {}",
        e.kind.dxf_name(),
        e.common.layer,
        space,
        h.hex()
    );
    match &e.kind {
        EntityKind::Line(l) => {
            t.push_str(&format!(
                "\n              from point, X={}  Y={}  Z={}\n                to point, X={}  Y={}  Z={}",
                fmt_d(s, l.a.x),
                fmt_d(s, l.a.y),
                fmt_d(s, l.a.z),
                fmt_d(s, l.b.x),
                fmt_d(s, l.b.y),
                fmt_d(s, l.b.z)
            ));
            t.push_str(&format!(
                "\n          Length = {},  Angle in XY Plane = {}",
                fmt_d(s, (l.b - l.a).len()),
                fmt_a(s, l.a.xy().angle_to(l.b.xy()))
            ));
            let d = l.b - l.a;
            t.push_str(&format!("\n          Delta X = {},  Delta Y = {},  Delta Z = {}", fmt_d(s, d.x), fmt_d(s, d.y), fmt_d(s, d.z)));
        }
        EntityKind::Circle(c) => {
            t.push_str(&format!(
                "\n            center point, X={}  Y={}  Z={}\n            radius {}\n     circumference {}\n             area {}",
                fmt_d(s, c.center.x),
                fmt_d(s, c.center.y),
                fmt_d(s, c.center.z),
                fmt_d(s, c.radius),
                fmt_d(s, c.radius * cadcraft_geom::TAU),
                fmt_area(s, c.radius * c.radius * cadcraft_geom::PI)
            ));
        }
        EntityKind::Arc(a) => {
            t.push_str(&format!(
                "\n            center point, X={}  Y={}  Z={}\n            radius {}\n            start angle {}\n              end angle {}",
                fmt_d(s, a.center.x),
                fmt_d(s, a.center.y),
                fmt_d(s, a.center.z),
                fmt_d(s, a.radius),
                fmt_a(s, a.start),
                fmt_a(s, a.end)
            ));
        }
        EntityKind::LwPolyline(p) => {
            let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
            t.push_str(&format!("\n            {}\n    Constant width    {}", if p.closed { "Closed" } else { "Open" }, fmt_d(s, p.const_width)));
            if p.closed {
                t.push_str(&format!("\n             area   {}\n        perimeter   {}", fmt_area(s, pl.area().abs()), fmt_d(s, pl.len())));
            } else {
                t.push_str(&format!("\n           length   {}", fmt_d(s, pl.len())));
            }
            // The elevation, in world Z (down Z for a mirrored polyline).
            let z = entity_z(e, Vec2::ZERO).unwrap_or(p.elevation);
            t.push_str(&format!("\n        elevation   {}", fmt_d(s, z)));
            for v in &p.vertices {
                t.push_str(&format!("\n          at point  X={}  Y={}  Z={}", fmt_d(s, v.p.x), fmt_d(s, v.p.y), fmt_d(s, z)));
                if v.start_width != 0. || v.end_width != 0. {
                    t.push_str(&format!("  start width {}  end width {}", fmt_d(s, v.start_width), fmt_d(s, v.end_width)));
                }
            }
        }
        EntityKind::Polyline3d(p) => {
            let mut length: f64 = p.points.windows(2).map(|w| (w[1] - w[0]).len()).sum();
            if p.closed
                && let (Some(first), Some(last)) = (p.points.first(), p.points.last())
            {
                length += (*last - *first).len();
            }
            let (state, measure) = if p.closed { ("Closed", "perimeter") } else { ("Open", "length") };
            t.push_str(&format!("\n            {state}\n        {measure}   {}", fmt_d(s, length)));
            for v in &p.points {
                t.push_str(&format!("\n          at point  X={}  Y={}  Z={}", fmt_d(s, v.x), fmt_d(s, v.y), fmt_d(s, v.z)));
            }
        }
        EntityKind::MText(tx) => {
            t.push_str(&format!(
                "\n            Style = \"{}\"\n       start point, X={}  Y={}  Z={}\n          height {}\n           width {}\n           text {}\n        rotation angle {}",
                tx.style, fmt_d(s, tx.insert.x), fmt_d(s, tx.insert.y), fmt_d(s, tx.insert.z),
                fmt_d(s, tx.height), fmt_d(s, tx.width), cadcraft_fonts::plain_mtext(&tx.contents), fmt_a(s, tx.rotation)
            ));
        }
        EntityKind::Text(tx) => {
            // The baseline start: for a justified text edited since, the stored insertion
            // point is spent to the alignment point (the writer's recompute signal), so
            // the start is the recomputed baseline, as UCS Object reports it.
            let rotation = if e.common.matches_layout_orientation() { 0.0 } else { tx.rotation };
            let start = crate::cmd::ucs::text_origin(d, tx, rotation);
            t.push_str(&format!(
                "\n            Style = \"{}\"\n       start point, X={}  Y={}  Z={}\n          height {}\n           text {}\n        rotation angle {}",
                tx.style,
                fmt_d(s, start.x),
                fmt_d(s, start.y),
                fmt_d(s, start.z),
                fmt_d(s, tx.height),
                tx.value,
                fmt_a(s, tx.rotation)
            ));
        }
        other => {
            if let Ok(js) = serde_json::to_string(other) {
                t.push_str(&format!("\n          {js}"));
            }
        }
    }
    t
}

pub(super) fn run_list(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let texts: Vec<String> = hs.iter().map(|h| list_text(s, *h)).collect();
    Ok(json!({ "message": texts.join("\n\n") }))
}

pub(super) fn run_time(s: &mut Session, _p: &Value) -> Result<Value> {
    let rev = s.state()?.revision;
    Ok(json!({ "message": format!("Drawing revision: {rev}\nEdits recorded: {}", s.state()?.undo.len()) }))
}

pub(super) fn run_status(s: &mut Session, _p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let ext = d.extents(&cadcraft_doc::Space::Model);
    let msg = format!(
        "{} objects in {}\nModel space limits are X: {}  Y: {}  (Off)\nModel space uses X: {}  Y: {}\n                 X: {}  Y: {}\nCurrent layer: {}\nCurrent color: {}\nCurrent linetype: {}",
        d.entity_count(),
        s.state()?.title,
        fmt_d(s, d.header.point("LIMMIN").map(|p| p.x).unwrap_or(0.0)),
        fmt_d(s, d.header.point("LIMMIN").map(|p| p.y).unwrap_or(0.0)),
        fmt_d(s, ext.min.x),
        fmt_d(s, ext.min.y),
        fmt_d(s, ext.max.x),
        fmt_d(s, ext.max.y),
        d.header.str("CLAYER", "0"),
        cadcraft_color::Color::from_aci(d.header.i64("CECOLOR", 256) as i16).name(),
        d.header.str("CELTYPE", "ByLayer"),
    );
    Ok(json!({ "message": msg }))
}

fn echo_list(s: &mut Session, mut handles: Vec<Handle>) {
    if let Ok(d) = s.doc() {
        handles.sort_by_key(|h| d.entity(*h).map(|e| e.kind.dxf_name()));
    }
    let mark = s.log_mark();
    for h in handles {
        for line in list_text(s, h).lines() {
            s.echo(line);
        }
    }
    if s.person_input() && s.log_mark() > mark {
        s.list_mark = Some(mark);
    }
}

#[derive(Default)]
pub(super) struct ListM {
    sel: SelectPhase,
}

impl Interactive for ListM {
    fn name(&self) -> &'static str {
        "LIST"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            echo_list(s, self.sel.picked.clone());
            return Ok(Step::Done);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        self.sel.prompt()
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.sel.feed(s, &i)? {
            SelOutcome::More => Ok(Step::Continue),
            SelOutcome::Empty => Ok(Step::Done),
            SelOutcome::Done(hs) => {
                echo_list(s, hs);
                Ok(Step::Done)
            }
        }
    }
}

use super::measure::fmt_area;

#[cfg(test)]
mod tests {
    use super::{Session, json};

    #[test]
    fn list_marks_only_interactive_output_and_groups_closed_polylines() {
        let mut s = Session::new();
        for x in [0, 10] {
            s.execute("pline", &json!({"vertices":[[x,0],[x+4,0],[x+4,3]],"closed":true})).unwrap();
            s.execute("line", &json!({"points":[[x,0],[x,5]]})).unwrap();
        }
        let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
        s.set_selection(handles);
        s.execute("list", &json!({})).unwrap();
        assert!(s.list_mark.is_none());
        s.start("li").unwrap();
        let report = s.log_since(s.list_mark.unwrap()).join("\n");
        assert_eq!(report.matches("Closed").count(), 2);
        assert_eq!(report.matches("perimeter").count(), 2);
        assert_eq!(report.matches("at point").count(), 6);
        let types: Vec<_> = report.lines().filter_map(|line| line.split_once("     Layer:").map(|(kind, _)| kind.trim())).collect();
        assert_eq!(types, ["LINE", "LINE", "LWPOLYLINE", "LWPOLYLINE"]);
    }
}
