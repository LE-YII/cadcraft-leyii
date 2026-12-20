use super::{Drawing, MAX_NAME, TextBudget, Vec3};
use cadcraft_doc::{AssocSnap, DimAssoc, DimKind, DimStyle, Dimension};
use craft_dwg::direct::{Annotation, DimFormat, MAX_DIM_STYLES, Measure};
fn xy(p: Vec3) -> Option<[f64; 2]> {
    (p.z == 0.).then_some([p.x, p.y])
}
fn v([x, y]: [f64; 2]) -> Vec3 {
    Vec3::new(x, y, 0.)
}
pub(super) fn project(d: &Dimension, text: &mut TextBudget) -> Option<Annotation> {
    // A zero cache can mean the dimension still needs measuring. The
    // compatibility writer computes it and regenerates the display block.
    if d.measurement <= 0.
        || d.block.as_ref().is_some_and(|s| !craft_dwg::direct::display_name(s))
        || !d.overrides.is_empty()
        || !d.marks.is_empty()
        || d.insertion_point != Vec3::ZERO
        || (d.p16 != Vec3::ZERO && d.kind != DimKind::Angular)
        || d.style.len() > MAX_NAME
    {
        return None;
    }
    if !d.text.is_empty() {
        text.take(&d.text, false)?;
    }
    let measure = match d.kind {
        DimKind::Angular | DimKind::Angular3P => {
            Measure::Angle { a: xy(d.p13)?, b: xy(d.p14)?, vertex: xy(d.p15)?, arc: if d.kind == DimKind::Angular { Some(xy(d.p16)?) } else { None } }
        }
        DimKind::ArcLength => Measure::ArcLength { a: xy(d.p13)?, b: xy(d.p14)?, center: xy(d.p15)? },
        DimKind::Ordinate { x_type } if d.p15 == Vec3::ZERO => Measure::Ordinate { feature: xy(d.p13)?, leader: xy(d.p14)?, x: x_type },
        DimKind::Linear { .. } | DimKind::Aligned if d.p15 == Vec3::ZERO => {
            Measure::Linear { a: xy(d.p13)?, b: xy(d.p14)?, rotation: if let DimKind::Linear { rotation } = d.kind { Some(rotation) } else { None } }
        }
        DimKind::Radius | DimKind::Diameter if d.p13 == Vec3::ZERO && d.p14 == Vec3::ZERO => {
            Measure::Radial { point: xy(d.p15)?, diameter: d.kind == DimKind::Diameter }
        }
        _ => return None,
    };
    let line = match d.assoc.as_slice() {
        [] => None,
        [a, b]
            if matches!(measure, Measure::Linear { .. })
                && a.handle == b.handle
                && a.point == "p13"
                && b.point == "p14"
                && a.snap == AssocSnap::Start
                && b.snap == AssocSnap::End =>
        {
            Some(a.handle.0)
        }
        _ => return None,
    };
    Some(Annotation {
        line,
        display: d.block.clone(),
        measure,
        at: xy(d.defpt)?,
        mid: xy(d.text_mid)?,
        moved: d.user_text_pos,
        rotation: d.text_rotation,
        value: d.measurement,
        style: d.style.clone(),
        text: d.text.clone(),
    })
}
pub(super) fn editor(a: Annotation) -> Dimension {
    let mut p16 = Vec3::ZERO;
    let (kind, p13, p14, p15) = match a.measure {
        Measure::Angle { a, b, vertex, arc } => {
            let kind = if let Some(p) = arc {
                p16 = v(p);
                DimKind::Angular
            } else {
                DimKind::Angular3P
            };
            (kind, v(a), v(b), v(vertex))
        }
        Measure::ArcLength { a, b, center } => (DimKind::ArcLength, v(a), v(b), v(center)),
        Measure::Ordinate { feature, leader, x } => (DimKind::Ordinate { x_type: x }, v(feature), v(leader), Vec3::ZERO),
        Measure::Linear { a, b, rotation } => (rotation.map_or(DimKind::Aligned, |rotation| DimKind::Linear { rotation }), v(a), v(b), Vec3::ZERO),
        Measure::Radial { point, diameter } => (if diameter { DimKind::Diameter } else { DimKind::Radius }, Vec3::ZERO, Vec3::ZERO, v(point)),
    };
    Dimension {
        kind,
        defpt: v(a.at),
        p13,
        p14,
        p15,
        p16,
        text_mid: v(a.mid),
        user_text_pos: a.moved,
        text_rotation: a.rotation,
        measurement: a.value,
        style: a.style,
        text: a.text,
        block: a.display,
        insertion_point: Vec3::ZERO,
        overrides: Default::default(),
        assoc: a.line.map_or_else(Vec::new, |id| {
            vec![
                DimAssoc { point: "p13".into(), handle: super::Handle(id), snap: AssocSnap::Start },
                DimAssoc { point: "p14".into(), handle: super::Handle(id), snap: AssocSnap::End },
            ]
        }),
        marks: Default::default(),
    }
}
pub(super) fn restore(d: &mut Drawing, formats: &[DimFormat], current: usize) -> Option<()> {
    let base = d.dim_styles.iter().last()?.clone();
    for f in formats {
        d.dim_styles.push(DimStyle {
            name: f.name.clone(),
            scale: f.scale,
            arrow_size: f.arrow,
            text_height: f.height,
            text_gap: f.gap,
            decimals: f.decimals,
            ext_offset: f.offset,
            ext_extend: f.extend,
            ..base.clone()
        });
    }
    if current != 0 {
        d.header.set_str("DIMSTYLE", &formats.get(current - 1)?.name);
        d.sync_dim_vars();
    }
    Some(())
}
pub(super) fn formats(d: &Drawing, base: &mut Drawing) -> Option<(Vec<DimFormat>, usize)> {
    let n = base.dim_styles.len();
    if d.dim_styles.len() > n + MAX_DIM_STYLES {
        return None;
    }
    let mut formats = vec![];
    let active = d.header.get("DIMSTYLE")?.as_str()?;
    let mut current = 0;
    for s in d.dim_styles.iter().skip(n) {
        if s.name.len() > MAX_NAME {
            return None;
        }
        formats.push(DimFormat {
            name: s.name.clone(),
            scale: s.scale,
            arrow: s.arrow_size,
            height: s.text_height,
            gap: s.text_gap,
            decimals: s.decimals,
            offset: s.ext_offset,
            extend: s.ext_extend,
        });
        if active == s.name {
            current = formats.len();
        }
    }
    restore(base, &formats, current)?;
    Some((formats, current))
}
