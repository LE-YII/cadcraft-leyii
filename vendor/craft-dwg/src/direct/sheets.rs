//! Paper blocks are distinct owners. The overall viewport is structural;
//! only user viewports enter the editor and consume an editable handle.
use super::{CadDocument, EntityType, Geometry, Handle, HashSet, LayerState, Model, Object, ObjectType, Paint, Profile, TextBudget, valid_name};
use acadrust::{entities::Viewport, types::Vector3};
use serde::{Deserialize, Serialize};
pub const MAX_SHEETS: usize = 8;
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    pub flags: Option<i16>,
    pub name: String,
    pub plot: Option<Plot>,
    pub objects: Vec<Object>,
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub clip: Option<u64>,
    pub frozen: Vec<String>,
    pub center: [f64; 2],
    pub width: f64,
    pub height: f64,
    pub target: [f64; 2],
    pub view_height: f64,
    pub twist: f64,
    pub locked: bool,
    pub on: bool,
}
impl Window {
    pub(super) fn valid(&self) -> bool {
        self.center.iter().chain(&self.target).all(|n| n.is_finite())
            && self.twist.is_finite()
            && [self.width, self.height, self.view_height, self.height / self.view_height].iter().all(|n| n.is_finite() && *n > 0.)
    }
    pub(super) fn native(&self, id: i16, doc: &CadDocument) -> Option<EntityType> {
        let mut v = Viewport::with_size(Vector3::new(self.center[0], self.center[1], 0.), self.width, self.height);
        v.id = id;
        v.view_center = Vector3::new(self.target[0], self.target[1], 0.);
        v.view_height = self.view_height;
        v.twist_angle = self.twist;
        v.status.locked = self.locked;
        v.status.is_on = self.on;
        v.status.is_off = !self.on;
        if let Some(h) = self.clip {
            v.clip_boundary_handle = Handle::new(h);
            v.status.non_rectangular_clipping = true;
        }
        for name in &self.frozen {
            v.frozen_layers.push(doc.layers.get(name)?.handle);
        }
        Some(EntityType::Viewport(Box::new(v)))
    }
    pub(super) fn read(v: &Viewport, id: i16, doc: &CadDocument, left: &mut usize) -> Option<Self> {
        if v.id != id
            || v.center.z != 0.
            || v.view_center.z != 0.
            || v.view_direction != Vector3::UNIT_Z
            || v.view_target != Vector3::ZERO
            || v.frozen_layers.len() > super::MAX_LAYERS
            || v.status.non_rectangular_clipping == v.clip_boundary_handle.is_null()
            || v.status.is_on == v.status.is_off
            || v.status.perspective
            || v.ucs_per_viewport
        {
            return None;
        }
        *left = left.checked_sub(v.frozen_layers.len())?;
        let mut frozen = Vec::new();
        for &h in &v.frozen_layers {
            frozen.push(doc.layers.iter().find(|l| l.handle == h)?.name.clone());
        }
        Some(Self {
            frozen,
            clip: (!v.clip_boundary_handle.is_null()).then(|| v.clip_boundary_handle.value()),
            center: [v.center.x, v.center.y],
            width: v.width,
            height: v.height,
            target: [v.view_center.x, v.view_center.y],
            view_height: v.view_height,
            twist: v.twist_angle,
            locked: v.status.locked,
            on: v.status.is_on,
        })
    }
}
const OWNERS: [&str; MAX_SHEETS] =
    ["*Paper_Space", "*Paper_Space0", "*Paper_Space1", "*Paper_Space2", "*Paper_Space3", "*Paper_Space4", "*Paper_Space5", "*Paper_Space6"];
pub(super) fn spaces(sheets: &[Sheet]) -> impl Iterator<Item = (&str, &[Object])> {
    OWNERS.into_iter().zip(sheets.iter().map(|s| s.objects.as_slice()))
}
impl Model {
    pub fn valid_sheets(&self) -> bool {
        let mut names = HashSet::from(["MODEL".to_owned()]);
        (1..=MAX_SHEETS).contains(&self.sheets.len())
            && (self.bare() || self.sheets.len() >= 2)
            && self.sheets.iter().all(|s| {
                s.flags.is_none_or(|f| self.profile.database() && (0..=3).contains(&f))
                    && valid_name(&s.name)
                    && (if self.profile.unset() { s.plot.is_none() } else { s.plot.as_ref().is_some_and(|p| p.valid() && p.mm != Some(self.metric)) })
                    && names.insert(s.name.to_uppercase())
                    && s.objects.iter().all(|o| {
                        let Geometry::Window(w) = &o.geometry else {
                            return true;
                        };
                        let mut seen = HashSet::new();
                        w.frozen.len() <= super::MAX_LAYERS
                            && w.frozen.iter().all(|name| seen.insert(name) && self.layers.iter().any(|l| l.0 == *name))
                    })
                    && s.objects.iter().filter(|o| matches!(o.geometry, Geometry::Window(_))).count() <= 64
            })
            && !self.objects.iter().chain(self.blocks.iter().flat_map(|b| &b.objects)).any(|o| matches!(o.geometry, Geometry::Window(_)))
    }
}
impl Sheet {
    fn has_windows(&self) -> bool {
        self.objects.iter().any(|o| matches!(o.geometry, Geometry::Window(_)))
    }
}
fn overall(doc: &CadDocument, name: &str) -> bool {
    doc.block_records
        .get(name)
        .and_then(|b| b.entity_handles.first())
        .is_some_and(|h| h.value() < 0x100 && matches!(doc.get_entity(*h),Some(EntityType::Viewport(v)) if v.id==1))
}
// Earlier standalone templates left a structural viewport on an otherwise
// empty sheet. Preserve that choice only when the original is retained.
pub(super) fn needs_source(doc: &CadDocument, m: &Model) -> bool {
    OWNERS.into_iter().zip(&m.sheets).any(|(name, s)| !s.has_windows() && overall(doc, name))
}
pub(super) fn setup(doc: &mut CadDocument, m: &Model, source: Option<&CadDocument>) -> Option<()> {
    // Rename pre-existing layouts with their dictionary keys. Only the
    // configured template starts with a second layout.
    for (i, s) in m.sheets.iter().enumerate() {
        if i == 0 || (i == 1 && !m.bare()) {
            let handle = doc.block_records.get(OWNERS.get(i)?)?.layout;
            let ObjectType::Layout(l) = doc.objects.get_mut(&handle)? else { return None };
            l.name.clone_from(&s.name);
            let ObjectType::Dictionary(d) = doc.objects.get_mut(&doc.header.acad_layout_dict_handle)? else { return None };
            d.entries.iter_mut().find(|(_, h)| *h == handle)?.0.clone_from(&s.name);
        } else {
            doc.add_layout(&s.name).ok()?;
        }
        let owner = *OWNERS.get(i)?;
        let needed = s.has_windows() || source.is_some_and(|d| overall(d, owner));
        if i == 0 && needed {
            let v = Viewport { id: 1, ..Viewport::new() };
            doc.add_entity_to_layout(EntityType::Viewport(Box::new(v)), &s.name).ok()?;
        } else if i != 0 && !needed {
            // add_layout synthesises a viewport. Remove only that placeholder,
            // before inserting user objects, including both ownership links.
            let b = doc.block_records.get_mut(owner)?;
            let ObjectType::Layout(l) = doc.objects.get_mut(&b.layout)? else { return None };
            let h = l.viewport;
            if b.entity_handles.as_slice() != [h] || l.viewports.as_slice() != [h] {
                return None;
            }
            b.entity_handles.clear();
            l.viewports.clear();
            l.viewport = Handle::NULL;
            if !matches!(doc.remove_entity(h)?,EntityType::Viewport(v) if v.id==1) {
                return None;
            }
        }
    }
    if m.profile.unset() {
        return Some(());
    }
    if !m.bare() {
        super::setup_layouts(doc, m.metric);
    }
    for (block, s) in OWNERS.into_iter().zip(&m.sheets) {
        let ObjectType::Layout(l) = doc.objects.get_mut(&doc.block_records.get(block)?.layout)? else { return None };
        let p = s.plot.as_ref()?;
        l.paper_size = p.paper.replace(' ', "_");
        [l.paper_width, l.paper_height] = p.size;
        [l.plot_margin_left, l.plot_margin_bottom, l.plot_margin_right, l.plot_margin_top] = p.margins;
        l.plot_rotation = i16::from(p.landscape);
        l.plot_paper_units = i16::from(p.mm.unwrap_or(m.metric));
        l.plot_flags.print_lineweights = p.weights;
        l.plot_flags.plot_centered = p.center;
        l.plot_flags.show_plot_styles = p.show_styles;
        l.plot_style_sheet.clone_from(&p.style);
        l.plot_type = p.area;
        [l.plot_window_min_x, l.plot_window_min_y, l.plot_window_max_x, l.plot_window_max_y] = p.window;
        l.plot_scale_type = if p.fit { 0 } else { 16 };
        l.plot_flags.use_standard_scale = p.fit || p.scale == 1.;
        l.plot_scale_numerator = p.scale;
        l.plot_scale_factor = p.scale;
    }
    Some(())
}
pub(super) fn read(
    doc: &CadDocument,
    profile: Profile,
    layers: &[(String, Paint, LayerState)],
    remaining: &mut usize,
    text: &mut TextBudget,
) -> Option<Vec<Sheet>> {
    let mut sheets = vec![];
    for (i, name) in OWNERS.into_iter().enumerate() {
        let Some(block) = doc.block_records.get(name) else { break };
        let ObjectType::Layout(l) = doc.objects.get(&block.layout)? else { return None };
        if !valid_name(&l.name) || l.block_record != block.handle || usize::try_from(l.tab_order).ok()? != i + 1 {
            return None;
        }
        let plot = if profile.unset() {
            None
        } else {
            if l.paper_size.len() > super::MAX_NAME
                || l.plot_style_sheet.len() > super::MAX_NAME
                || !matches!(l.plot_paper_units, 0 | 1)
                || !matches!(l.plot_rotation, 0 | 1)
                || !matches!(l.plot_scale_type, 0 | 16)
                || l.plot_scale_denominator != 1.
                || l.plot_scale_factor != l.plot_scale_numerator
            {
                return None;
            }
            Some(Plot {
                paper: l.paper_size.replace('_', " "),
                size: [l.paper_width, l.paper_height],
                margins: [l.plot_margin_left, l.plot_margin_bottom, l.plot_margin_right, l.plot_margin_top],
                landscape: l.plot_rotation == 1,
                mm: (l.plot_paper_units != doc.header.measurement).then_some(l.plot_paper_units == 1),
                weights: l.plot_flags.print_lineweights,
                center: l.plot_flags.plot_centered,
                show_styles: l.plot_flags.show_plot_styles,
                style: l.plot_style_sheet.clone(),
                area: l.plot_type,
                window: [l.plot_window_min_x, l.plot_window_min_y, l.plot_window_max_x, l.plot_window_max_y],
                fit: l.plot_scale_type == 0,
                scale: l.plot_scale_numerator,
            })
        };
        let objects = super::read_space(doc, block, layers, remaining, text)?;
        sheets.push(Sheet { flags: profile.database().then_some(l.flags), name: l.name.clone(), plot, objects });
    }
    (sheets.len() == doc.block_records.iter().filter(|r| r.is_paper_space()).count()).then_some(sheets)
}
pub(super) fn add(doc: &mut CadDocument, entity: EntityType, owner: Handle) -> Option<()> {
    // Do not call add_entity_to_layout for authored windows: it would silently
    // freeze layers based on today's layer defaults, even for an old window.
    if matches!(entity, EntityType::Viewport(_)) {
        let ObjectType::Layout(l) = doc.objects.values_mut().find(|obj| matches!(obj,ObjectType::Layout(l) if l.block_record==owner))? else {
            return None;
        };
        l.viewports.push(entity.common().handle);
    }
    doc.add_entity(entity).ok()?;
    Some(())
}

/// No device paths, external print configuration, or opaque options.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Plot {
    pub paper: String,
    pub size: [f64; 2],
    pub margins: [f64; 4],
    pub landscape: bool,
    pub mm: Option<bool>,
    pub weights: bool,
    pub center: bool,
    pub show_styles: bool,
    pub style: String,
    pub area: i16,
    pub window: [f64; 4],
    pub fit: bool,
    pub scale: f64,
}
impl Plot {
    pub fn valid(&self) -> bool {
        let [w, h] = self.size;
        let [l, b, r, t] = self.margins;
        let [x, y, u, v] = self.window;
        valid_name(&self.paper)
            && !self.paper.contains('_')
            && (self.style.is_empty() || valid_name(&self.style))
            && self.size.iter().chain(&self.margins).all(|n| n.is_finite() && *n >= 0.)
            && l + r < w
            && b + t < h
            && self.scale.is_finite()
            && self.scale > 0.
            && self.window.iter().all(|n| n.is_finite())
            && matches!(self.area, 0 | 1 | 2 | 4 | 5)
            && (self.area != 4 || (x < u && y < v))
    }
}
