//! Shared layout names, geometry and numeric parameters of layouts, viewports and plots.

use cadcraft_doc::{Drawing, Space};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::Value;

use crate::cmd::{bad, point_value};
use crate::{Result, Session};

pub(super) fn layout_name(cmd: &str, d: &Drawing, name: &str) -> Result<String> {
    d.layout(name).map(|l| l.name.clone()).ok_or_else(|| bad(cmd, format!("no layout `{name}`")))
}

/// The layout the name prompts default to: the current one, else the first tab.
pub(super) fn current_layout(s: &Session) -> Option<String> {
    if let Space::Paper(n) = s.layout_space() {
        return Some(n);
    }
    let d = s.try_doc()?;
    d.layouts.iter().min_by_key(|l| l.tab_order).map(|l| l.name.clone())
}

/// Read exactly N millimetre values, without dropping malformed entries.
pub(super) fn millimetres<const N: usize>(raw: &Value, range: std::ops::RangeInclusive<f64>) -> Option<[f64; N]> {
    let items = raw.as_array().filter(|items| items.len() == N)?;
    let mut values = [0.0; N];
    for (value, item) in values.iter_mut().zip(items) {
        *value = item.as_f64().filter(|n| n.is_finite() && range.contains(n))?;
    }
    Some(values)
}

pub(super) fn window_bounds(raw: &Value) -> Option<Bounds2> {
    let corners = raw.as_array()?;
    Some(Bounds2::new(point_value(corners.first()?)?, point_value(corners.get(1)?)?))
}

pub(super) fn model_limits(d: &Drawing) -> Bounds2 {
    let lo = d.header.point("LIMMIN").map(|p| p.xy()).unwrap_or(Vec2::ZERO);
    let hi = d.header.point("LIMMAX").map(|p| p.xy()).unwrap_or(Vec2::new(12.0, 9.0));
    Bounds2::new(lo, hi)
}

/// A plot scale: a number (paper units per model unit) or `"a:b"` / `"a/b"`.
pub(crate) fn parse_scale(v: &Value) -> Option<f64> {
    let s = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(t) => {
            let t = t.trim();
            match t.split_once([':', '/']) {
                Some((a, b)) => {
                    let a: f64 = a.trim().parse().ok()?;
                    let b: f64 = b.trim().parse().ok()?;
                    // Both sides positive: `-1:-50` is no scale.
                    (a > 0.0 && b > 0.0).then_some(a / b)
                }
                None => t.trim_end_matches(['x', 'X']).parse().ok(),
            }
        }
        _ => None,
    }?;
    (s.is_finite() && s > 0.0).then_some(s)
}
