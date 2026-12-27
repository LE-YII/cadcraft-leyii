//! A named hatch is not proof of its pitch. Compare every placed family
//! before replacing it with the editor's unit definition.
use super::{Handle, MAX_NAME, PolyVertex, Vec2, color, paint};
use cadcraft_doc::{
    Gradient, Hatch, HatchLoop,
    library::{self, PatternLine},
};
use craft_dwg::direct::{Family, Fill, PatternKind, Shade};
fn families(lines: &[PatternLine], angle: f64, scale: f64) -> Vec<Family> {
    lines
        .iter()
        .map(|l| {
            let p = l.placed(Vec2::ZERO, angle, scale);
            Family { angle: p.angle, base: [p.origin.x, p.origin.y], offset: [p.offset.x, p.offset.y], dashes: p.dashes }
        })
        .collect()
}
fn definition(f: &Fill) -> Option<Vec<PatternLine>> {
    Some(match f.kind {
        PatternKind::Predefined if f.pattern == "SOLID" => Vec::new(),
        PatternKind::Predefined => library::drafting_pattern(&f.pattern)?.lines,
        PatternKind::User { double } => library::user_defined_lines(double),
        PatternKind::Custom if !library::is_reserved_pattern_name(&f.pattern) => f
            .lines
            .iter()
            .map(|l| {
                let base = Vec2::new(l.base[0], l.base[1]).rotate(-f.angle) / f.scale;
                let delta = Vec2::new(l.offset[0], l.offset[1]).rotate(-l.angle) / f.scale;
                PatternLine {
                    file: None,
                    angle: (l.angle - f.angle).to_degrees(),
                    origin: (base.x, base.y),
                    delta: (delta.x, delta.y),
                    dashes: l.dashes.iter().map(|d| d / f.scale).collect(),
                }
            })
            .collect(),
        _ => return None,
    })
}
pub(super) fn supported(f: &Fill) -> bool {
    definition(f).is_some_and(|lines| families(&lines, f.angle, f.scale) == f.lines)
}
pub(super) fn editor(f: Fill) -> Option<Hatch> {
    Some(Hatch {
        pattern_lines: definition(&f)?,
        solid: f.pattern == "SOLID",
        pattern: f.pattern,
        angle: f.shade.as_ref().map_or(f.angle, |g| g.angle),
        scale: f.scale,
        style: f.style,
        elevation: f.elevation,
        associative: !f.sources.is_empty(),
        gradient: f.shade.map(|g| Gradient {
            name: g.name,
            angle: g.angle,
            centered: g.centered,
            color1: color(g.colors[0]),
            color2: color(g.colors[1]),
        }),
        background: None,
        origin: Vec2::ZERO,
        pixel_size: None,
        loops: f
            .paths
            .into_iter()
            .enumerate()
            .map(|(i, (outer, v))| HatchLoop {
                outer,
                boundary_flags: None,
                sources: f.sources.get(i).copied().map(Handle).into_iter().collect(),
                vertices: v.into_iter().map(|[x, y, b]| PolyVertex::with_bulge(Vec2::new(x, y), b)).collect(),
            })
            .collect(),
    })
}
pub(super) fn project(h: &Hatch, left: &mut usize) -> Option<Fill> {
    if h.pattern.len() > MAX_NAME
        || h.gradient.as_ref().is_some_and(|g| !h.solid || h.angle != g.angle || g.name.len() > MAX_NAME)
        || h.background.is_some()
        || h.pixel_size.is_some()
        || h.origin != Vec2::ZERO
        || h.solid != (h.pattern == "SOLID")
        || h.pattern_lines.len() > 64
        || h.loops.is_empty()
    {
        return None;
    }
    *left = left.checked_sub(h.loops.len())?.checked_sub(h.pattern_lines.len())?;
    for l in &h.pattern_lines {
        *left = left.checked_sub(l.dashes.len())?;
    }
    let mut paths = Vec::new();
    let mut sources = Vec::new();
    for path in &h.loops {
        *left = left.checked_sub(path.vertices.len())?;
        if path.boundary_flags.is_some()
            || path.sources.len() != usize::from(h.associative)
            || path.vertices.iter().any(|v| v.start_width != 0. || v.end_width != 0.)
        {
            return None;
        }
        if let Some(h) = path.sources.first() {
            *left = left.checked_sub(1)?;
            sources.push(h.0);
        }
        paths.push((path.outer, path.vertices.iter().map(|v| [v.p.x, v.p.y, v.bulge]).collect()));
    }
    let f = Fill {
        sources,
        kind: if h.pattern == library::USER_PATTERN {
            PatternKind::User { double: h.pattern_lines.len() == 2 }
        } else if library::is_reserved_pattern_name(&h.pattern) || h.solid {
            PatternKind::Predefined
        } else {
            PatternKind::Custom
        },
        shade: h.gradient.as_ref().map(|g| Shade {
            name: g.name.clone(),
            angle: g.angle,
            centered: g.centered,
            colors: [paint(g.color1), paint(g.color2)],
        }),
        pattern: h.pattern.clone(),
        angle: if h.solid && h.gradient.is_some() { 0. } else { h.angle },
        scale: h.scale,
        style: h.style,
        elevation: h.elevation,
        paths,
        lines: families(&h.pattern_lines, h.angle, h.scale),
    };
    (definition(&f)? == h.pattern_lines && supported(&f)).then_some(f)
}
