//! Drawing-unit formatting and the Length option shared by DIST and AREA.
use super::arcs;
use crate::units::{format_angle, format_distance};
use crate::{Accept, Input, Prompt, Result, Session};
use cadcraft_geom::Vec2;

fn linear_units(s: &Session) -> (i64, i64) {
    s.try_doc().map(|d| (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4))).unwrap_or((2, 4))
}

/// Format a distance with the drawing's `LUNITS` and `LUPREC` (decimal units, four places by
/// default).
pub(in crate::cmd) fn fmt_d(s: &Session, v: f64) -> String {
    let (units, precision) = linear_units(s);
    format_distance(v, units, precision)
}

/// Format an angle with the drawing's `AUNITS` and `AUPREC` (decimal degrees, whole degrees by
/// default).
pub(super) fn fmt_a(s: &Session, v: f64) -> String {
    let h = s.try_doc().map(|d| (d.header.i64("AUNITS", 0), d.header.i64("AUPREC", 0))).unwrap_or((0, 0));
    format_angle(v, h.0, h.1)
}

/// Format a volume as a number in the drawing's `LUPREC`. Engineering and architectural units
/// show it as a decimal number, not in feet and inches.
pub(super) fn fmt_volume(s: &Session, v: f64) -> String {
    let (u, p) = linear_units(s);
    format_distance(v, if matches!(u, 3 | 4) { 2 } else { u }, p)
}

/// The point `len` beyond the last of `pts`, continuing the last segment (along X after a single
/// point, along the tangent after an arc segment): the Length option of AREA and DIST's point
/// sequences.
fn extend_last(pts: &[Vec2], bulges: &[f64], len: f64) -> Option<Vec2> {
    let last = *pts.last()?;
    let p = last + arcs::tangent(pts, bulges) * len;
    p.is_finite().then_some(p)
}

pub(super) fn length_prompt() -> Prompt {
    Prompt::new("Specify length of line", Accept::NUMBER)
}

/// Feed the Length option's answer: the next point, or `None` when the option was dismissed (Enter).
pub(super) fn length_input(pts: &[Vec2], bulges: &[f64], i: Input, scale: f64) -> Result<Option<Vec2>> {
    let t = match i {
        Input::Text(t) => t,
        _ => return Ok(None),
    };
    let len = crate::units::parse_distance(&t)
        .map(|v| v * scale)
        .filter(|v| v.is_finite())
        .ok_or_else(|| crate::EngineError::Other("Requires a distance.".into()))?;
    Ok(extend_last(pts, bulges, len))
}

pub(super) fn fmt_area(s: &Session, v: f64) -> String {
    let (u, p) = s.try_doc().map(|d| (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4))).unwrap_or((2, 4));
    area_string(v, u, p)
}

pub(crate) fn area_string(v: f64, lunits: i64, luprec: i64) -> String {
    match lunits {
        3 | 4 => {
            let p = luprec.clamp(0, 8) as usize;
            format!("{} sq in ({} sq ft)", crate::units::fixed(v, p), crate::units::fixed(v / 144.0, p))
        }
        // Fractional units are unitless, and a fraction of a square unit reads as a length.
        5 => format_distance(v, 2, luprec),
        _ => format_distance(v, lunits, luprec),
    }
}
