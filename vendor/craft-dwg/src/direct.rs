//! A typed, bounded model-space database, independent of both DXF group codes
//! and the codec's in-process document types. Source-backed reads do not grant CREATE privileges.
use crate::{
    Conversion, Fallback, Limits,
    delta::{self, Shape},
};
use acadrust::entities::{EntityType, LwPolyline, LwVertex};
use acadrust::objects::ObjectType;
use acadrust::tables::{DimStyle, Layer};
use acadrust::types::{Color, Vector2};
use acadrust::{CadDocument, DwgReader, DwgWriter, DxfVersion, Handle};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, io::Cursor, panic::AssertUnwindSafe};

mod attributes;
mod blocks;
mod curves;
mod database;
mod links;
pub use curves::Curve;
pub mod desktop;
mod dimension;
pub use dimension::{Annotation, DimFormat, MAX_DIM_STYLES, Measure};
mod hatch;
pub use hatch::{Family, Fill, PatternKind, Shade};
mod lines;
mod settings;
pub use settings::{Profile, Settings};
mod sheets;
pub use sheets::{MAX_SHEETS, Plot, Sheet, Window};
mod source;
mod styles;
mod text;
pub use attributes::{Attribute, MAX_ATTRIBUTES};
pub use blocks::{Definition, MAX_BLOCKS, MAX_DESCRIPTION, Reference, anonymous_name, display_name};
pub use lines::{Alpha, EmbeddedText, MAX_CAPTION, MAX_DASHES, MAX_PATTERNS, Pattern};
pub(super) use source::update;
pub use source::{SOURCE, UNVERIFIED, revise};
pub use styles::{MAX_FONT, MAX_STYLES, Style};
pub use text::{Label, Paragraph, TextBudget, paragraph_rotation};

// A protocol discriminator, never a record in the file or a DXF tag.
const MODEL: &[u8] = b"model-v10";
const INVALID: &str = "DWG: invalid native model";
const MISMATCH: &str = "DWG: native model did not survive write verification";
pub const MAX_ITEMS: usize = 50_000;
pub const MAX_LAYERS: usize = 64;
pub const MAX_NAME: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Paint {
    ByLayer,
    ByBlock,
    Index(u8),
    Rgb(u8, u8, u8),
}

impl Paint {
    fn read(c: Color) -> Option<Self> {
        Some(match c {
            Color::ByLayer => Self::ByLayer,
            Color::ByBlock => Self::ByBlock,
            Color::Index(n) => Self::Index(n),
            Color::Rgb { r, g, b } => Self::Rgb(r, g, b),
            Color::None => return None,
        })
    }
    fn native(self) -> Color {
        match self {
            Self::ByLayer => Color::ByLayer,
            Self::ByBlock => Color::ByBlock,
            Self::Index(n) => Color::Index(n),
            Self::Rgb(r, g, b) => Color::Rgb { r, g, b },
        }
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum Geometry {
    Window(Window),
    Curve(Curve),
    Dimension(Annotation),
    Hatch(Fill),
    Primitive(Shape),
    Insert(Reference),
    AttDef(Attribute),
    Text(Label),
    MText(Paragraph),
    Polyline { vertices: Vec<[f64; 5]>, closed: bool, width: f64, elevation: f64, plinegen: bool },
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub handle: u64,
    pub layer: usize,
    pub color: Paint,
    pub linetype: String,
    pub scale: f64,
    pub weight: i16,
    pub alpha: Alpha,
    pub visible: bool,
    pub geometry: Geometry,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerState {
    pub description: String,
    pub linetype: String,
    pub weight: i16,
    pub transparency: u8,
    pub plot: bool,
    pub on: bool,
    pub frozen: bool,
    pub locked: bool,
    pub vp_freeze_new: bool,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub profile: Profile,
    pub settings: Settings,
    pub sheets: Vec<Sheet>,
    pub dim_formats: Vec<DimFormat>,
    pub current_dim: usize,
    pub ltscale: f64,
    pub patterns: Vec<Pattern>,
    pub celtype: String,
    pub textsize: f64,
    pub styles: Vec<Style>,
    pub current_style: usize,
    pub metric: bool,
    pub layers: Vec<(String, Paint, LayerState)>,
    pub current: usize,
    pub blocks: Vec<Definition>,
    pub objects: Vec<Object>,
}

pub enum Opened {
    Native(Model),
    /// A complete decoded projection, not permission to discard the original.
    Source {
        model: Model,
        exact: bool,
    },
    Compatibility(Conversion),
}

/// OPEN is distinct from DECODE: callers requesting DXF always receive DXF.
pub fn open(bytes: &[u8]) -> Result<Opened, String> {
    opened(bytes, crate::worker::ReadMode::Open)
}

fn opened(bytes: &[u8], mode: crate::worker::ReadMode) -> Result<Opened, String> {
    let c = crate::worker::open(bytes, Limits::DEFAULT, mode)?;
    if c.fallback.is_some() && (c.records == SOURCE || c.records == source::VIEW || c.records == MODEL) {
        return Err(INVALID.into());
    }
    if c.records == SOURCE || c.records == source::VIEW {
        if !c.notes.is_empty() || source::version(bytes).is_none() {
            return Err(INVALID.into());
        }
        return Ok(Opened::Source { model: parse(&c.bytes)?, exact: c.records == SOURCE });
    }
    if c.records != MODEL {
        return Ok(Opened::Compatibility(c));
    }
    if !bytes.starts_with(b"AC1032") || !c.notes.is_empty() {
        return Err(INVALID.into());
    }
    let model = parse(&c.bytes)?;
    if model.bare() || model.profile.database() {
        return Err(INVALID.into());
    }
    Ok(Opened::Native(model))
}

fn parse(frame: &[u8]) -> Result<Model, String> {
    if frame.len() > delta::MAX_DELTA {
        return Err(INVALID.into());
    }
    let model: Model = serde_json::from_slice(frame).map_err(|_| INVALID)?;
    if !model.valid() {
        return Err(INVALID.into());
    }
    Ok(model)
}

/// None means outside this profile, before starting the encoder. A failure
/// after selecting native output is never a request to retry through DXF.
pub fn write(model: &Model) -> Result<Option<Vec<u8>>, String> {
    if model.bare() || model.profile.database() || !model.valid() {
        return Ok(None);
    }
    let Ok(frame) = delta::frame(model) else { return Ok(None) };
    let bytes = crate::worker::create(&frame)?;
    if !crate::is_dwg(&bytes) || !bytes.starts_with(b"AC1032") || bytes.len() > delta::MAX_DELTA {
        return Err(MISMATCH.into());
    }
    Ok(Some(bytes))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME && name.trim() == name && !name.chars().any(|c| c.is_control() || "<>/\\\":;?*|,=`".contains(c))
}

impl Model {
    fn spaces(&self) -> impl Iterator<Item = (&str, &[Object])> {
        std::iter::once(("*Model_Space", self.objects.as_slice()))
            .chain(self.blocks.iter().map(|b| (b.name.as_str(), b.objects.as_slice())))
            .chain(sheets::spaces(&self.sheets))
    }

    fn valid(&self) -> bool {
        if ![self.ltscale, self.textsize].iter().all(|v| v.is_finite() && *v > 0.)
            || !self.valid_sheets()
            || !self.settings.valid()
            || self.layers.len() > MAX_LAYERS
            || self.current >= self.layers.len()
            || self.blocks.len() > MAX_BLOCKS
            || self.layers.first().is_none_or(|l| l.0 != "0")
            || (!self.bare() && !self.profile.database() && self.layers.get(1).is_none_or(|l| l.0 != "Defpoints"))
        {
            return false;
        }
        let mut names = HashSet::new();
        for (name, color, _) in &self.layers {
            if !valid_name(name) || !names.insert(name.to_uppercase()) || !matches!(color, Paint::Index(1..) | Paint::Rgb(..)) {
                return false;
            }
        }
        let mut seen = HashSet::new();
        let mut text = TextBudget::default();
        let Some(mut remaining) = self.spaces().try_fold(MAX_ITEMS, |left, (_, objects)| left.checked_sub(objects.len())) else {
            return false;
        };
        self.spaces().flat_map(|(_, objects)| objects).all(|o| {
            ((if self.bare() || self.profile.database() { 1 } else { 0x100 })..=0xffff_ffff).contains(&o.handle)
                && seen.insert(o.handle)
                && o.layer < self.layers.len()
                && o.color != Paint::Index(0)
                && match &o.geometry {
                    Geometry::Window(w) => {
                        let Some(n) = remaining.checked_sub(w.frozen.len()) else {
                            return false;
                        };
                        remaining = n;
                        w.valid()
                    }
                    Geometry::Curve(c) => c.valid(&mut remaining),
                    Geometry::Dimension(a) => a.valid(&mut text),
                    Geometry::Hatch(h) => h.valid(&mut remaining),
                    Geometry::Insert(r) => r.valid(&mut remaining, &mut text),
                    Geometry::AttDef(a) => a.valid(&mut text),
                    Geometry::Text(t) => t.valid(&mut text),
                    Geometry::MText(t) => t.valid(&mut text),
                    Geometry::Primitive(s) => crate::merge::entity(*s).is_ok(),
                    Geometry::Polyline { vertices, width, elevation, .. } => {
                        if !(2..=remaining).contains(&vertices.len()) {
                            return false;
                        }
                        remaining -= vertices.len();
                        width.is_finite()
                            && *width >= 0.
                            && elevation.is_finite()
                            && vertices.iter().all(|v| v.iter().all(|n| n.is_finite()) && v[3] >= 0. && v[4] >= 0.)
                    }
                }
        }) && self.valid_links()
            && self.valid_styles()
            && self.valid_lines()
            && self.valid_dimensions()
            && blocks::valid(self)
            && attributes::valid(self)
    }
}

// Native equivalents of the editor's default PageSetup. Only the model plots
// drawing extents to fit; the two paper layouts plot their sheets at 1:1.
fn setup_layouts(doc: &mut CadDocument, metric: bool) {
    for object in doc.objects.values_mut() {
        let ObjectType::Layout(l) = object else { continue };
        let model = l.block_record == doc.header.model_space_block_handle;
        l.flags = 1;
        l.plot_type = if model { 1 } else { 5 };
        l.plot_scale_type = if model { 0 } else { 16 };
        l.plot_flags.model_type = model;
        l.plot_flags.use_standard_scale = true;
        l.plot_flags.print_lineweights = true;
        l.plot_flags.plot_plot_styles = true;
        l.plot_flags.draw_viewports_first = true;
        l.plot_printer_name = "none_device".into();
        l.paper_size = "ANSI_A_(8.50_x_11.00_Inches)".into();
        l.plot_paper_units = i16::from(metric);
        l.plot_rotation = 1;
        l.paper_width = 215.9;
        l.paper_height = 279.4;
        l.plot_margin_left = 6.35;
        l.plot_margin_bottom = 6.35;
        l.plot_margin_right = 6.35;
        l.plot_margin_top = 6.35;
    }
    crate::native::other_layout_owners(doc);
}

fn template_matches(doc: &CadDocument) -> bool {
    if doc.drawing_variable("DIMASSOC") != Some("2") || doc.drawing_variable("HIDETEXT") != Some("1") {
        return false;
    }
    let mut names = HashSet::new();
    for object in doc.objects.values() {
        let ObjectType::Layout(l) = object else { continue };
        let model = l.block_record == doc.header.model_space_block_handle;
        let plot = if model { (1, 0) } else { (5, 16) };
        if names.len() > MAX_SHEETS
            || !names.insert(l.name.as_str())
            || model != (l.name == "Model")
            || (model
                && ((l.plot_type, l.plot_scale_type) != plot || l.plot_paper_units != doc.header.measurement || !l.plot_flags.use_standard_scale))
        {
            return false;
        }
    }
    names.contains("Model") && (3..=MAX_SHEETS + 1).contains(&names.len())
}

fn template(metric: bool) -> Result<CadDocument, String> {
    let mut doc = CadDocument::new();
    doc.add_layout("Layout2").map_err(|_| INVALID)?;

    doc.header.dimension_associativity = 2;
    doc.header.hide_text = 1;
    crate::native::add_variable_dictionary(&mut doc);
    let h = &mut doc.header;
    h.insertion_units = if metric { 4 } else { 1 };
    h.measurement = i16::from(metric);
    h.text_height = if metric { 2.5 } else { 0.2 };
    h.model_space_limits_max = if metric { Vector2::new(420., 297.) } else { Vector2::new(12., 9.) };
    h.mirror_text = false;
    h.linear_unit_precision = 4;
    if metric {
        let mut style = DimStyle::new("ISO-25");
        style.handle = doc.allocate_handle();
        let h = &mut doc.header;
        style.dimtxsty_handle = h.current_text_style_handle;
        style.dimasz = 2.5;
        style.dimexo = 0.625;
        style.dimexe = 1.25;
        style.dimtxt = 2.5;
        style.dimgap = 0.625;
        style.dimdec = 2;
        style.dimtad = 1;
        style.dimtih = false;
        style.dimtoh = false;
        style.dimcen = 2.5;
        style.dimzin = 8;
        style.dimdli = 3.75;
        style.dimtofl = true;
        style.dimtolj = 0;
        h.current_dimstyle_handle = style.handle;
        h.current_dimstyle_name = style.name.clone();
        h.dim_arrow_size = style.dimasz;
        h.dim_ext_line_offset = style.dimexo;
        h.dim_ext_line_extension = style.dimexe;
        h.dim_text_height = style.dimtxt;
        h.dim_line_gap = style.dimgap;
        h.dim_decimal_places = style.dimdec;
        h.dim_text_above = style.dimtad;
        h.dim_text_inside_horizontal = style.dimtih;
        h.dim_text_outside_horizontal = style.dimtoh;
        h.dim_center_mark = style.dimcen;
        h.dim_zero_suppression = style.dimzin;
        h.dim_line_increment = style.dimdli;
        h.dim_force_line_inside = style.dimtofl;
        doc.dim_styles.add(style).map_err(|_| INVALID)?;
    }
    Ok(doc)
}

impl Object {
    // ATTRIB children inherit the definition's graphical properties, not
    // those of the owning INSERT. Layer 0 is resolved separately.
    fn apply_properties(&self, c: &mut acadrust::entities::EntityCommon) -> Option<()> {
        c.color = self.color.native();
        c.linetype.clone_from(&self.linetype);
        c.linetype_scale = self.scale;
        c.line_weight = acadrust::types::LineWeight::from_value(self.weight);
        c.transparency = self.alpha.native()?;
        c.invisible = !self.visible;
        Some(())
    }
}

fn encode(model: &Model, source: Option<&CadDocument>) -> Result<Vec<u8>, String> {
    if model.profile.database() {
        return Err(INVALID.into());
    }
    let mut doc = if model.bare() {
        if source.is_none() {
            return Err(INVALID.into());
        }
        CadDocument::new()
    } else {
        template(model.metric)?
    };
    doc.header.measurement = i16::from(model.metric);
    sheets::setup(&mut doc, model, source).ok_or(INVALID)?;
    if let Some(original) = source {
        doc.version = original.version;
        doc.summary_info.clone_from(&original.summary_info);
        doc.file_dependencies.clone_from(&original.file_dependencies);
    }
    doc.header.linetype_scale = model.ltscale;
    doc.header.text_height = model.textsize;
    for (i, (name, color, state)) in model.layers.iter().enumerate() {
        if i != 0 {
            let mut l = Layer::new(name);
            l.handle = doc.allocate_handle();
            doc.layers.add(l).map_err(|_| INVALID)?;
        }
        let l = doc.layers.get_mut(name).ok_or(INVALID)?;
        l.description.clone_from(&state.description);
        l.color = color.native();
        l.line_type.clone_from(&state.linetype);
        l.line_weight = acadrust::types::LineWeight::from_value(state.weight);
        l.transparency = Alpha::Percent(state.transparency).native().ok_or(INVALID)?;
        l.is_plottable = state.plot;
        l.flags.off = !state.on;
        l.flags.locked = state.locked;
        l.flags.frozen = state.frozen;
        l.flags.frozen_in_new_viewport = state.vp_freeze_new;
        if i == model.current {
            doc.header.current_layer_handle = l.handle;
            doc.header.current_layer_name.clone_from(name);
        }
    }
    if model.layers.iter().any(|(_, _, s)| !s.description.is_empty()) && doc.app_ids.get("AcAecLayerStandard").is_none() {
        let mut app = acadrust::tables::AppId::new("AcAecLayerStandard");
        app.handle = doc.allocate_handle();
        doc.app_ids.add(app).map_err(|_| INVALID)?;
    }
    lines::install(&mut doc, model).ok_or(INVALID)?;
    styles::install(&mut doc, model).ok_or(INVALID)?;
    dimension::install(&mut doc, model).ok_or(INVALID)?;
    // Active style defaults must not overwrite explicit drawing overrides.
    model.settings.install(&mut doc);
    // Reserve all definitions and their structural handles before placing
    // anything. References may target definitions later in name order.
    for b in model.control_order() {
        b.add(&mut doc)?;
    }
    if doc.next_handle() > 0x100 || model.spaces().flat_map(|(_, o)| o).any(|o| o.handle < doc.next_handle()) {
        return Err(INVALID.into());
    }
    for (name, objects) in model.spaces() {
        let owner = doc.block_records.get(name).ok_or(INVALID)?.handle;
        let mut id = 1i16;
        for obj in objects {
            let mut entity = match &obj.geometry {
                Geometry::Window(w) => {
                    id = id.checked_add(1).ok_or(INVALID)?;
                    w.native(id, &doc).ok_or(INVALID)?
                }
                Geometry::Curve(c) => c.native(),
                Geometry::Dimension(a) => a.native(),
                Geometry::Hatch(h) => h.native(),
                Geometry::Insert(r) => r.native(),
                Geometry::AttDef(a) => a.definition(),
                Geometry::Text(t) => t.native(),
                Geometry::MText(t) => t.native(),
                Geometry::Primitive(s) => crate::merge::entity(*s)?,
                Geometry::Polyline { vertices, closed, width, elevation, plinegen } => EntityType::LwPolyline(LwPolyline {
                    vertices: vertices
                        .iter()
                        .map(|&[x, y, bulge, start_width, end_width]| LwVertex { bulge, start_width, end_width, ..LwVertex::from_coords(x, y) })
                        .collect(),
                    is_closed: *closed,
                    constant_width: *width,
                    elevation: *elevation,
                    plinegen: *plinegen,
                    ..Default::default()
                }),
            };
            let c = entity.common_mut();
            c.owner_handle = owner;
            c.handle = Handle::new(obj.handle);
            c.layer.clone_from(&model.layers.get(obj.layer).ok_or(INVALID)?.0);
            obj.apply_properties(c).ok_or(INVALID)?;
            sheets::add(&mut doc, entity, owner).ok_or(INVALID)?;
        }
    }
    attributes::attach(&mut doc, model).ok_or(INVALID)?;
    links::attach(&mut doc, model).ok_or(INVALID)?;
    crate::native::other_layout_owners(&mut doc);
    DwgWriter::write_to_vec(&doc).map_err(|e| format!("DWG: native write failed: {e}"))
}

fn extract(doc: &CadDocument) -> Result<Model, Fallback> {
    extract_as(doc, false)
}
fn extract_as(doc: &CadDocument, database: bool) -> Result<Model, Fallback> {
    if !matches!(doc.version, DxfVersion::AC1032 | DxfVersion::AC1027 | DxfVersion::AC1024) {
        return Err(Fallback::Version);
    }
    if !(2..=MAX_BLOCKS + MAX_SHEETS + 1).contains(&doc.block_records.iter().take(MAX_BLOCKS + MAX_SHEETS + 2).count())
        || doc.layers.iter().take(MAX_LAYERS + 1).count() > MAX_LAYERS
    {
        return Err(Fallback::Budget);
    }
    if !matches!(doc.header.measurement, 0 | 1) {
        return Err(Fallback::Template);
    }
    let profile = settings::profile(doc, database).ok_or(Fallback::Template)?;
    let (dim_formats, current_dim) = dimension::read(doc, profile).ok_or(Fallback::DimStyles)?;
    let (patterns, celtype) = lines::read(doc, database).ok_or(Fallback::Linetypes)?;
    let (styles, current_style) = styles::read(doc, database).ok_or(Fallback::TextStyles)?;
    let block = doc.block_records.get("*Model_Space").ok_or(Fallback::ModelSpace)?;
    if block.handle != doc.header.model_space_block_handle {
        return Err(Fallback::ModelSpace);
    }
    if block.entity_handles.len() > MAX_ITEMS {
        return Err(Fallback::Budget);
    }
    let mut layers = Vec::new();
    let mut current = None;
    for l in doc.layers.iter() {
        if l.name.len() > MAX_NAME || l.line_type.len() > MAX_NAME || l.description.len() > MAX_DESCRIPTION {
            return Err(Fallback::Layers);
        }
        if l.handle == doc.header.current_layer_handle {
            current = Some(layers.len());
        }
        let Alpha::Percent(transparency) = Alpha::read(l.transparency).ok_or(Fallback::Layers)? else { return Err(Fallback::Layers) };
        let state = LayerState {
            description: l.description.clone(),
            linetype: l.line_type.clone(),
            weight: l.line_weight.value(),
            transparency,
            plot: l.is_plottable,
            on: !l.flags.off,
            frozen: l.flags.frozen,
            locked: l.flags.locked,
            vp_freeze_new: l.flags.frozen_in_new_viewport,
        };
        layers.push((l.name.clone(), Paint::read(l.color).ok_or(Fallback::Layers)?, state));
    }
    if database {
        let zero = layers.iter().position(|l| l.0 == "0").ok_or(Fallback::Layers)?;
        let active = current.ok_or(Fallback::Layers)?;
        layers.swap(0, zero);
        current = Some(if active == 0 {
            zero
        } else if active == zero {
            0
        } else {
            active
        });
    }
    let mut remaining = MAX_ITEMS;
    let mut text = TextBudget::default();
    let objects = read_space(doc, block, &layers, &mut remaining, &mut text).ok_or(Fallback::ModelSpace)?;
    let mut blocks = Vec::new();
    for record in doc.block_records.iter().filter(|b| !b.is_model_space() && !b.is_paper_space()) {
        let contents = read_space(doc, record, &layers, &mut remaining, &mut text).ok_or(Fallback::Blocks)?;
        blocks.push(Definition::read(record, contents).ok_or(Fallback::Blocks)?);
    }
    blocks.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let sheets = sheets::read(doc, profile, &layers, &mut remaining, &mut text).ok_or(Fallback::Layouts)?;
    let model = Model {
        profile,
        sheets,
        dim_formats,
        current_dim,
        settings: Settings::read(doc),
        metric: doc.header.measurement == 1,
        ltscale: doc.header.linetype_scale,
        patterns,
        celtype,
        textsize: doc.header.text_height,
        styles,
        current_style,
        layers,
        current: current.ok_or(Fallback::Layers)?,
        blocks,
        objects,
    };
    if !model.valid() {
        return Err(Fallback::Validation);
    }
    links::hatch_reactors(doc, &model).ok_or(Fallback::Links)?;
    blocks::links(doc, &model).ok_or(Fallback::Links)?;
    attributes::links(doc, &model).ok_or(Fallback::Links)?;
    if database {
        database::validate(doc, &model)?;
    }
    Ok(model)
}

fn read_space(
    doc: &CadDocument,
    block: &acadrust::tables::BlockRecord,
    layers: &[(String, Paint, LayerState)],
    remaining: &mut usize,
    text: &mut TextBudget,
) -> Option<Vec<Object>> {
    let mut id = 1i16;
    if block.entity_handles.len() > remaining.checked_add(1)? {
        return None;
    }
    let mut objects = Vec::new();
    for &h in &block.entity_handles {
        let e = doc.get_entity(h)?;
        let c = e.common();
        if c.handle != h || c.owner_handle != block.handle {
            return None;
        }
        if block.is_paper_space() && h.value() < 0x100 && block.entity_handles.first() == Some(&h) && matches!(e,EntityType::Viewport(v) if v.id==1) {
            continue;
        }
        *remaining = remaining.checked_sub(1)?;
        let geometry = match e {
            EntityType::Viewport(v) if block.is_paper_space() => {
                id = id.checked_add(1)?;
                Geometry::Window(Window::read(v, id, doc, remaining)?)
            }
            EntityType::Face3D(_) | EntityType::Ellipse(_) | EntityType::PolyfaceMesh(_) | EntityType::Polyline3D(_) | EntityType::Spline(_) => {
                Geometry::Curve(Curve::read(e, remaining)?)
            }
            EntityType::Dimension(d) => Geometry::Dimension(Annotation::read(d, doc, text)?),
            EntityType::Hatch(h) => Geometry::Hatch(Fill::read(h, remaining)?),
            EntityType::Insert(i) => Geometry::Insert(Reference::read(i, remaining, text)?),
            EntityType::AttributeDefinition(a) => Geometry::AttDef(Attribute::read_definition(a, text)?),
            EntityType::Text(t) => Geometry::Text(Label::read(t, text)?),
            EntityType::MText(t) => Geometry::MText(Paragraph::read(t, text)?),
            EntityType::LwPolyline(p) => {
                *remaining = remaining.checked_sub(p.vertices.len())?;
                Geometry::Polyline {
                    vertices: p.vertices.iter().map(|v| [v.location.x, v.location.y, v.bulge, v.start_width, v.end_width]).collect(),
                    closed: p.is_closed,
                    width: p.constant_width,
                    elevation: p.elevation,
                    plinegen: p.plinegen,
                }
            }
            _ => Geometry::Primitive(crate::merge::geometry(e)?),
        };
        if c.linetype.len() > MAX_NAME || c.linetype_handle.is_some_and(|handle| doc.line_types.get(&c.linetype).is_none_or(|t| t.handle != handle)) {
            return None;
        }
        objects.push(Object {
            linetype: if c.linetype.is_empty() { "ByLayer".into() } else { c.linetype.clone() },
            scale: c.linetype_scale,
            weight: c.line_weight.value(),
            alpha: Alpha::read(c.transparency)?,
            visible: !c.invisible,
            handle: h.value(),
            layer: layers.iter().position(|l| l.0 == c.layer)?,
            color: Paint::read(c.color)?,
            geometry,
        });
    }
    Some(objects)
}

// OPEN and REVISE must select the same profile from the source. Never
// trust a marker from a cached drawing to grant a different write strategy.
fn admission(doc: &CadDocument, source: &[u8]) -> Result<(Model, &'static [u8]), Fallback> {
    match extract(doc).and_then(|m| source::admit(doc, &m, source).map(|r| (m, r))) {
        Ok(result) => Ok(result),
        Err(reason @ (Fallback::Budget | Fallback::Version | Fallback::Records)) => Err(reason),
        Err(_) => {
            let m = extract_as(doc, true)?;
            let route = database::admit(doc, source)?;
            Ok((m, route))
        }
    }
}

// Source-backed views retain the original even when the entire decoded
// document matches. Only byte-identical standalone models may discard it.
pub(super) fn recognize(doc: &CadDocument, source: &[u8]) -> Result<Conversion, Fallback> {
    if source.len() > delta::MAX_DELTA {
        return Err(Fallback::Budget);
    }
    if source::version(source) != Some(doc.version) {
        return Err(Fallback::Version);
    }
    std::panic::catch_unwind(AssertUnwindSafe(|| {
        let (model, route) = admission(doc, source)?;
        let bytes = delta::frame(&model).map_err(|_| Fallback::Frame)?;
        Ok(Conversion { bytes, notes: Vec::new(), records: route.to_vec(), fallback: None })
    }))
    .map_err(|_| Fallback::Probe)?
}

pub(super) fn create(frame: &[u8]) -> Result<Vec<u8>, String> {
    let model = parse(frame)?;
    std::panic::catch_unwind(|| {
        let bytes = encode(&model, None)?;
        if bytes.len() > delta::MAX_DELTA {
            return Err(delta::LIMIT.into());
        }
        let saved = source::strict(&bytes)?;
        if saved.version != DxfVersion::AC1032 || extract(&saved).as_ref() != Ok(&model) {
            return Err(MISMATCH.into());
        }
        Ok(bytes)
    })
    .map_err(|_| MISMATCH)?
}
