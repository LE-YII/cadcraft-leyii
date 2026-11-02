//! Reading a raster floor plan into a first draft.
//!
//! This is deliberately conservative. It finds long thin dark strokes that run along the image's
//! axes, pairs the ones a wall's thickness apart, and turns the paired centre lines into walls on
//! axes. Anything it is not sure of — diagonals, furniture outlines, hatching, text — is left out
//! and counted, so the caller knows what the draft does not cover. An agent then corrects the
//! draft against the underlay rather than starting from nothing.
//!
//! The pipeline is local and runs on this machine: grayscale, Otsu threshold, run-length strokes,
//! thin-line filtering, pairing, orthogonal merge. No OCR, no cloud service, no trained model.
//! A diagonal wall is *not* recognised; it is counted as skipped strokes, and the agent draws it
//! with `W add` / `A add`.

use std::collections::BTreeMap;

use cadcraft_geom::Vec2;
use image::GenericImageView;

use crate::model::{Axis, Plan, Wall};

/// The largest underlay accepted (64 Mpx): a bigger image is refused, not decoded blindly.
pub const MAX_PIXELS: u64 = 64_000_000;
/// Longest side the analyser works at. A 2400 px plan keeps walls apart that a 600 px one merges.
pub const WORK_SIDE: u32 = 2400;
/// The shortest run ever accepted, whatever the image size: below this a run is a tick, a hatch
/// line or a speck.
pub const MIN_RUN_MIN: usize = 10;
/// A break this short inside a stroke is a scan artefact (a lighter pixel, a speck of dirt), not
/// a doorway: a real opening in a plan is at least a metre wide.
pub const BRIDGE: usize = 4;
/// A stroke thicker than this (work pixels) is fill, not a line.
pub const MAX_STROKE_WIDTH: f64 = 12.0;

/// How to read the underlay.
#[derive(Clone, Debug)]
pub struct ImportOptions {
    /// Millimetres per pixel of the **original** image. `None`: guessed so the longest stroke is
    /// about 8 m, and the report says the scale was guessed.
    pub mm_per_pixel: Option<f64>,
    /// Wall thickness range to pair strokes across (mm).
    pub wall_min: f64,
    pub wall_max: f64,
    /// The longest a stroke may be and still count as a wall edge (mm): a border or a title block
    /// is longer. 0 = no limit.
    pub max_wall_len: f64,
    /// Which pixels are the drawing: `None` picks whichever of dark-on-light or light-on-dark
    /// describes fewer pixels, which is the drawing's ink in either case. A scan with a dark
    /// border or a large filled area still reads right because the ink is the minority.
    pub foreground: Option<Foreground>,
    /// Treat a filled band as a wall (a plan drawn with solid walls rather than two lines). The
    /// band's own edges become the two faces and its width is the wall's thickness.
    pub solid_walls: bool,
    /// The shortest run kept, as a fraction of the image's longer side, so a small thumbnail and
    /// a large scan are held to the same idea of "long enough to be a wall".
    pub min_run_fraction: f64,
}

/// Which pixels are ink.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Foreground {
    /// Dark ink on a light background (the usual print or white CAD export).
    #[default]
    Dark,
    /// Light ink on a dark background (a dark-theme screenshot, a blueprint scan).
    Light,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions {
            mm_per_pixel: None,
            wall_min: 80.0,
            wall_max: 400.0,
            max_wall_len: 0.0,
            foreground: None,
            solid_walls: true,
            min_run_fraction: 0.03,
        }
    }
}

/// What the import found and what it left out.
#[derive(Clone, Debug, Default)]
pub struct ImportReport {
    /// The underlay's size in pixels, and the size the analyser worked at.
    pub pixels: (u32, u32),
    pub work: (u32, u32),
    /// The scale used, in millimetres per original pixel.
    pub mm_per_pixel: f64,
    pub guessed_scale: bool,
    /// Thin strokes found (wall faces), paired into walls, merged into walls on axes.
    pub strokes: usize,
    pub paired: usize,
    pub axes: usize,
    pub walls: usize,
    /// What was found but not used, by reason (`tooShort`, `tooThick`, `tooLong`, `unpaired`).
    pub skipped: BTreeMap<String, usize>,
    /// Which pixels the analyser took as ink.
    pub foreground: Foreground,
    /// The shortest run it accepted, in work pixels.
    pub min_run: usize,
}

/// Which way a stroke runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    H,
    V,
}

/// One thin dark run along an image axis: a wall-face candidate.
#[derive(Clone, Copy, Debug)]
struct Stroke {
    dir: Dir,
    /// The row (H) or column (V) the stroke's centre sits on, in work pixels.
    line: f64,
    /// The stroke's ends along its direction.
    a: f64,
    b: f64,
    /// Its thickness across the direction (work pixels).
    width: f64,
}

impl Stroke {
    fn len(&self) -> f64 {
        (self.b - self.a).abs()
    }
}

/// The pixel size of a PNG or JPEG, for a caller that places the picture without reading it.
pub fn image_size(bytes: &[u8]) -> Result<(u32, u32), String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("cannot read the image: {e}"))?;
    use image::GenericImageView;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("the image has no pixels".into());
    }
    Ok((w, h))
}

/// Read `bytes` (PNG or JPEG) into a plan: walls on axes, plus a report of what was left out.
///
/// The plan's lengths are in millimetres. `y` points up, as in a drawing, so the plan reads the
/// same way as the image it came from.
pub fn import(bytes: &[u8], opts: &ImportOptions) -> Result<(Plan, ImportReport), String> {
    import_detailed(bytes, opts).map_err(|e| e.to_string())
}

/// Why a picture could not be read as a plan, as data rather than a sentence.
///
/// The message [`import`] returns is English and names settings (`solidWalls`, `minRunFraction`);
/// a translated interface should say the same thing in its own words, so the reason travels
/// structurally and the front end decides how to word it.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportFailure {
    /// The bytes are not an image this build decodes.
    Unreadable(String),
    /// Larger than [`MAX_PIXELS`], or smaller than 8×8.
    BadSize { pixels: (u32, u32), too_big: bool },
    /// The analyser ran and found nothing wall-like.
    NoWalls(NoWalls),
}

/// What the analyser saw when it found no walls.
#[derive(Clone, Debug, PartialEq)]
pub struct NoWalls {
    pub foreground: Foreground,
    pub min_run: usize,
    pub strokes: usize,
    /// Runs dropped for being thicker than a wall face.
    pub too_thick: usize,
    /// Runs dropped for being shorter than `min_run`.
    pub too_short: usize,
    /// Runs that were found but had no partner a wall's thickness away.
    pub unpaired: usize,
}

impl std::fmt::Display for ImportFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportFailure::Unreadable(e) => write!(f, "cannot read the image: {e}"),
            ImportFailure::BadSize { pixels: (w, h), too_big: true } => {
                write!(f, "the image is {w}×{h}: larger than the {MAX_PIXELS} pixel limit")
            }
            ImportFailure::BadSize { pixels: (w, h), too_big: false } => write!(f, "the image is {w}×{h}, too small to read"),
            ImportFailure::NoWalls(n) => f.write_str(&no_walls_message(n)),
        }
    }
}

/// [`import`], with the reason as data when it fails.
pub fn import_detailed(bytes: &[u8], opts: &ImportOptions) -> std::result::Result<(Plan, ImportReport), ImportFailure> {
    let img = image::load_from_memory(bytes).map_err(|e| ImportFailure::Unreadable(e.to_string()))?;
    let (w, h) = img.dimensions();
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(ImportFailure::BadSize { pixels: (w, h), too_big: true });
    }
    if w < 8 || h < 8 {
        return Err(ImportFailure::BadSize { pixels: (w, h), too_big: false });
    }
    let gray = img.to_luma8();
    let scale = (f64::from(WORK_SIDE) / f64::from(w.max(h))).min(1.0);
    let (ww, wh) =
        if scale < 1.0 { ((f64::from(w) * scale).round().max(16.0) as u32, (f64::from(h) * scale).round().max(16.0) as u32) } else { (w, h) };
    let small = if ww == w && wh == h { gray } else { image::imageops::resize(&gray, ww, wh, image::imageops::FilterType::Triangle) };
    let work_scale = f64::from(w) / f64::from(ww);

    let threshold = otsu(small.as_raw());
    // Ink is the minority class. A dark-on-light plan has dark ink; a dark-theme screenshot or a
    // blueprint has light ink, and treating its background as ink would read the page, not the
    // drawing.
    let dark_count = small.as_raw().iter().filter(|&&v| v <= threshold).count();
    let total = small.as_raw().len().max(1);
    let auto = if dark_count * 2 <= total { Foreground::Dark } else { Foreground::Light };
    let ink = opts.foreground.unwrap_or(auto);
    let dark: Vec<bool> = small.as_raw().iter().map(|&v| if ink == Foreground::Dark { v <= threshold } else { v > threshold }).collect();
    // A wall is a long run: hold the threshold to the image size, with a floor so a tiny image
    // still needs a visible stroke.
    let min_run = ((ww.max(wh) as f64 * opts.min_run_fraction.clamp(0.0, 0.5)) as usize).clamp(MIN_RUN_MIN, 4096);
    let (mut horizontal, mut vertical) = strokes(&dark, ww as usize, wh as usize, min_run, opts.solid_walls);

    // Millimetres per work pixel, and per original pixel (the caller's unit).
    let mm_work = match opts.mm_per_pixel.map(|m| m * work_scale).filter(|m| m.is_finite() && *m > 0.0) {
        Some(m) => m,
        None => {
            let longest = horizontal.iter().chain(vertical.iter()).map(Stroke::len).fold(0.0f64, f64::max);
            if longest > 0.0 { 8000.0 / longest } else { 10.0 }
        }
    };
    let mut report = ImportReport {
        pixels: (w, h),
        work: (ww, wh),
        mm_per_pixel: mm_work / work_scale,
        guessed_scale: opts.mm_per_pixel.is_none(),
        foreground: ink,
        min_run,
        ..Default::default()
    };

    // Length filters, in millimetres so a caller's limits mean the same at any resolution.
    let max_len = if opts.max_wall_len > 0.0 { opts.max_wall_len / mm_work } else { f64::INFINITY };
    let short = min_run as f64;
    let filter = |list: &mut Vec<Stroke>, report: &mut ImportReport| {
        let before = list.len();
        list.retain(|s| {
            if s.len() < short {
                *report.skipped.entry("tooShort".into()).or_default() += 1;
                false
            } else if s.width > MAX_STROKE_WIDTH {
                *report.skipped.entry("tooThick".into()).or_default() += 1;
                false
            } else if s.len() > max_len {
                *report.skipped.entry("tooLong".into()).or_default() += 1;
                false
            } else {
                true
            }
        });
        let _ = before;
    };
    filter(&mut horizontal, &mut report);
    filter(&mut vertical, &mut report);
    report.strokes = horizontal.len() + vertical.len();

    let (walls_h, paired_h) = pair(&horizontal, opts, mm_work, &mut report);
    let (walls_v, paired_v) = pair(&vertical, opts, mm_work, &mut report);
    report.paired = paired_h + paired_v;

    let mut plan = Plan::new("Imported plan");
    plan.mm_per_pixel = report.mm_per_pixel;
    // Pixel (x, row) → plan (x·mm, (height − row)·mm): y up.
    let to_world = |p: (f64, f64)| Vec2::new(p.0 * mm_work, (wh as f64 - p.1) * mm_work);
    let mut walls: Vec<(Vec2, Vec2, f64)> = Vec::new();
    for d in walls_h.into_iter().chain(walls_v) {
        let (a, b) = d.ends();
        walls.push((to_world(a), to_world(b), d.thickness_mm));
    }
    let walls = merge_collinear(walls);
    let (axes, follows) = axes_for(&walls);
    plan.axes = axes;
    for (i, (a, b, th)) in walls.iter().enumerate() {
        let id = plan.next_id("W");
        let mut w = Wall::straight(id, *a, *b, *th);
        w.axis = follows.get(i).cloned().flatten();
        if w.axis.is_none() {
            w.follow = false;
        }
        plan.walls.push(w);
    }
    if plan.walls.is_empty() {
        return Err(ImportFailure::NoWalls(NoWalls {
            foreground: report.foreground,
            min_run: report.min_run,
            strokes: report.strokes,
            too_thick: report.skipped.get("tooThick").copied().unwrap_or(0),
            too_short: report.skipped.get("tooShort").copied().unwrap_or(0),
            unpaired: report.skipped.get("unpaired").copied().unwrap_or(0),
        }));
    }
    report.axes = plan.axes.len();
    report.walls = plan.walls.len();
    plan.validate().map_err(|e| ImportFailure::Unreadable(e.to_string()))?;
    Ok((plan, report))
}

/// Otsu's threshold: the level that best separates the image into two classes.
fn otsu(gray: &[u8]) -> u8 {
    let mut hist = [0u32; 256];
    for &v in gray {
        hist[v as usize] = hist[v as usize].saturating_add(1);
    }
    let total: u64 = gray.len() as u64;
    if total == 0 {
        return 128;
    }
    let sum: u64 = hist.iter().enumerate().map(|(i, &n)| i as u64 * u64::from(n)).sum();
    let (mut sum_b, mut w_b, mut best, mut best_t) = (0u64, 0u64, 0.0f64, 128u8);
    for (t, &n) in hist.iter().enumerate() {
        w_b += u64::from(n);
        if w_b == 0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f == 0 {
            break;
        }
        sum_b += t as u64 * u64::from(n);
        let m_b = sum_b as f64 / w_b as f64;
        let m_f = (sum - sum_b) as f64 / w_f as f64;
        let between = w_b as f64 * w_f as f64 * (m_b - m_f) * (m_b - m_f);
        if between > best {
            best = between;
            best_t = t as u8;
        }
    }
    best_t
}

/// Long ink runs along both axes: the wall faces of a plan.
///
/// Two shapes of drawing give the same faces:
///
/// * Two thin lines a wall's thickness apart (an outline plan). Each line is a run whose rows
///   just outside it are clear.
/// * One filled band (a solid-wall plan). Then the band's two **edges** are the faces: a run of
///   the right thickness whose outside is clear on one side and whose inside is filled across
///   the run is recorded once per edge, so the pairer sees two faces a thickness apart exactly as
///   it does for an outline.
///
/// Runs in adjacent rows covering the same span are one stroke, and a run a few pixels short is
/// bridged so a speck of dirt does not cut a wall in two.
fn strokes(dark: &[bool], w: usize, h: usize, min_run: usize, solid_walls: bool) -> (Vec<Stroke>, Vec<Stroke>) {
    let at = |x: usize, y: usize| dark.get(y * w + x).copied().unwrap_or(false);
    // The share of a span that is dark on a neighbouring row/column: a clear side is mostly light.
    let clear_row = |x0: usize, x1: usize, y: Option<usize>| match y {
        None => true,
        Some(y) if y >= h => true,
        Some(y) => {
            let span = x1.saturating_sub(x0).max(1);
            (x0..x1).filter(|&x| at(x, y)).count() * 5 <= span
        }
    };
    let clear_col = |y0: usize, y1: usize, x: Option<usize>| match x {
        None => true,
        Some(x) if x >= w => true,
        Some(x) => {
            let span = y1.saturating_sub(y0).max(1);
            (y0..y1).filter(|&y| at(x, y)).count() * 5 <= span
        }
    };

    let mut horizontal = Vec::new();
    for y in 0..h {
        let mut x = 0;
        while x < w {
            if !at(x, y) {
                x += 1;
                continue;
            }
            let start = x;
            x = run_end_h(dark, w, h, y, x);
            let len = x - start;
            if len < min_run {
                continue;
            }
            let above = y.checked_sub(1);
            let below = Some(y + 1);
            let top = clear_row(start, x, above);
            let bottom = clear_row(start, x, below);
            if top && bottom {
                horizontal.push(Stroke { dir: Dir::H, line: y as f64 + 0.5, a: start as f64, b: x as f64, width: 1.0 });
            } else if solid_walls && (top || bottom) {
                // A filled band: this row is an edge of it, so the face sits on the band's
                // *boundary*, not through the first row of pixels. Without the half-pixel the two
                // edges of an n-pixel band measure n-1 apart.
                let line = if top && above == Some(y.wrapping_sub(1)) && y > 0 { y as f64 } else { y as f64 + 1.0 };
                horizontal.push(Stroke { dir: Dir::H, line, a: start as f64, b: x as f64, width: 1.0 });
            }
        }
    }
    let mut vertical = Vec::new();
    for x in 0..w {
        let mut y = 0;
        while y < h {
            if !at(x, y) {
                y += 1;
                continue;
            }
            let start = y;
            y = run_end_v(dark, w, h, x, y);
            let len = y - start;
            if len < min_run {
                continue;
            }
            let left = x.checked_sub(1);
            let right = Some(x + 1);
            let left_clear = clear_col(start, y, left);
            let right_clear = clear_col(start, y, right);
            if left_clear && right_clear {
                vertical.push(Stroke { dir: Dir::V, line: x as f64 + 0.5, a: start as f64, b: y as f64, width: 1.0 });
            } else if solid_walls && (left_clear || right_clear) {
                let line = if left_clear { x as f64 } else { x as f64 + 1.0 };
                vertical.push(Stroke { dir: Dir::V, line, a: start as f64, b: y as f64, width: 1.0 });
            }
        }
    }
    (merge_thickness(horizontal), merge_thickness(vertical))
}

/// Where the dark run starting at `x` in row `y` ends, bridging breaks no longer than
/// [`BRIDGE`] that are followed by more dark pixels.
fn run_end_h(dark: &[bool], w: usize, h: usize, y: usize, x: usize) -> usize {
    let _ = h;
    let at = |k: usize| k < w && dark.get(y * w + k).copied().unwrap_or(false);
    let mut end = x;
    let mut k = x;
    while k < w {
        if at(k) {
            end = k + 1;
            k += 1;
            continue;
        }
        let mut gap = 1;
        while gap <= BRIDGE && k + gap < w && !at(k + gap) {
            gap += 1;
        }
        if gap > BRIDGE || k + gap >= w {
            break;
        }
        k += gap;
    }
    end
}

/// The vertical form of [`run_end_h`].
fn run_end_v(dark: &[bool], w: usize, h: usize, x: usize, y: usize) -> usize {
    let at = |k: usize| k < h && dark.get(k * w + x).copied().unwrap_or(false);
    let mut end = y;
    let mut k = y;
    while k < h {
        if at(k) {
            end = k + 1;
            k += 1;
            continue;
        }
        let mut gap = 1;
        while gap <= BRIDGE && k + gap < h && !at(k + gap) {
            gap += 1;
        }
        if gap > BRIDGE || k + gap >= h {
            break;
        }
        k += gap;
    }
    end
}

/// Runs in adjacent rows (columns) covering the same span are one thick stroke: merge them and
/// keep the span's union and the centre line's mean.
fn merge_thickness(mut list: Vec<Stroke>) -> Vec<Stroke> {
    list.sort_by(|a, b| a.line.partial_cmp(&b.line).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<Stroke> = Vec::new();
    // Every edge of one band has the same span, and only that. A band's interior rows have the
    // same span too, but they are not edges and never reach here; merging by adjacency alone
    // would fold a band's two edges (12 px apart) into one stroke of the wrong thickness. So a
    // run joins the previous one only when their spans match to within a pixel and they are
    // adjacent rows: that is one stroke drawn a few pixels thick, not two faces of a wall.
    for s in list {
        match out.last_mut() {
            Some(last) if (s.line - last.line) <= 1.5 && (s.a - last.a).abs() <= 1.5 && (s.b - last.b).abs() <= 1.5 => {
                let n = last.width;
                last.width = n + 1.0;
                last.line = (last.line * n + s.line) / (n + 1.0);
            }
            _ => out.push(s),
        }
    }
    out
}

/// A wall found by pairing two faces.
#[derive(Clone, Copy, Debug)]
struct WallDraft {
    dir: Dir,
    a: (f64, f64),
    b: (f64, f64),
    thickness_mm: f64,
}

impl WallDraft {
    fn ends(&self) -> ((f64, f64), (f64, f64)) {
        match self.dir {
            Dir::H | Dir::V => (self.a, self.b),
        }
    }
}

/// Pair strokes across their direction into walls: two faces a wall's thickness apart, covering
/// an overlapping span. Each stroke is used once, and the pair closest to the middle of the
/// allowed thickness range wins, so a wall face does not pair with the far face of a neighbouring
/// wall.
fn pair(strokes: &[Stroke], opts: &ImportOptions, mm: f64, report: &mut ImportReport) -> (Vec<WallDraft>, usize) {
    let mut sorted: Vec<Stroke> = strokes.to_vec();
    sorted.sort_by(|a, b| a.line.partial_cmp(&b.line).unwrap_or(std::cmp::Ordering::Equal));
    let min = (opts.wall_min.max(1.0) / mm).max(1.0);
    let max = (opts.wall_max.max(opts.wall_min) / mm).max(min);
    let ideal = (min + max) / 2.0;
    let mut used = vec![false; sorted.len()];
    let mut walls = Vec::new();
    let mut pairs = 0;
    for i in 0..sorted.len() {
        if used.get(i).copied().unwrap_or(true) {
            continue;
        }
        let Some(s) = sorted.get(i) else { continue };
        let mut best: Option<(usize, f64)> = None;
        for j in (i + 1)..sorted.len() {
            if used.get(j).copied().unwrap_or(true) {
                continue;
            }
            let Some(o) = sorted.get(j) else { continue };
            let gap = o.line - s.line;
            if gap > max + 1e-9 {
                break;
            }
            // The two faces must overlap along the run, not merely be parallel nearby.
            if s.a.max(o.a) >= s.b.min(o.b) {
                continue;
            }
            let score = (gap - ideal).abs();
            if best.is_none_or(|(_, bs)| score < bs) {
                best = Some((j, score));
            }
        }
        let Some((j, _)) = best else {
            *report.skipped.entry("unpaired".into()).or_default() += 1;
            continue;
        };
        let Some(o) = sorted.get(j) else { continue };
        used[i] = true;
        used[j] = true;
        pairs += 1;
        let lo = s.a.max(o.a);
        let hi = s.b.min(o.b);
        let centre = (s.line + o.line) / 2.0;
        let thickness = (o.line - s.line).abs() * mm;
        let (a, b) = match s.dir {
            Dir::H => ((lo, centre), (hi, centre)),
            Dir::V => ((centre, lo), (centre, hi)),
        };
        walls.push(WallDraft { dir: s.dir, a, b, thickness_mm: thickness });
    }
    // Strokes left over are reported once, not per stroke twice.
    (walls, pairs)
}

/// Join collinear walls that overlap or touch, so a wall drawn in pieces is one wall.
fn merge_collinear(walls: Vec<(Vec2, Vec2, f64)>) -> Vec<(Vec2, Vec2, f64)> {
    let mut out: Vec<(Vec2, Vec2, f64)> = Vec::new();
    for (a, b, th) in walls {
        let horizontal = (b.x - a.x).abs() >= (b.y - a.y).abs();
        let mut merged = false;
        for w in &mut out {
            let (c, d, wth) = *w;
            if ((d.x - c.x).abs() >= (d.y - c.y).abs()) != horizontal || (wth - th).abs() > th * 0.4 + 1.0 {
                continue;
            }
            let near = if horizontal { (a.y - c.y).abs() <= th * 0.6 + 1.0 } else { (a.x - c.x).abs() <= th * 0.6 + 1.0 };
            if !near {
                continue;
            }
            let (a0, a1) = if horizontal { (a.x.min(b.x), a.x.max(b.x)) } else { (a.y.min(b.y), a.y.max(b.y)) };
            let (c0, c1) = if horizontal { (c.x.min(d.x), c.x.max(d.x)) } else { (c.y.min(d.y), c.y.max(d.y)) };
            let (lo, hi) = (a0.min(c0), a1.max(c1));
            let centre = if horizontal { (a.y + c.y) / 2.0 } else { (a.x + c.x) / 2.0 };
            *w = if horizontal {
                (Vec2::new(lo, centre), Vec2::new(hi, centre), (wth + th) / 2.0)
            } else {
                (Vec2::new(centre, lo), Vec2::new(centre, hi), (wth + th) / 2.0)
            };
            merged = true;
            break;
        }
        if !merged {
            out.push((a, b, th));
        }
    }
    out
}

/// One axis per distinct wall centre line, and which axis each wall follows.
///
/// Chinese plans number the axes across the short page direction and letter them across the long
/// one; here vertical axes get the numbers and horizontal axes the letters, numbered left to
/// right and bottom to top.
fn axes_for(walls: &[(Vec2, Vec2, f64)]) -> (Vec<Axis>, Vec<Option<String>>) {
    let mut lines: Vec<(bool, f64, f64, f64)> = Vec::new(); // (horizontal, centre, lo, hi)
    for (a, b, _) in walls {
        let horizontal = (b.x - a.x).abs() >= (b.y - a.y).abs();
        let (centre, lo, hi) =
            if horizontal { ((a.y + b.y) / 2.0, a.x.min(b.x), a.x.max(b.x)) } else { ((a.x + b.x) / 2.0, a.y.min(b.y), a.y.max(b.y)) };
        if let Some(l) = lines.iter_mut().find(|l| l.0 == horizontal && (l.1 - centre).abs() < 1.0) {
            l.2 = l.2.min(lo);
            l.3 = l.3.max(hi);
        } else {
            lines.push((horizontal, centre, lo, hi));
        }
    }
    let mut vertical: Vec<(bool, f64, f64, f64)> = lines.iter().copied().filter(|l| !l.0).collect();
    let mut horizontal: Vec<(bool, f64, f64, f64)> = lines.iter().copied().filter(|l| l.0).collect();
    vertical.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    horizontal.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

    let mut axes = Vec::new();
    let mut names: Vec<(bool, f64, String)> = Vec::new();
    for (i, l) in vertical.iter().enumerate() {
        let id = format!("A{}", i + 1);
        axes.push(Axis { id: id.clone(), a: Vec2::new(l.1, l.2), b: Vec2::new(l.1, l.3), label: (i + 1).to_string(), bubble: true });
        names.push((false, l.1, id));
    }
    for (i, l) in horizontal.iter().enumerate() {
        let id = format!("A{}", letter_label(i + 1));
        axes.push(Axis { id: id.clone(), a: Vec2::new(l.2, l.1), b: Vec2::new(l.3, l.1), label: letter_label(i + 1), bubble: true });
        names.push((true, l.1, id));
    }
    let follows = walls
        .iter()
        .map(|(a, b, _)| {
            let horizontal = (b.x - a.x).abs() >= (b.y - a.y).abs();
            let centre = if horizontal { (a.y + b.y) / 2.0 } else { (a.x + b.x) / 2.0 };
            names.iter().find(|(h, c, _)| *h == horizontal && (c - centre).abs() < 1.0).map(|(_, _, id)| id.clone())
        })
        .collect();
    (axes, follows)
}

/// A letter label for the `n`-th horizontal axis (A..Z, then AA, AB…).
fn letter_label(n: usize) -> String {
    let n = n.saturating_sub(1);
    let letter = char::from(b'A' + (n % 26) as u8);
    if n < 26 { letter.to_string() } else { format!("{letter}{}", n / 26) }
}

/// Why nothing was recognised, and what to try. A bare "no walls" leaves the caller guessing
/// whether the picture was wrong or its settings were.
fn no_walls_message(report: &NoWalls) -> String {
    let mut msg = String::from("no walls were recognised in this picture");
    let ink = match report.foreground {
        Foreground::Dark => "dark ink on a light background",
        Foreground::Light => "light ink on a dark background",
    };
    msg.push_str(&format!(" (read as {ink}, runs of at least {} px)", report.min_run));
    let too_thick = report.too_thick;
    let too_short = report.too_short;
    if too_thick > 0 && too_short == 0 {
        msg.push_str(&format!(
            "; {too_thick} runs were too thick to be a wall face — the plan may draw walls as solid bands, which needs `solidWalls`, or the picture is too small to resolve them"
        ));
    } else if too_short > 0 && too_thick == 0 {
        msg.push_str(&format!("; {too_short} runs were shorter than that — try a larger picture or a smaller `minRunFraction`"));
    } else if report.unpaired > 0 && report.strokes > 0 {
        msg.push_str(&format!(
            "; {} lines were found but no two sat a wall's thickness apart — set the wall thickness range to match the drawing, or pass `mmPerPixel` so thicknesses are in real units",
            report.strokes
        ));
    } else {
        msg.push_str(": is this a floor plan? A key, a site map or a photo of a building will not read as one");
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 400×300 white image with a rectangular room drawn as two lines 12 px apart.
    fn room_png() -> Vec<u8> {
        let (w, h) = (400u32, 300u32);
        let mut img = image::GrayImage::from_pixel(w, h, image::Luma([255u8]));
        for x in 50..=350 {
            for y in [60u32, 72, 228, 240] {
                if x < w && y < h {
                    img.put_pixel(x, y, image::Luma([0u8]));
                }
            }
        }
        for y in 60..=240 {
            for x in [50u32, 62, 338, 350] {
                if x < w && y < h {
                    img.put_pixel(x, y, image::Luma([0u8]));
                }
            }
        }
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png).expect("encode");
        out.into_inner()
    }

    #[test]
    fn a_simple_room_yields_walls_on_axes() {
        let (plan, report) = import(&room_png(), &ImportOptions { mm_per_pixel: Some(25.0), ..Default::default() }).expect("import");
        assert!(report.paired >= 2, "{report:?}");
        assert!(plan.walls.len() >= 2, "{:?}", plan.walls.len());
        assert!(!plan.axes.is_empty());
        // 12 px between the faces of a wall, at 25 mm per pixel.
        assert!(plan.walls.iter().all(|w| (w.thickness - 300.0).abs() < 1.0), "{:?}", plan.walls.iter().map(|w| w.thickness).collect::<Vec<_>>());
    }

    #[test]
    fn the_scale_is_carried_through_a_downscaled_image() {
        let (plan, report) = import(&room_png(), &ImportOptions { mm_per_pixel: Some(10.0), ..Default::default() }).expect("import");
        assert!(!report.guessed_scale);
        assert!((report.mm_per_pixel - 10.0).abs() < 1e-9);
        assert!(plan.mm_per_pixel > 0.0);
    }

    #[test]
    fn a_blank_image_is_refused_with_a_reason() {
        let img = image::GrayImage::from_pixel(100, 100, image::Luma([255u8]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png).expect("encode");
        let err = import(out.get_ref(), &ImportOptions::default()).expect_err("no walls");
        assert!(err.contains("no walls"), "{err}");
    }

    #[test]
    fn a_filled_band_is_a_wall_only_when_solid_walls_are_on() {
        // A 120 px wide, 40 px thick solid bar: a wall drawn filled, not as two lines.
        let (w, h) = (200u32, 120u32);
        let mut img = image::GrayImage::from_pixel(w, h, image::Luma([255u8]));
        for y in 40..80 {
            for x in 40..160 {
                img.put_pixel(x, y, image::Luma([0u8]));
            }
        }
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png).expect("encode");
        let dark: Vec<bool> = image::load_from_memory(out.get_ref()).expect("decode").to_luma8().as_raw().iter().map(|&v| v < 128).collect();
        let (h_off, _) = strokes(&dark, w as usize, h as usize, 24, false);
        assert!(h_off.is_empty(), "a filled band is not two lines: {h_off:?}");
        let (h_on, _) = strokes(&dark, w as usize, h as usize, 24, true);
        assert_eq!(h_on.len(), 2, "its two edges are faces: {h_on:?}");
    }

    /// A dark-theme drawing: light lines on a dark background, the same room as [`room_png`].
    fn dark_room_png() -> Vec<u8> {
        let (w, h) = (400u32, 300u32);
        let mut img = image::GrayImage::from_pixel(w, h, image::Luma([20u8]));
        for x in 50..=350 {
            for y in [60u32, 72, 228, 240] {
                if x < w && y < h {
                    img.put_pixel(x, y, image::Luma([235u8]));
                }
            }
        }
        for y in 60..=240 {
            for x in [50u32, 62, 338, 350] {
                if x < w && y < h {
                    img.put_pixel(x, y, image::Luma([235u8]));
                }
            }
        }
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png).expect("encode");
        out.into_inner()
    }

    /// A plan whose walls are drawn as solid filled bands 12 px thick.
    fn solid_room_png() -> Vec<u8> {
        let (w, h) = (400u32, 300u32);
        let mut img = image::GrayImage::from_pixel(w, h, image::Luma([255u8]));
        for y in 60..72 {
            for x in 50..=350 {
                img.put_pixel(x, y, image::Luma([0u8]));
            }
        }
        for y in 228..240 {
            for x in 50..=350 {
                img.put_pixel(x, y, image::Luma([0u8]));
            }
        }
        for x in 50..62 {
            for y in 60..=240 {
                img.put_pixel(x, y, image::Luma([0u8]));
            }
        }
        for x in 338..350 {
            for y in 60..=240 {
                img.put_pixel(x, y, image::Luma([0u8]));
            }
        }
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png).expect("encode");
        out.into_inner()
    }

    #[test]
    fn light_ink_on_a_dark_background_reads_the_same_room() {
        let (plan, report) = import(&dark_room_png(), &ImportOptions { mm_per_pixel: Some(25.0), ..Default::default() }).expect("import");
        assert_eq!(report.foreground, Foreground::Light, "the ink is the minority class");
        assert!(plan.walls.len() >= 2, "{:?}", plan.walls.len());
        assert!(plan.walls.iter().all(|w| (w.thickness - 300.0).abs() < 1.0));
    }

    #[test]
    fn a_plan_with_solid_walls_reads_its_bands() {
        let (plan, report) = import(&solid_room_png(), &ImportOptions { mm_per_pixel: Some(25.0), ..Default::default() }).expect("import");
        assert_eq!(report.foreground, Foreground::Dark);
        assert!(plan.walls.len() >= 2, "{:?}", plan.walls.len());
        assert!(plan.walls.iter().all(|w| (w.thickness - 300.0).abs() < 1.0), "{:?}", plan.walls.iter().map(|w| w.thickness).collect::<Vec<_>>());
    }

    #[test]
    fn a_picture_with_nothing_wall_like_says_why() {
        let img = image::GrayImage::from_pixel(200, 200, image::Luma([255u8]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png).expect("encode");
        let err = import(out.get_ref(), &ImportOptions::default()).expect_err("nothing to read");
        assert!(err.contains("no walls"), "{err}");
        assert!(err.contains("floor plan"), "the message points at the picture: {err}");
    }

    #[test]
    fn otsu_finds_the_gap_between_two_levels() {
        let gray: Vec<u8> = (0..1000).map(|i| if i % 2 == 0 { 20 } else { 230 }).collect();
        let t = otsu(&gray);
        assert!((20..230).contains(&t), "{t}");
    }

    #[test]
    fn axis_letters_run_a_b_then_aa() {
        assert_eq!(letter_label(1), "A");
        assert_eq!(letter_label(2), "B");
        assert_eq!(letter_label(27), "A1");
    }

    #[test]
    fn merging_joins_two_pieces_of_one_wall() {
        let merged =
            merge_collinear(vec![(Vec2::new(0.0, 0.0), Vec2::new(1000.0, 0.0), 200.0), (Vec2::new(900.0, 5.0), Vec2::new(3000.0, 5.0), 200.0)]);
        assert_eq!(merged.len(), 1);
        assert!((merged[0].1.x - 3000.0).abs() < 1e-6);
    }

    #[test]
    fn axes_are_numbered_from_the_left_and_bottom() {
        let walls = vec![
            (Vec2::new(0.0, 0.0), Vec2::new(3000.0, 0.0), 200.0),
            (Vec2::new(0.0, 3000.0), Vec2::new(3000.0, 3000.0), 200.0),
            (Vec2::new(0.0, 0.0), Vec2::new(0.0, 3000.0), 200.0),
        ];
        let (axes, follows) = axes_for(&walls);
        assert_eq!(axes.len(), 3);
        assert!(axes.iter().any(|a| a.label == "1"), "{:?}", axes.iter().map(|a| &a.label).collect::<Vec<_>>());
        assert!(axes.iter().any(|a| a.label == "A" || a.label == "B"));
        assert_eq!(follows.len(), 3);
        assert!(follows.iter().all(Option::is_some));
    }
}
