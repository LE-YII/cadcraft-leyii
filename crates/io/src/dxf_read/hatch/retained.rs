//! Keep exact ellipses and control-point splines alongside the editor's sampled HATCH loops. Only
//! complete, unprojected paths in the supported subset can be replayed on save.
use std::collections::BTreeMap;
use std::sync::Arc;

use super::{Handle, Hatch, HatchLoop, Spline, T, Tag, Vec2};
use cadcraft_doc::{
    Drawing,
    foreign::{HatchEdge, HatchPath, OpenHatch},
};

// Bound the extra storage independently of the tessellator's point budget.
const MAX_ITEMS: usize = 1_000_000;

#[derive(Default)]
pub(crate) struct Retained {
    items: usize,
    open: BTreeMap<Handle, OpenHatch>,
    paths: BTreeMap<Handle, BTreeMap<usize, HatchPath>>,
}

impl Retained {
    pub(crate) fn capture(&mut self, handle: Handle, tags: &[Tag], hatch: &Hatch) {
        let t = T(tags);
        let open = hatch.associative && hatch.loops.is_empty() && t.i(91) == Some(1);
        if !open && !hatch.loops.iter().any(|l| l.boundary_flags.unwrap_or_default() & HatchLoop::SAMPLED_CURVE != 0)
            || t.fd(210, 0.) != 0.
            || t.fd(220, 0.) != 0.
            || t.fd(230, 1.) != 1.
            || !open && t.i(91) != Some(hatch.loops.len() as i64)
        {
            return;
        }
        let Some(start) = tags.iter().position(|t| t.code == 91) else { return };
        let Some(rest) = tags.get(start + 1..) else { return };
        let Some(end) = rest.iter().position(|t| t.code == 75) else { return };
        let Some(data) = rest.get(..end) else { return };
        if open {
            if data.len() <= MAX_ITEMS.saturating_sub(self.items)
                && let Some((flag, path)) = data.split_first()
                && flag.code == 92
                && matches!(flag.i64(), 32 | 33 | 48 | 49)
                && let Some((edges, sources)) = Groups(path.iter()).edges(true)
            {
                self.items += data.len();
                self.open.insert(handle, OpenHatch { flags: flag.i64(), edges, sources, elevation: hatch.elevation });
            }
            return;
        }
        if data.iter().filter(|t| t.code == 92).count() != hatch.loops.len() {
            return;
        }
        for (index, (path, boundary)) in data.split(|t| t.code == 92).skip(1).zip(&hatch.loops).enumerate() {
            let cost = path.len().saturating_add(boundary.vertices.len());
            if cost > MAX_ITEMS.saturating_sub(self.items)
                || boundary.boundary_flags.unwrap_or_default() & HatchLoop::SAMPLED_CURVE == 0
                || !boundary.vertices.iter().all(|v| v.p.is_finite() && v.bulge.is_finite())
            {
                continue;
            }
            if let Some((edges, _)) = Groups(path.iter()).edges(false) {
                self.items += cost;
                self.paths.entry(handle).or_default().insert(index, HatchPath { vertices: boundary.vertices.clone(), edges });
            }
        }
    }

    pub(crate) fn attach(self, drawing: &mut Drawing) {
        for (handle, path) in self.open {
            Arc::make_mut(&mut drawing.foreign).entities.entry(handle).or_default().open_hatch = Some(Arc::new(path));
        }
        for (handle, paths) in self.paths {
            Arc::make_mut(&mut drawing.foreign).entities.entry(handle).or_default().hatch_paths = Some(Arc::new(paths));
        }
    }
}

// Unlike the tolerant display reader, require each group in order, never seek past
// an unknown edge or keep a partial path. Source handles are rebuilt by the writer.
struct Groups<'a>(std::slice::Iter<'a, Tag>);
impl Groups<'_> {
    fn count(&mut self, code: i32) -> Option<usize> {
        let value = self.0.next().filter(|t| t.code == code)?.i64();
        usize::try_from(value).ok().filter(|n| *n <= 100_000)
    }
    fn number(&mut self, code: i32) -> Option<f64> {
        let v = self.0.next().filter(|t| t.code == code)?.f64();
        v.is_finite().then_some(v)
    }
    fn point(&mut self, code: i32) -> Option<Vec2> {
        Some(Vec2::new(self.number(code)?, self.number(code + 10)?))
    }
    fn edges(mut self, open: bool) -> Option<(Vec<HatchEdge>, Vec<Handle>)> {
        let mut edges = Vec::new();
        let mut has_sampled_curve = false;
        for _ in 0..self.count(93)? {
            edges.push(match self.count(72)? {
                1 => HatchEdge::Line(self.point(10)?, self.point(11)?),
                2 => HatchEdge::Arc {
                    center: self.point(10)?,
                    radius: self.number(40).filter(|r| *r > 0.)?,
                    start_deg: self.number(50)?,
                    end_deg: self.number(51)?,
                    ccw: self.count(73).filter(|v| *v <= 1)? != 0,
                },
                3 => {
                    let center = self.point(10)?;
                    let major = self.point(11)?;
                    let length = major.len();
                    if !length.is_finite() || length <= 0. {
                        return None;
                    }
                    has_sampled_curve = true;
                    HatchEdge::Ellipse {
                        center,
                        major,
                        ratio: self.number(40).filter(|r| *r > 0. && *r <= 1.)?,
                        start_deg: self.number(50)?,
                        end_deg: self.number(51)?,
                        ccw: self.count(73).filter(|v| *v <= 1)? != 0,
                    }
                }
                4 => {
                    let degree = self.count(94)?;
                    if !(1..=10).contains(&degree) || self.count(73)? != 0 || self.count(74)? != 0 {
                        return None;
                    }
                    let nk = self.count(95)?;
                    let nc = self.count(96)?;
                    if nk != nc + degree + 1 || nk + nc * 2 > self.0.len() {
                        return None;
                    }
                    let knots = (0..nk).map(|_| self.number(40)).collect::<Option<Vec<_>>>()?;
                    let control = (0..nc).map(|_| self.point(10)).collect::<Option<Vec<_>>>()?;
                    let spline = Spline { degree, knots, control, ..Default::default() };
                    if !spline.is_valid() || spline.domain().0 >= spline.domain().1 {
                        return None;
                    }
                    // A zero fit count is optional. Do not consume the path's source count.
                    if matches!(self.0.as_slice(), [a,b,..] if a.code == 97 && matches!(b.code, 72 | 97)) && self.count(97)? != 0 {
                        return None;
                    }
                    has_sampled_curve = true;
                    HatchEdge::Spline { degree, knots: spline.knots, control: spline.control }
                }
                _ => return None,
            });
        }
        let sources = self.count(97)?;
        if self.0.len() != sources || !self.0.clone().all(|t| t.code == 330) {
            return None;
        }
        if !open {
            return has_sampled_curve.then_some((edges, Vec::new()));
        }
        if edges.is_empty() || !(1..=super::MAX_HATCH_SOURCES).contains(&sources) {
            return None;
        }
        let handles = self.0.map(|t| Handle::parse_hex(&t.str()).filter(|h| h.0 != 0)).collect::<Option<Vec<_>>>()?;
        Some((edges, handles))
    }
}
