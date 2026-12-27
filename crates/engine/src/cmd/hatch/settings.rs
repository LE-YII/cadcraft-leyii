//! Resolve hatch defaults and turn a set of loops into a drawable hatch. Both
//! interactive previews and committed entities use this construction path.
use super::patfile;
use crate::cmd::{bad, bool_or, f64_or, point_param, size_param, str_param};
use crate::{Result, Session};
use cadcraft_color::Color;
use cadcraft_doc::library::files::UserPattern;
use cadcraft_doc::{EntityKind, Gradient, Hatch, HatchLoop};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::Value;

/// Where a pattern starts (HPORIGINMODE): the stored origin, or a corner or the centre of the
/// hatch's extents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum OriginMode {
    #[default]
    Current,
    BottomLeft,
    BottomRight,
    TopRight,
    TopLeft,
    Center,
}

impl OriginMode {
    pub(super) fn from_index(i: i64) -> Self {
        match i {
            1 => OriginMode::BottomLeft,
            2 => OriginMode::BottomRight,
            3 => OriginMode::TopRight,
            4 => OriginMode::TopLeft,
            5 => OriginMode::Center,
            _ => OriginMode::Current,
        }
    }
    pub(super) fn index(self) -> i64 {
        self as i64
    }
    pub(super) fn parse(t: &str) -> Option<Self> {
        Some(match t.trim().to_ascii_lowercase().replace([' ', '_', '-'], "").as_str() {
            "current" | "usecurrent" => OriginMode::Current,
            "bottomleft" => OriginMode::BottomLeft,
            "bottomright" => OriginMode::BottomRight,
            "topright" => OriginMode::TopRight,
            "topleft" => OriginMode::TopLeft,
            "center" | "centre" => OriginMode::Center,
            _ => return None,
        })
    }
    /// The origin for loops: `current` when the mode keeps it.
    pub(super) fn origin(self, loops: &[HatchLoop], current: Vec2) -> Vec2 {
        let b = loops_bounds(loops);
        if b.is_empty() {
            return current;
        }
        match self {
            OriginMode::Current => current,
            OriginMode::BottomLeft => b.min,
            OriginMode::BottomRight => Vec2::new(b.max.x, b.min.y),
            OriginMode::TopRight => b.max,
            OriginMode::TopLeft => Vec2::new(b.min.x, b.max.y),
            OriginMode::Center => b.center(),
        }
    }
}

/// The extents of hatch loops with their arcs: a bulged edge reaches past its vertices (a circle
/// kept as two half-circle vertices spans its whole height).
fn loops_bounds(loops: &[HatchLoop]) -> Bounds2 {
    let mut b = Bounds2::from_points(loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)).filter(|p| p.is_finite()));
    for l in loops {
        let vs = &l.vertices;
        for (i, v) in vs.iter().enumerate() {
            let Some(next) = vs.get((i + 1) % vs.len()) else { continue };
            if let Some((arc, _)) = cadcraft_geom::bulge_to_arc(v.p, next.p, v.bulge) {
                let ab = arc.bounds();
                if ab.min.is_finite() && ab.max.is_finite() {
                    b = b.union(&ab);
                }
            }
        }
    }
    b
}

/// Island detection style by name (HPISLANDDETECTION 0 normal, 1 outer, 2 ignore).
pub(super) fn island_style(t: &str) -> Option<u8> {
    match t.trim().to_ascii_lowercase().as_str() {
        "normal" | "n" | "0" => Some(0),
        "outer" | "o" | "1" => Some(1),
        "ignore" | "i" | "2" => Some(2),
        _ => None,
    }
}

/// The origin sub-prompt's keywords (a point sets a new origin).
pub(super) const ORIGIN_KW: [&str; 6] = ["Bottom left", "bottom Right", "Top left", "top riGht", "Center", "Use current"];

/// Gradient fills by name: the shapes the renderer draws (`render/src/hatch.rs`); the INV forms
/// swap the two colours.
pub(super) const GRADIENT_NAMES: [&str; 10] =
    ["LINEAR", "CYLINDER", "CURVED", "SPHERICAL", "HEMISPHERICAL", "INVLINEAR", "INVCYLINDER", "INVCURVED", "INVSPHERICAL", "INVHEMISPHERICAL"];

/// A gradient name as stored (upper case), or None when it isn't one of [`GRADIENT_NAMES`].
pub(super) fn gradient_name(t: &str) -> Option<&'static str> {
    let up = t.trim().to_ascii_uppercase();
    GRADIENT_NAMES.iter().copied().find(|n| *n == up)
}

#[derive(Clone)]
pub(super) struct HatchSettings {
    pub(super) lines: Vec<cadcraft_doc::library::PatternLine>,
    pub(super) pattern: String,
    pub(super) scale: f64,
    /// HPSPACE for user-defined patterns. The entity stores it as its scale.
    pub(super) user_spacing: f64,
    pub(super) angle: f64,
    /// A user-defined pattern is doubled ("Double hatch area?", DXF group 77): a second family of
    /// lines at right angles to the first.
    pub(super) double: bool,
    gradient: Option<Gradient>,
    associative: bool,
    /// HPSEPARATE: one hatch per picked point or selected object.
    pub(super) separate: bool,
    pub(super) origin: Vec2,
    pub(super) origin_mode: OriginMode,
    style: u8,
}

impl HatchSettings {
    /// Command inputs are validated before tracing or creating any entities. A PAT
    /// explicitly loaded by this command takes precedence over a drawing-local pattern.
    pub(super) fn for_command(cmd: &str, s: &Session, p: &Value, gradient: bool, loaded: &[UserPattern]) -> Result<Self> {
        // A zero or negative pattern scale would be clamped to a near-zero spacing.
        size_param(cmd, p, "scale", false)?;
        if str_param(p, "style").is_some_and(|t| island_style(t).is_none()) {
            return Err(bad(cmd, "`style` is \"normal\", \"outer\" or \"ignore\""));
        }
        if str_param(p, "originMode").is_some_and(|t| OriginMode::parse(t).is_none()) {
            return Err(bad(cmd, "unknown `originMode`"));
        }
        if gradient && str_param(p, "name").is_some_and(|t| gradient_name(t).is_none()) {
            return Err(bad(cmd, format!("unknown gradient `name`; use one of {}", GRADIENT_NAMES.join(", "))));
        }
        let mut st = Self::from(s, p, gradient);
        if let Some(pattern) = loaded.iter().rev().find(|p| p.name.eq_ignore_ascii_case(&st.pattern)) {
            st.lines.clone_from(&pattern.lines);
        }
        Ok(st)
    }

    pub(super) fn from(s: &Session, p: &Value, gradient: bool) -> Self {
        let hdr = s.try_doc().map(|d| (d.header.str("HPNAME", "ANSI31"), d.header.f64("HPSCALE", 1.0), d.header.f64("HPANG", 0.0))).unwrap_or((
            "ANSI31".into(),
            1.0,
            0.0,
        ));
        let pattern = str_param(p, "pattern").map(str::to_ascii_uppercase).unwrap_or(hdr.0);
        let g = gradient.then(|| Gradient {
            name: str_param(p, "name").and_then(gradient_name).unwrap_or("LINEAR").to_string(),
            color1: str_param(p, "color1").and_then(Color::parse).unwrap_or(Color::Index(5)),
            color2: str_param(p, "color2").and_then(Color::parse).unwrap_or(Color::Index(7)),
            angle: f64_or(p, "angle", 0.0).to_radians(),
            centered: bool_or(p, "centered", true),
        });
        let lines = s.try_doc().and_then(|d| patfile::drawing_lines(d, &pattern)).unwrap_or_else(|| patfile::lines_for(&pattern));
        let scale = f64_or(p, "scale", hdr.1).max(1e-9);
        HatchSettings {
            lines,
            pattern,
            scale,
            user_spacing: scale,
            angle: p.get("angle").and_then(Value::as_f64).map(f64::to_radians).unwrap_or(hdr.2),
            double: bool_or(p, "double", false),
            gradient: g,
            associative: bool_or(p, "associative", s.try_doc().is_none_or(|d| d.header.i64("HPASSOC", 1) != 0)),
            separate: bool_or(p, "separate", s.doc().is_ok_and(|d| d.header.i64("HPSEPARATE", 0) != 0)),
            origin: point_param(p, "origin").filter(|o| o.is_finite()).unwrap_or_else(|| {
                s.try_doc().and_then(|d| d.header.point("HPORIGIN")).map(|o| o.xy()).filter(|o| o.is_finite()).unwrap_or(Vec2::ZERO)
            }),
            origin_mode: if point_param(p, "origin").is_some() {
                OriginMode::Current
            } else {
                str_param(p, "originMode")
                    .and_then(OriginMode::parse)
                    .unwrap_or_else(|| OriginMode::from_index(s.try_doc().map_or(0, |d| d.header.i64("HPORIGINMODE", 0))))
            },
            style: str_param(p, "style")
                .and_then(island_style)
                .unwrap_or_else(|| s.try_doc().map_or(0, |d| d.header.i64("HPISLANDDETECTION", 0).clamp(0, 2) as u8)),
        }
    }
    /// The hatch of `loops`, at the height of the objects they come from.
    pub(super) fn hatch(&self, s: &Session, mut loops: Vec<HatchLoop>) -> EntityKind {
        let sources = loops.iter().flat_map(|l| l.sources.iter().copied());
        let elevation = s.try_doc().and_then(|d| crate::cmd::props::common_elevation(d, sources)).unwrap_or(0.0);
        if !self.associative {
            loops.iter_mut().for_each(|l| l.sources.clear());
        }
        let solid = self.gradient.is_some() || self.pattern == "SOLID";
        let user_defined = cadcraft_doc::library::is_user_pattern(&self.pattern);
        EntityKind::Hatch(Hatch {
            pattern: if self.gradient.is_some() { "SOLID".into() } else { self.pattern.clone() },
            solid,
            origin: self.origin_mode.origin(&loops, self.origin),
            loops,
            scale: if user_defined { self.user_spacing } else { self.scale },
            angle: self.angle,
            associative: self.associative,
            style: self.style,
            elevation,
            gradient: self.gradient.clone(),
            background: None,
            // A user-defined hatch's families come from its angle, spacing and double flag, not
            // from a pattern definition; any other hatch takes the loaded pattern's, if any.
            // A gradient is a solid, not the unrelated HPNAME pattern that was
            // current when the command ran. It has no PAT rows to transform.
            pattern_lines: if self.gradient.is_some() {
                Vec::new()
            } else if user_defined {
                cadcraft_doc::library::user_defined_lines(self.double)
            } else {
                self.lines.clone()
            },
            pixel_size: None,
        })
    }
}
