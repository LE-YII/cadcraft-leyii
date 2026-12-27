//! Loss-checked projection between the shared editing model and native DWG.
//! No DXF groups, intermediary document or third-party drawing types here.
use crate::{Drawing, IoError, ReadControl, Result};
use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{
    Arc, Attrib, AttribModes, Block, Circle, Common, Entity, EntityKind, EntityStore, HAlign, Handle, Insert, Layer, Line, Linetype, Lineweight,
    LwPolyline, MText, Point, Text, TextStyle, Transparency, VAlign, read_control::ReadStage,
};
use cadcraft_geom::{PolyVertex, Vec2, Vec3};
use craft_dwg::direct::Curve;
use craft_dwg::{
    delta::Shape,
    direct::{
        Alpha, Attribute, Definition, EmbeddedText, Geometry, Label, LayerState, MAX_ATTRIBUTES, MAX_BLOCKS, MAX_CAPTION, MAX_DASHES,
        MAX_DESCRIPTION, MAX_FONT, MAX_ITEMS, MAX_LAYERS, MAX_NAME, MAX_PATTERNS, MAX_STYLES, Model, Object, Paint, Paragraph, Pattern, Profile,
        Reference, Style, TextBudget, paragraph_rotation,
    },
};

fn color(p: Paint) -> Color {
    match p {
        Paint::ByBlock => Color::ByBlock,
        Paint::ByLayer => Color::ByLayer,
        Paint::Index(n) => Color::Index(n),
        Paint::Rgb(r, g, b) => Color::True(Rgb(r, g, b)),
    }
}
fn paint(c: Color) -> Paint {
    match c {
        Color::ByBlock => Paint::ByBlock,
        Color::ByLayer => Paint::ByLayer,
        Color::Index(n) => Paint::Index(n),
        Color::True(Rgb(r, g, b)) => Paint::Rgb(r, g, b),
    }
}

fn single_line(t: Label) -> Text {
    let [x, y, z] = t.insert;
    Text {
        insert: Vec3::new(x, y, z),
        align_pt: None,
        height: t.height,
        rotation: t.rotation,
        value: t.value,
        width_factor: t.width_factor,
        oblique: t.oblique,
        backwards: t.backwards,
        upside_down: t.upside_down,
        style: t.style,
        halign: HAlign::Left,
        valign: VAlign::Baseline,
    }
}

fn attrib(a: Attribute) -> Attrib {
    Attrib {
        tag: a.tag,
        prompt: a.prompt,
        text: single_line(a.text),
        constant: a.constant,
        invisible: a.invisible,
        props: Default::default(),
        multiline: None,
        modes: AttribModes { verify: a.verify, preset: a.preset, lock_position: a.locked, hidden: false, field_length: 0 },
    }
}

mod dimension;
mod hatch;
mod settings;
mod sheets;
fn fit_curve(points: &[[f64; 2]], parameter: u8) -> Option<cadcraft_geom::Spline> {
    use cadcraft_geom::{FitOptions, KnotParam, Spline};
    if !(3..=1024).contains(&points.len()) || points.first() == points.last() || points.windows(2).any(|p| p[0] == p[1]) {
        return None;
    }
    let knots = match parameter {
        0 => KnotParam::Chord,
        1 => KnotParam::SqrtChord,
        2 => KnotParam::Uniform,
        _ => return None,
    };
    let fit: Vec<_> = points.iter().map(|&[x, y]| Vec2::new(x, y)).collect();
    let s = Spline::fit_with(&fit, false, FitOptions { knots, ..Default::default() });
    (s.degree == 3
        && s.fit == fit
        && s.fit_opts.knots == knots
        && s.is_valid()
        && s.control.iter().all(|p| p.is_finite())
        && s.knots.iter().all(|n| n.is_finite()))
    .then_some(s)
}
pub(super) fn supported(model: &Model) -> bool {
    model.objects.iter().chain(model.sheets.iter().flat_map(|s| &s.objects)).chain(model.blocks.iter().flat_map(|b| &b.objects)).all(|o| {
        match &o.geometry {
            Geometry::Hatch(f) => hatch::supported(f),
            Geometry::Curve(Curve::Fit { points, parameter }) => fit_curve(points, *parameter).is_some(),
            _ => true,
        }
    })
}
// DWG stores an axis, not a turn count. Prefer the editor's positive
// angle only if it reproduces the exact axis and stable worker angle.
fn editor_rotation(angle: f64) -> f64 {
    let positive = angle.rem_euclid(std::f64::consts::TAU);
    if angle < 0. && positive.sin() == angle.sin() && positive.cos() == angle.cos() && paragraph_rotation(positive) == Some(angle) {
        positive
    } else {
        angle
    }
}
fn kind(g: Geometry, id: &mut u32) -> Option<EntityKind> {
    let xyz = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    Some(match g {
        Geometry::Window(w) => EntityKind::Viewport(sheets::editor(w, id)?),
        Geometry::Curve(Curve::Ellipse { center, major, ratio, start, end }) => {
            EntityKind::Ellipse(cadcraft_doc::Ellipse { center: xyz(center), major: xyz(major), ratio, start, end })
        }
        Geometry::Curve(Curve::Face { corners, hidden }) => {
            EntityKind::Face3d(cadcraft_doc::Face3d { corners: corners.map(xyz), hidden_edges: hidden })
        }
        Geometry::Curve(Curve::Mesh { vertices, faces }) => EntityKind::PolyfaceMesh(cadcraft_doc::PolyfaceMesh {
            vertices: vertices.into_iter().map(xyz).collect(),
            faces: faces.into_iter().map(|f| f.map(i32::from)).collect(),
        }),
        Geometry::Curve(Curve::Path { points, closed }) => {
            EntityKind::Polyline3d(cadcraft_doc::Polyline3d { points: points.into_iter().map(xyz).collect(), closed })
        }
        Geometry::Curve(Curve::Fit { points, parameter }) => EntityKind::Spline(fit_curve(&points, parameter)?),
        Geometry::Curve(Curve::Spline { degree, control, knots, weights, closed }) => EntityKind::Spline(cadcraft_geom::Spline {
            degree: usize::from(degree),
            control: control.into_iter().map(|[x, y]| Vec2::new(x, y)).collect(),
            knots,
            weights,
            closed,
            ..Default::default()
        }),
        Geometry::Dimension(a) => EntityKind::Dimension(dimension::editor(a)),
        Geometry::Hatch(f) => EntityKind::Hatch(hatch::editor(f)?),
        Geometry::Primitive(Shape::Line(a, b)) => EntityKind::Line(Line { a: xyz(a), b: xyz(b) }),
        Geometry::Primitive(Shape::Circle(c, radius)) => EntityKind::Circle(Circle { center: xyz(c), radius }),
        Geometry::Primitive(Shape::Arc(c, radius, start, end)) => EntityKind::Arc(Arc { center: xyz(c), radius, start, end }),
        Geometry::Primitive(Shape::Point(p)) => EntityKind::Point(Point { p: xyz(p), angle: 0. }),
        Geometry::Insert(r) => EntityKind::Insert(Insert {
            block: r.name,
            cols: u32::from(r.grid[0]),
            rows: u32::from(r.grid[1]),
            col_spacing: r.spacing[0],
            row_spacing: r.spacing[1],
            insert: xyz(r.insert),
            scale: xyz(r.scale),
            rotation: r.rotation,
            attribs: r.attributes.into_iter().map(attrib).collect(),
            ..Default::default()
        }),
        Geometry::AttDef(a) => EntityKind::AttDef(attrib(a)),
        Geometry::Text(t) => EntityKind::Text(single_line(t)),
        Geometry::MText(t) => EntityKind::MText(MText {
            insert: xyz(t.insert),
            height: t.height,
            rotation: editor_rotation(t.rotation),
            width: t.width,
            attach: t.attach,
            style: t.style,
            contents: t.contents,
            line_spacing: t.spacing,
            line_spacing_exact: t.exact,
            columns: None,
            background: None,
        }),
        Geometry::Polyline { vertices, closed, width, elevation, plinegen } => EntityKind::LwPolyline(LwPolyline {
            vertices: vertices
                .into_iter()
                .map(|[x, y, bulge, start_width, end_width]| PolyVertex { p: Vec2::new(x, y), bulge, start_width, end_width })
                .collect(),
            closed,
            const_width: width,
            elevation,
            plinegen,
        }),
    })
}

// The template has historically used the native `txt` identifier for the
// built-in stroke font. Resolve it only on Standard, not on imported styles.
fn editor_style(style: Style) -> TextStyle {
    TextStyle {
        font: if style.name == "Standard" && style.font == "txt" { TextStyle::default().font } else { style.font },
        name: style.name,
        big_font: style.big_font,
        height: style.height,
        last_height: TextStyle::default().last_height,
        width_factor: style.width,
        oblique: style.oblique,
        backwards: style.backwards,
        upside_down: style.upside_down,
        vertical: style.vertical,
        annotative: false,
    }
}

fn styles(d: &Drawing, base: &mut Drawing) -> Option<(Vec<Style>, usize)> {
    if d.text_styles.len() > MAX_STYLES {
        return None;
    }
    let active = d.header.get("TEXTSTYLE")?.as_str()?;
    let current = d.text_styles.iter().position(|t| t.name == active)?;
    let mut styles = Vec::new();
    base.text_styles.clear();
    for t in &d.text_styles {
        if t.name.len() > MAX_NAME || t.font.len() > MAX_FONT || t.big_font.len() > MAX_FONT || t.annotative {
            return None;
        }
        let font = if t.name == "Standard" && t.font == TextStyle::default().font { "txt".into() } else { t.font.clone() };
        let style = Style {
            name: t.name.clone(),
            font,
            big_font: t.big_font.clone(),
            height: t.height,
            width: t.width_factor,
            oblique: t.oblique,
            backwards: t.backwards,
            upside_down: t.upside_down,
            vertical: t.vertical,
        };
        if !style.valid() {
            return None;
        }
        base.text_styles.push(editor_style(style.clone()));
        styles.push(style);
    }
    base.header.set_str("TEXTSTYLE", active);
    Some((styles, current))
}

fn weight(value: Lineweight) -> Option<i16> {
    Some(match value {
        Lineweight::Default => -3,
        Lineweight::ByBlock => -2,
        Lineweight::ByLayer => -1,
        Lineweight::Mm100(v) => i16::try_from(v).ok()?,
    })
}

fn editor_weight(value: i16) -> Result<Lineweight> {
    match value {
        -3 => Ok(Lineweight::Default),
        -2 => Ok(Lineweight::ByBlock),
        -1 => Ok(Lineweight::ByLayer),
        _ => u16::try_from(value)
            .ok()
            .filter(|v| Lineweight::STANDARD.contains(v))
            .map(Lineweight::Mm100)
            .ok_or_else(|| IoError::Format("DWG: invalid lineweight".into())),
    }
}

fn editor_pattern(p: &Pattern) -> Option<Linetype> {
    let mut t = Linetype::simple(&p.name, &p.description, &p.dashes);
    for label in &p.labels {
        let e = t.pattern.get_mut(label.index)?;
        e.text = Some(label.text.clone());
        e.style = Some(label.style.clone());
        e.scale = label.scale;
        e.rotation = label.rotation;
        e.absolute = label.absolute;
        e.offset = Vec2::new(label.offset[0], label.offset[1]);
    }
    Some(t)
}
fn patterns(d: &Drawing, base: &mut Drawing, database: bool) -> Option<(Vec<Pattern>, String)> {
    let builtin = base.linetypes.len();
    if d.linetypes.len() > builtin + MAX_PATTERNS {
        return None;
    }
    let mut list = Vec::new();
    for t in d.linetypes.iter().skip(builtin) {
        if t.name.len() > MAX_NAME || t.description.len() > MAX_CAPTION || t.pattern.len() > MAX_DASHES {
            return None;
        }
        let dashes: Vec<_> = t.pattern.iter().map(|e| e.length).collect();
        let mut labels = Vec::new();
        for (index, e) in t.pattern.iter().enumerate() {
            let Some(text) = &e.text else { continue };
            let style = e.style.as_ref()?;
            if !database || text.len() > MAX_CAPTION || style.len() > MAX_NAME {
                return None;
            }
            labels.push(EmbeddedText {
                index,
                text: text.clone(),
                style: style.clone(),
                scale: e.scale,
                rotation: e.rotation,
                absolute: e.absolute,
                offset: [e.offset.x, e.offset.y],
            });
        }
        let p = Pattern { name: t.name.clone(), description: t.description.clone(), dashes, labels };
        base.linetypes.push(editor_pattern(&p)?);
        list.push(p);
    }
    let active = d.header.get("CELTYPE")?.as_str()?;
    if active.len() > MAX_NAME {
        return None;
    }
    base.header.set_str("CELTYPE", active);
    Some((list, active.into()))
}

fn template(metric: bool) -> Drawing {
    if metric { Drawing::new_metric() } else { Drawing::new_imperial() }
}

pub(super) fn drawing(model: Model, control: &ReadControl) -> Result<Drawing> {
    // A dictionary-free source uses Standard even with metric hatch units.
    let mut d = template(model.metric && model.profile.standard());
    d.header.set_i64("MEASUREMENT", i64::from(model.metric));
    let invalid = || IoError::Format("DWG: invalid native layer reference".into());
    dimension::restore(&mut d, &model.dim_formats, model.current_dim).ok_or_else(|| IoError::Format("DWG: invalid dimension style".into()))?;
    settings::restore(&mut d, &model.settings).ok_or_else(|| IoError::Format("DWG: missing active dimension style".into()))?;
    d.layers.clear();
    d.header.set_f64("LTSCALE", model.ltscale);
    d.header.set_f64("TEXTSIZE", model.textsize);
    for p in model.patterns {
        d.linetypes.push(editor_pattern(&p).ok_or_else(|| IoError::Format("DWG: invalid embedded text segment".into()))?);
    }
    d.header.set_str("CELTYPE", &model.celtype);
    d.text_styles.clear();
    for style in model.styles {
        d.text_styles.push(editor_style(style));
    }
    let active = d.text_styles.get(model.current_style).ok_or_else(|| IoError::Format("DWG: invalid native text style".into()))?;
    d.header.set_str("TEXTSTYLE", &active.name);
    for (name, c, state) in model.layers {
        d.layers.push(Layer {
            name,
            color: color(c),
            description: state.description,
            linetype: state.linetype,
            lineweight: editor_weight(state.weight)?,
            transparency: state.transparency,
            plot: state.plot,
            on: state.on,
            frozen: state.frozen,
            locked: state.locked,
            vp_freeze_new: state.vp_freeze_new,
            ..Default::default()
        });
    }
    d.header.set_str("CLAYER", &d.layers.get(model.current).ok_or_else(invalid)?.name);
    let total = model.objects.len()
        + model.sheets.iter().map(|s| s.objects.len()).sum::<usize>()
        + model.blocks.iter().map(|b| b.objects.len()).sum::<usize>();
    let mut index = 0_usize;
    let mut id = 1;
    let mut restore = |objects: Vec<Object>| -> Result<EntityStore> {
        let mut store = EntityStore::new();
        for obj in objects {
            if index.is_multiple_of(256) {
                if control.cancelled() {
                    return Err(IoError::Cancelled);
                }
                control.report(ReadStage::ReadingRecords, index as u64, total as u64);
            }
            let layer = d.layers.get(obj.layer).ok_or_else(invalid)?.name.clone();
            let handle = Handle(obj.handle);
            let transparency = match obj.alpha {
                Alpha::ByLayer => Transparency::ByLayer,
                Alpha::ByBlock => Transparency::ByBlock,
                Alpha::Percent(p) => Transparency::Percent(p),
            };
            let common = Common {
                layer,
                color: color(obj.color),
                linetype: obj.linetype,
                ltscale: obj.scale,
                lineweight: editor_weight(obj.weight)?,
                transparency,
                visible: obj.visible,
                ..Default::default()
            };
            d.bump_handseed(handle);
            store.push(Entity {
                handle,
                common,
                kind: kind(obj.geometry, &mut id).ok_or_else(|| IoError::Format("DWG: unsupported native geometry".into()))?,
            });
            index += 1;
        }
        Ok(store)
    };
    let entities = restore(model.objects)?;
    let mut blocks = Vec::new();
    for b in model.blocks {
        let [x, y, z] = b.base;
        let definition = Block {
            anonymous: craft_dwg::direct::anonymous_name(&b.name),
            base: Vec3::new(x, y, z),
            description: b.description,
            units: b.units,
            explodable: b.explodable,
            scale_uniformly: b.uniform,
            entities: restore(b.objects)?,
            ..Block::new(&b.name)
        };
        blocks.push((b.name, std::sync::Arc::new(definition)));
    }
    let mut layouts = Vec::new();
    for (i, s) in model.sheets.into_iter().enumerate() {
        layouts.push(
            sheets::layout(&s.name, i, s.flags, s.plot.as_ref(), restore(s.objects)?).ok_or_else(|| IoError::Format("DWG: invalid layout".into()))?,
        );
    }
    d.layouts = layouts.into();
    d.model = entities;
    d.blocks.extend(blocks);
    control.stage(ReadStage::Finishing);
    if control.cancelled() { Err(IoError::Cancelled) } else { Ok(d) }
}

/// Compare the complete document with the reconstructible template. New fields,
/// foreign records, overrides, layouts and unsupported common data opt out by
/// default, even if *every* entity happens to be a line.
pub(super) fn model(d: &Drawing) -> Option<Model> {
    project_model(d, false)
}

pub(super) fn revise(d: &Drawing, version: crate::Version) -> Result<Vec<u8>> {
    let edited =
        project_model(d, true).ok_or_else(|| IoError::Format("DWG: cannot safely write these edits to the original native drawing".into()))?;
    craft_dwg::direct::revise(&d.foreign.dwg_source, version.code(), &edited).map_err(crate::dwg_error)
}

fn project_model(d: &Drawing, sourced: bool) -> Option<Model> {
    if d.blocks.len() > MAX_BLOCKS
        || d.model.len() > MAX_ITEMS
        || d.layers.len() > MAX_LAYERS
        || d.foreign.version.is_some()
        || (!sourced && (!d.foreign.dwg_records.is_empty() || !d.foreign.dwg_source.is_empty()))
    {
        return None;
    }
    let profile = if sourced {
        match Profile::from_marker(&d.foreign.dwg_records)? {
            // Legacy single-sheet sources predate the separate markers. The
            // worker still checks the original profile before allowing edits.
            Profile::Standard if d.layouts.len() == 1 => Profile::Plain,
            p => p,
        }
    } else {
        Profile::Standard
    };
    let metric = d.header.i64("MEASUREMENT", 0) == 1;
    let mut base = template(metric && profile.standard());
    base.header.set_i64("MEASUREMENT", i64::from(metric));
    if sourced {
        let origin = &d.foreign.dwg_source;
        let code = std::str::from_utf8(origin.get(..6)?).ok()?;
        let f = std::sync::Arc::make_mut(&mut base.foreign);
        f.dwg_source = origin.clone();
        f.dwg_records = d.foreign.dwg_records.clone();
        base.header.set_str("ACADVER", code);
        base.read_notes.clone_from(&d.read_notes);
    }
    let ltscale = d.header.get("LTSCALE")?.as_f64()?;
    let textsize = d.header.get("TEXTSIZE")?.as_f64()?;
    base.header.set_f64("LTSCALE", ltscale);
    base.header.set_f64("TEXTSIZE", textsize);
    let (dim_formats, current_dim) = dimension::formats(d, &mut base)?;
    let settings = settings::project(d, &mut base)?;
    let (styles, current_style) = styles(d, &mut base)?;
    let (patterns, celtype) = patterns(d, &mut base, profile.database())?;
    let active = d.header.get("CLAYER")?.as_str()?;
    let current = d.layers.iter().position(|l| l.name == active)?;
    base.layers.clear();
    let mut layers = Vec::new();
    for l in &d.layers {
        if l.name.len() > MAX_NAME || l.linetype.len() > MAX_NAME || l.description.len() > MAX_DESCRIPTION {
            return None;
        }
        let state = LayerState {
            description: l.description.clone(),
            linetype: l.linetype.clone(),
            weight: weight(l.lineweight)?,
            transparency: l.transparency,
            plot: l.plot,
            on: l.on,
            frozen: l.frozen,
            locked: l.locked,
            vp_freeze_new: l.vp_freeze_new,
        };
        base.layers.push(Layer {
            description: l.description.clone(),
            name: l.name.clone(),
            color: l.color,
            linetype: l.linetype.clone(),
            lineweight: l.lineweight,
            transparency: l.transparency,
            plot: l.plot,
            on: l.on,
            frozen: l.frozen,
            locked: l.locked,
            vp_freeze_new: l.vp_freeze_new,
            ..Default::default()
        });
        layers.push((l.name.clone(), paint(l.color), state));
    }
    base.header.set_str("CLAYER", active);
    let mut remaining = MAX_ITEMS;
    let mut text = TextBudget::default();
    let mut blocks = Vec::new();
    for (name, b) in d.blocks.iter() {
        if name.len() > MAX_NAME
            || b.name != *name
            || b.description.len() > MAX_DESCRIPTION
            || b.anonymous != craft_dwg::direct::anonymous_name(name)
            || b.xref_path.is_some()
            || (!profile.database()
                && (name.starts_with("*U") || b.entities.iter().any(|e| matches!(&e.kind,EntityKind::Insert(r) if r.cols!=1 || r.rows!=1))))
        {
            return None;
        }
        let objects = project_space(d, &b.entities, &mut remaining, &mut text)?;
        blocks.push(Definition {
            name: name.clone(),
            base: [b.base.x, b.base.y, b.base.z],
            description: b.description.clone(),
            units: b.units,
            explodable: b.explodable,
            uniform: b.scale_uniformly,
            objects,
        });
        let expected = Block {
            anonymous: b.anonymous,
            base: b.base,
            entities: b.entities.clone(),
            description: b.description.clone(),
            units: b.units,
            explodable: b.explodable,
            scale_uniformly: b.scale_uniformly,
            ..Block::new(name)
        };
        base.blocks.insert(name.clone(), std::sync::Arc::new(expected));
    }
    let sheets = sheets::project(d, profile, &mut base, &mut remaining, &mut text)?;
    base.model = d.model.clone();
    base.handseed = d.handseed;
    base.passed_over.clone_from(&d.passed_over);
    base.hidden_objects.clone_from(&d.hidden_objects);
    base.ucs_previous.clone_from(&d.ucs_previous);
    if &base != d {
        return None;
    }
    let objects = project_space(d, &d.model, &mut remaining, &mut text)?;
    let mut model = Model {
        profile,
        settings,
        sheets,
        dim_formats,
        current_dim,
        metric,
        patterns,
        celtype,
        ltscale,
        textsize,
        styles,
        current_style,
        layers,
        current,
        blocks,
        objects,
    };
    if !profile.database() {
        model.number_displays()?;
    }
    (model.valid_styles() && model.valid_lines() && model.valid_dimensions() && model.valid_sheets()).then_some(model)
}

fn project_space(d: &Drawing, store: &EntityStore, remaining: &mut usize, text: &mut TextBudget) -> Option<Vec<Object>> {
    *remaining = remaining.checked_sub(store.len())?;
    let mut objects = Vec::new();
    for e in store.iter() {
        let layer = d.layers.iter().position(|l| l.name == e.common.layer)?;
        let c = &e.common;
        if c.linetype.len() > MAX_NAME
            || *c
                != (Common {
                    layer: c.layer.clone(),
                    color: c.color,
                    linetype: c.linetype.clone(),
                    ltscale: c.ltscale,
                    lineweight: c.lineweight,
                    transparency: c.transparency,
                    visible: c.visible,
                    ..Default::default()
                })
        {
            return None;
        }
        let geometry = project(e, remaining, text)?;
        let alpha = match c.transparency {
            Transparency::ByLayer => Alpha::ByLayer,
            Transparency::ByBlock => Alpha::ByBlock,
            Transparency::Percent(p) => Alpha::Percent(p),
        };
        objects.push(Object {
            linetype: c.linetype.clone(),
            scale: c.ltscale,
            weight: weight(c.lineweight)?,
            alpha,
            visible: c.visible,
            handle: e.handle.0,
            layer,
            color: paint(c.color),
            geometry,
        });
    }
    Some(objects)
}

// Only clone values after checking their shared per-document budget.
fn label(t: &Text) -> Option<Label> {
    // Justified text needs a font-dependent baseline, not just its alignment point.
    if t.style.len() > MAX_NAME || t.align_pt.is_some() || t.halign != HAlign::Left || t.valign != VAlign::Baseline {
        return None;
    }
    Some(Label {
        style: t.style.clone(),
        insert: [t.insert.x, t.insert.y, t.insert.z],
        height: t.height,
        rotation: t.rotation,
        value: t.value.clone(),
        width_factor: t.width_factor,
        oblique: t.oblique,
        backwards: t.backwards,
        upside_down: t.upside_down,
    })
}

fn attribute(a: &Attrib, budget: &mut TextBudget) -> Option<Attribute> {
    if !a.props.is_empty() || a.multiline.is_some() || a.modes.hidden {
        return None;
    }
    budget.attribute(&a.tag, &a.prompt, &a.text.value)?;
    Some(Attribute {
        tag: a.tag.clone(),
        prompt: a.prompt.clone(),
        text: label(&a.text)?,
        invisible: a.invisible,
        constant: a.constant,
        verify: a.modes.verify,
        preset: a.modes.preset,
        locked: a.modes.lock_position,
    })
}

fn project(e: &Entity, remaining: &mut usize, text: &mut TextBudget) -> Option<Geometry> {
    let xyz = |p: Vec3| [p.x, p.y, p.z];
    Some(match &e.kind {
        EntityKind::Viewport(v) => Geometry::Window(sheets::window(v, remaining)?),
        EntityKind::Ellipse(a) => {
            Geometry::Curve(Curve::Ellipse { center: xyz(a.center), major: xyz(a.major), ratio: a.ratio, start: a.start, end: a.end })
        }
        EntityKind::Face3d(f) => Geometry::Curve(Curve::Face { corners: f.corners.map(xyz), hidden: f.hidden_edges }),
        EntityKind::PolyfaceMesh(m) => {
            *remaining = remaining.checked_sub(m.vertices.len())?.checked_sub(m.faces.len())?.checked_sub(1)?;
            let mut faces = Vec::new();
            for &[a, b, c, d] in &m.faces {
                faces.push([a.try_into().ok()?, b.try_into().ok()?, c.try_into().ok()?, d.try_into().ok()?]);
            }
            Geometry::Curve(Curve::Mesh { vertices: m.vertices.iter().copied().map(xyz).collect(), faces })
        }
        EntityKind::Polyline3d(p) => {
            *remaining = remaining.checked_sub(p.points.len())?.checked_sub(1)?;
            Geometry::Curve(Curve::Path { points: p.points.iter().copied().map(xyz).collect(), closed: p.closed })
        }
        EntityKind::Spline(s) if !s.fit.is_empty() => {
            *remaining = remaining.checked_sub(s.fit.len().checked_mul(3)?.checked_add(8)?)?;
            if s.fit.len() > 1024 {
                return None;
            }
            let points: Vec<_> = s.fit.iter().map(|p| [p.x, p.y]).collect();
            let parameter = s.fit_opts.knots.code().try_into().ok()?;
            if &fit_curve(&points, parameter)? != s {
                return None;
            }
            Geometry::Curve(Curve::Fit { points, parameter })
        }
        EntityKind::Spline(s) => {
            *remaining = remaining.checked_sub(s.control.len())?.checked_sub(s.knots.len())?.checked_sub(s.weights.len())?;
            if !s.fit.is_empty() || s.fit_opts != Default::default() || !s.is_valid() {
                return None;
            }
            Geometry::Curve(Curve::Spline {
                degree: s.degree.try_into().ok()?,
                control: s.control.iter().map(|p| [p.x, p.y]).collect(),
                knots: s.knots.clone(),
                weights: s.weights.clone(),
                closed: s.closed,
            })
        }
        EntityKind::Dimension(d) => Geometry::Dimension(dimension::project(d, text)?),
        EntityKind::Hatch(h) => Geometry::Hatch(hatch::project(h, remaining)?),
        EntityKind::Insert(i) => {
            let Insert { block, insert, scale, rotation, attribs, cols, rows, col_spacing, row_spacing, clip } = i;
            if block.len() > MAX_NAME
                || attribs.len() > MAX_ATTRIBUTES
                || *cols == 0
                || *rows == 0
                || cols.checked_mul(*rows)? > 4096
                || (*cols == 1 && *col_spacing != 0.)
                || (*rows == 1 && *row_spacing != 0.)
                || ((*cols > 1 || *rows > 1) && !attribs.is_empty())
                || clip.is_some()
            {
                return None;
            }
            *remaining = remaining.checked_sub(attribs.len())?;
            let attributes = attribs.iter().map(|a| attribute(a, text)).collect::<Option<_>>()?;
            Geometry::Insert(Reference {
                grid: [(*cols).try_into().ok()?, (*rows).try_into().ok()?],
                spacing: [*col_spacing, *row_spacing],
                name: block.clone(),
                insert: xyz(*insert),
                scale: xyz(*scale),
                rotation: *rotation,
                attributes,
            })
        }
        EntityKind::AttDef(a) => Geometry::AttDef(attribute(a, text)?),
        EntityKind::Text(t) => {
            text.take(&t.value, false)?;
            Geometry::Text(label(t)?)
        }
        EntityKind::MText(t) => {
            if t.style.len() > MAX_NAME || t.background.is_some() || t.columns.is_some() {
                return None;
            }
            text.take(&t.contents, true)?;
            Geometry::MText(Paragraph {
                style: t.style.clone(),
                insert: xyz(t.insert),
                height: t.height,
                rotation: paragraph_rotation(t.rotation)?,
                contents: t.contents.clone(),
                width: t.width,
                attach: t.attach,
                spacing: t.line_spacing,
                exact: t.line_spacing_exact,
            })
        }
        EntityKind::LwPolyline(p) => {
            *remaining = remaining.checked_sub(p.vertices.len())?;
            Geometry::Polyline {
                vertices: p.vertices.iter().map(|v| [v.p.x, v.p.y, v.bulge, v.start_width, v.end_width]).collect(),
                closed: p.closed,
                width: p.const_width,
                elevation: p.elevation,
                plinegen: p.plinegen,
            }
        }
        _ => Geometry::Primitive(super::shape(e)?),
    })
}

#[cfg(test)]
mod tests;
