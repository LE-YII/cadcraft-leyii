//! Retained databases are not templates. The model describes a projection;
//! only the strictly decoded original supplies handles, ownership and metadata.
use super::{
    Alpha, CadDocument, EntityType, Fallback, Geometry, Handle, HashSet, INVALID, MAX_ITEMS, MISMATCH, Model, Object, ObjectType, SOURCE, Vector2,
    delta, extract_as, source,
};
use crate::merge;
use acadrust::{
    entities::EntityCommon,
    tables::{Table, TableEntry},
    types::{LineWeight, Vector3},
};

const STRUCTURE: &str = "DWG: retained database requires stable handles, owners, table names and object order";
const CHANGE: &str = "DWG: unsupported change to retained native database";

#[derive(Default)]
struct Ids(HashSet<Handle>);
impl Ids {
    fn add(&mut self, h: Handle) -> Result<(), Fallback> {
        if self.0.len() >= 2 * MAX_ITEMS {
            return Err(Fallback::Budget);
        }
        (!h.is_null() && h.value() <= u64::from(u32::MAX) && self.0.insert(h)).then_some(()).ok_or(Fallback::Links)
    }
    fn table<T: TableEntry>(&mut self, t: &Table<T>) -> Result<(), Fallback> {
        if !t.handle().is_null() {
            self.add(t.handle())?;
        }
        for entry in t.iter() {
            self.add(entry.handle())?;
        }
        Ok(())
    }
}

fn objects(doc: &CadDocument, ids: &mut Ids) -> Result<(), Fallback> {
    let mut left = MAX_ITEMS;
    // Only the named-object tree is supported. Following its real links also
    // rejects cycles, aliases, orphan records and extension dictionaries.
    let root = doc.named_objects_dictionary().ok_or(Fallback::Links)?;
    if !root.owner.is_null() {
        return Err(Fallback::Links);
    }
    let mut pending = vec![root.handle];
    let mut count = 0;
    while let Some(h) = pending.pop() {
        let o = doc.objects.get(&h).ok_or(Fallback::Links)?;
        count += 1;
        ids.add(h)?;
        if h != o.intrinsic_handle() {
            return Err(Fallback::Links);
        }
        let entries = match o {
            ObjectType::Dictionary(d) => &d.entries,
            ObjectType::DictionaryWithDefault(d) if d.default_handle.is_null() || d.entries.iter().any(|(_, h)| *h == d.default_handle) => &d.entries,
            ObjectType::XRecord(r) if r.entries_complete && r.xdictionary_handle.is_none() => {
                left = left.checked_sub(r.entries.len()).ok_or(Fallback::Budget)?;
                continue;
            }
            ObjectType::Layout(_)
            | ObjectType::DictionaryVariable(_)
            | ObjectType::PlaceHolder(_)
            | ObjectType::Scale(_)
            | ObjectType::MLineStyle(_)
            | ObjectType::MultiLeaderStyle(_)
            | ObjectType::TableStyle(_) => continue,
            _ => return Err(Fallback::Records),
        };
        left = left.checked_sub(entries.len()).ok_or(Fallback::Budget)?;
        let mut keys = HashSet::new();
        for (key, child) in entries {
            if key.is_empty() || key.len() > 1024 || !keys.insert(key.to_uppercase()) || doc.object_owner(*child) != Some(h) {
                return Err(Fallback::Links);
            }
            pending.push(*child);
        }
    }
    (count == doc.objects.len()).then_some(()).ok_or(Fallback::Links)
}

fn common(doc: &CadDocument, c: &EntityCommon) -> bool {
    // Entity XData can encode editor-only associations or overrides.
    c.extended_data.records().is_empty()
        && c.xdictionary_handle.is_none()
        && !c.has_ds_data
        && c.graphic_data.is_none()
        && c.color_book_handle.is_none()
        && c.color_name.is_none()
        && c.layer_handle.is_none_or(|h| doc.layers.get(&c.layer).is_some_and(|l| l.handle == h))
        && c.linetype_handle.is_none_or(|h| doc.line_types.get(&c.linetype).is_some_and(|l| l.handle == h))
}
fn entity(doc: &CadDocument, e: &EntityType, ids: &mut Ids) -> Result<(), Fallback> {
    let planar = |n, t| n == Vector3::UNIT_Z && t == 0.;
    let supported = match e {
        EntityType::Line(l) => planar(l.normal, l.thickness),
        EntityType::Circle(c) => planar(c.normal, c.thickness),
        EntityType::Point(p) => planar(p.normal, p.thickness),
        EntityType::Arc(a) => planar(a.normal, a.thickness),
        // The exchange path owns the edit invalidation policy for explicit
        // vertex IDs. Retaining them by index after a reversal would be wrong.
        EntityType::LwPolyline(p) => planar(p.normal, p.thickness) && p.vertices.iter().all(|v| v.vertex_id == 0),
        EntityType::AttributeDefinition(a) => a.thickness == 0.,
        EntityType::Insert(i) => {
            if let Some(h) = i.seqend_handle {
                ids.add(h)?;
            }
            for a in &i.attributes {
                ids.add(a.common.handle)?;
                if !common(doc, &a.common) || a.thickness != 0. || !a.common.reactors.is_empty() {
                    return Err(Fallback::Links);
                }
            }
            i.normal == Vector3::UNIT_Z
        }
        // Their implicit vertex/face/SEQEND identities are not fully exposed.
        EntityType::Polyline3D(_) | EntityType::PolyfaceMesh(_) => false,
        _ => true,
    };
    (supported && common(doc, e.common())).then_some(()).ok_or(Fallback::Validation)
}

pub(super) fn validate(doc: &CadDocument, model: &Model) -> Result<(), Fallback> {
    if doc.objects.len() > MAX_ITEMS || doc.entity_count() > MAX_ITEMS + super::MAX_SHEETS {
        return Err(Fallback::Budget);
    }
    if doc.file_dependencies.iter().any(|d| d.feature.eq_ignore_ascii_case("Acad:XRef"))
        || !doc.fields.is_empty()
        || !doc.block_representations.is_empty()
        || !doc.block_visibility_params.is_empty()
    {
        return Err(Fallback::Records);
    }
    if !matches!(doc.header.angle_direction, 0 | 1)
        || doc
            .layers
            .iter()
            .any(|l| l.flags.xref_dependent || !l.xref_block_record_handle.is_null() || l.color_name.is_some() || l.book_name.is_some())
    {
        return Err(Fallback::Template);
    }
    // Do not steal bridge exports: their CADCRAFT XData can be the only
    // copy of the original font name or other editor-specific state.
    if doc.object_xdata.values().flat_map(|x| x.records()).any(|r| r.application_name.eq_ignore_ascii_case("CADCRAFT")) {
        return Err(Fallback::Records);
    }
    let h = &doc.header;
    if h.model_space_ucs_origin != Vector3::ZERO
        || h.paper_space_ucs_origin != Vector3::ZERO
        || h.model_space_ucs_x_axis != Vector3::UNIT_X
        || h.paper_space_ucs_x_axis != Vector3::UNIT_X
        || h.model_space_ucs_y_axis != Vector3::UNIT_Y
        || h.paper_space_ucs_y_axis != Vector3::UNIT_Y
        || doc.views.iter().next().is_some()
        || doc.ucss.iter().next().is_some()
        || doc.vports.iter().take(2).count() > 1
        || doc.objects.values().filter(|o| matches!(o, ObjectType::TableStyle(_))).take(2).count() > 1
    {
        return Err(Fallback::Template);
    }
    let mut ids = Ids::default();
    ids.table(&doc.layers)?;
    ids.table(&doc.line_types)?;
    ids.table(&doc.text_styles)?;
    ids.table(&doc.block_records)?;
    ids.table(&doc.dim_styles)?;
    ids.table(&doc.app_ids)?;
    ids.table(&doc.views)?;
    ids.table(&doc.vports)?;
    ids.table(&doc.ucss)?;
    ids.table(&doc.vx_table)?;
    objects(doc, &mut ids)?;
    let mut count = 0;
    // read_space has checked each member's exact owner, including the overall
    // paper viewport. Disallow missing spaces, duplicate and orphan entities.
    if doc.block_records.iter().count() != model.spaces().count() {
        return Err(Fallback::Links);
    }
    for (name, _) in model.spaces() {
        let b = doc.block_records.get(name).ok_or(Fallback::Links)?;
        if b.is_model_space() || b.is_paper_space() {
            let Some(ObjectType::Layout(l)) = doc.objects.get(&b.layout) else { return Err(Fallback::Layouts) };
            let Some(ObjectType::Dictionary(dict)) = doc.objects.get(&doc.header.acad_layout_dict_handle) else { return Err(Fallback::Layouts) };
            let views = b.entity_handles.iter().filter(|h| matches!(doc.get_entity(**h), Some(EntityType::Viewport(_))));
            if l.ucs_origin != (0., 0., 0.)
                || l.ucs_x_axis != (1., 0., 0.)
                || l.ucs_y_axis != (0., 1., 0.)
                || !l.named_ucs.is_null()
                || l.block_record != b.handle
                || dict.get(&l.name) != Some(b.layout)
                || !views.eq(l.viewports.iter())
                || !matches!(l.plot_printer_name.as_str(), "" | "none_device")
            {
                return Err(Fallback::Layouts);
            }
        }
        ids.add(b.block_entity_handle)?;
        ids.add(b.block_end_handle)?;
        for &h in &b.entity_handles {
            ids.add(h)?;
            count += 1;
            entity(doc, doc.get_entity(h).ok_or(Fallback::Links)?, &mut ids)?;
        }
    }
    (doc.entity_count() == count).then_some(()).ok_or(Fallback::Links)
}

pub(super) fn admit(doc: &CadDocument, source: &[u8]) -> Result<&'static [u8], Fallback> {
    crate::records::pack(doc).ok_or(Fallback::Records)?;
    let rebuilt = merge::write_native(&mut doc.clone()).map_err(|_| Fallback::Rebuild)?;
    if rebuilt.len() > delta::MAX_DELTA {
        return Err(Fallback::Budget);
    }
    if source::strict(&rebuilt).map_err(|_| Fallback::Verify)? != *doc {
        return Err(Fallback::Mismatch);
    }
    // A stable decoded database is not proof of container identity. Do not
    // displace the compatibility workflow for other encoders' containers.
    // An exact image with an unexplained suffix is a protected view only.
    if !source.starts_with(&rebuilt) {
        return Err(Fallback::Container);
    }
    Ok(if rebuilt == source { SOURCE } else { source::VIEW })
}

fn tables(doc: &mut CadDocument, old: &Model, new: &Model, touched: &mut HashSet<Handle>) -> Result<(), String> {
    if old.layers.len() != new.layers.len() || old.styles.len() != new.styles.len() || old.patterns.len() != new.patterns.len() {
        return Err(STRUCTURE.into());
    }
    for (a, b) in old.layers.iter().zip(&new.layers) {
        if a == b {
            continue;
        }
        let (name, color, state) = b;
        if &a.0 != name {
            return Err(STRUCTURE.into());
        }
        let l = doc.layers.get_mut(name).ok_or(STRUCTURE)?;
        touched.insert(l.handle);
        l.description.clone_from(&state.description);
        l.color = color.native();
        l.line_type.clone_from(&state.linetype);
        l.line_weight = LineWeight::from_value(state.weight);
        l.transparency = Alpha::Percent(state.transparency).native().ok_or(INVALID)?;
        l.is_plottable = state.plot;
        l.flags.off = !state.on;
        l.flags.locked = state.locked;
        l.flags.frozen = state.frozen;
        l.flags.frozen_in_new_viewport = state.vp_freeze_new;
    }
    for (a, b) in old.styles.iter().zip(&new.styles) {
        if a == b {
            continue;
        }
        if a.name != b.name {
            return Err(STRUCTURE.into());
        }
        let t = doc.text_styles.get_mut(&a.name).ok_or(STRUCTURE)?;
        touched.insert(t.handle);
        if !t.true_type_font.is_empty() && (a.font != b.font || a.big_font != b.big_font) {
            return Err(CHANGE.into());
        }
        t.font_file.clone_from(&b.font);
        t.big_font_file.clone_from(&b.big_font);
        t.height = b.height;
        t.width_factor = b.width;
        t.oblique_angle = b.oblique;
        t.flags.backward = b.backwards;
        t.flags.upside_down = b.upside_down;
        t.is_vertical = b.vertical;
    }
    for (a, b) in old.patterns.iter().zip(&new.patterns) {
        if a == b {
            continue;
        }
        if a.name != b.name || a.dashes.len() != b.dashes.len() {
            return Err(STRUCTURE.into());
        }
        let t = doc.line_types.get_mut(&a.name).ok_or(STRUCTURE)?;
        touched.insert(t.handle);
        t.description.clone_from(&b.description);
        if a.dashes != b.dashes {
            for (e, n) in t.elements.iter_mut().zip(&b.dashes) {
                e.length = *n;
            }
            t.pattern_length = b.length();
        }
    }
    Ok(())
}
fn header(doc: &mut CadDocument, old: &Model, new: &Model) -> Result<(), String> {
    if old.settings != new.settings {
        new.settings.install(doc);
    }
    let h = &mut doc.header;
    h.linetype_scale = new.ltscale;
    h.text_height = new.textsize;
    if old.current != new.current {
        let name = &new.layers.get(new.current).ok_or(INVALID)?.0;
        h.current_layer_handle = doc.layers.get(name).ok_or(STRUCTURE)?.handle;
        h.current_layer_name.clone_from(name);
    }
    if old.current_style != new.current_style {
        let name = &new.styles.get(new.current_style).ok_or(INVALID)?.name;
        h.current_text_style_handle = doc.text_styles.get(name).ok_or(STRUCTURE)?.handle;
        h.current_text_style_name.clone_from(name);
    }
    if old.celtype != new.celtype {
        h.current_linetype_handle = doc.line_types.get(&new.celtype).ok_or(STRUCTURE)?.handle;
        h.current_linetype_name.clone_from(&new.celtype);
    }
    Ok(())
}
fn point([x, y, z]: [f64; 3]) -> Vector3 {
    Vector3::new(x, y, z)
}
fn patch(e: &mut EntityType, geometry: &Geometry, touched: &mut HashSet<Handle>) -> Result<(), String> {
    match (e, geometry) {
        (e, Geometry::Primitive(shape)) => merge::update(e, *shape)?,
        (EntityType::LwPolyline(p), Geometry::Polyline { vertices, closed, width, elevation, plinegen }) if vertices.len() == p.vertices.len() => {
            for (v, &[x, y, bulge, start, end]) in p.vertices.iter_mut().zip(vertices) {
                v.location = Vector2::new(x, y);
                v.bulge = bulge;
                v.start_width = start;
                v.end_width = end;
            }
            p.constant_width = *width;
            p.is_closed = *closed;
            p.elevation = *elevation;
            p.plinegen = *plinegen;
        }
        (EntityType::Text(t), Geometry::Text(label)) => {
            t.value.clone_from(&label.value);
            t.insertion_point = point(label.insert);
            t.rotation = label.rotation;
            t.height = label.height;
        }
        (EntityType::MText(t), Geometry::MText(label)) => {
            t.value.clone_from(&label.contents);
            t.insertion_point = point(label.insert);
        }
        (EntityType::Insert(i), Geometry::Insert(r))
            if i.block_name == r.name && i.attributes.len() == r.attributes.len() && i.is_array() == (r.grid != [1, 1]) =>
        {
            i.insert_point = point(r.insert);
            i.rotation = r.rotation;
            [i.column_count, i.row_count] = r.grid;
            [i.column_spacing, i.row_spacing] = r.spacing;
            for (a, b) in i.attributes.iter_mut().zip(&r.attributes) {
                if a.tag != b.tag {
                    return Err(STRUCTURE.into());
                }
                touched.insert(a.common.handle);
                a.value.clone_from(&b.text.value);
                a.insertion_point = point(b.text.insert);
                a.rotation = b.text.rotation;
            }
        }
        _ => return Err(CHANGE.into()),
    }
    Ok(())
}
fn modify(doc: &mut CadDocument, a: &Object, b: &Object, new: &Model, touched: &mut HashSet<Handle>) -> Result<(), String> {
    let id = Handle::new(a.handle);
    let (layer, _, _) = new.layers.get(b.layer).ok_or(INVALID)?;
    let layer_id = doc.layers.get(layer).ok_or(INVALID)?.handle;
    let line_id = doc.line_types.get(&b.linetype).ok_or(INVALID)?.handle;
    let e = doc.get_entity_mut(id).ok_or(STRUCTURE)?;
    let c = e.common_mut();
    if !c.reactors.is_empty() || !c.extended_data.records().is_empty() || c.xdictionary_handle.is_some() {
        return Err(delta::LINKED.into());
    }
    touched.insert(id);
    if a.layer != b.layer {
        c.layer.clone_from(layer);
        c.layer_handle = Some(layer_id);
    }
    if a.linetype != b.linetype {
        c.linetype.clone_from(&b.linetype);
        c.linetype_handle = Some(line_id);
    }
    if a.color != b.color {
        c.color = b.color.native();
    }
    if a.weight != b.weight {
        c.line_weight = LineWeight::from_value(b.weight);
    }
    if a.alpha != b.alpha {
        c.transparency = b.alpha.native().ok_or(INVALID)?;
    }
    c.linetype_scale = b.scale;
    c.invisible = !b.visible;
    if a.geometry != b.geometry {
        patch(e, &b.geometry, touched)?;
    }
    Ok(())
}
fn apply(doc: &mut CadDocument, old: &Model, new: &Model) -> Result<(), String> {
    let mut touched = HashSet::new();
    header(doc, old, new)?;
    tables(doc, old, new, &mut touched)?;
    // The codec may scan all objects when looking up an extension dictionary.
    // Only check the bounded table subset here. Entity and child dictionaries
    // were checked directly on their common records at admission.
    if touched.iter().any(|h| doc.extension_dictionary_handle(*h).is_some()) {
        return Err(delta::LINKED.into());
    }
    for ((name, objects), (other, edits)) in old.spaces().zip(new.spaces()) {
        if name != other || objects.len() != edits.len() {
            return Err(STRUCTURE.into());
        }
        if super::display_name(name) && objects != edits {
            return Err(delta::LINKED.into());
        }
        for (a, b) in objects.iter().zip(edits) {
            if a.handle != b.handle {
                return Err(STRUCTURE.into());
            }
            if a != b {
                modify(doc, a, b, new, &mut touched)?;
            }
        }
    }
    if !touched.is_empty() {
        merge::guard_references(doc, &touched)?;
        // merge's guard covers object payloads. Table XData and the
        // non-graphical reactor index additionally matter for table edits.
        for (&handle, data) in &doc.object_xdata {
            if touched.contains(&handle)
                || data.records().iter().flat_map(|r| &r.values).any(|v| matches!(v,acadrust::xdata::XDataValue::Handle(h) if touched.contains(h)))
            {
                return Err(delta::LINKED.into());
            }
        }
        if doc.objects.keys().any(|h| doc.object_reactors(*h).iter().any(|r| touched.contains(r)))
            || touched.iter().any(|h| !doc.object_reactors(*h).is_empty())
        {
            return Err(delta::LINKED.into());
        }
    }
    // Every requested change must have been applied. This includes edits to
    // fields which this patcher deliberately does not know how to write.
    if extract_as(doc, true).as_ref() != Ok(new) {
        return Err(CHANGE.into());
    }
    Ok(())
}
// The decoder logs the physical address of the compressed page map in
// CadDocument.notifications. A legitimate edit can move it. Account for
// exactly this transport log field; never discard a diagnostic or model field.
fn page_map(message: &str) -> Option<u32> {
    let (hex, id) = message.strip_prefix("AC18 inner header: page_map_address=0x")?.split_once(", section_map_id=")?;
    let address = usize::from_str_radix(hex, 16).ok()?;
    if !(0x100..delta::MAX_DELTA).contains(&address) {
        return None;
    }
    id.parse().ok()
}
fn verify_transport(expected: &mut CadDocument, saved: &CadDocument) -> Result<(), String> {
    let a = &expected.notifications;
    let b = &saved.notifications;
    if a.len() != b.len()
        || a.omitted_count() != 0
        || b.omitted_count() != 0
        || a.iter().zip(b.iter()).any(|(x, y)| {
            x != y
                && (x.notification_type != acadrust::notification::NotificationType::Warning
                    || x.notification_type != y.notification_type
                    || page_map(&x.message).is_none_or(|id| Some(id) != page_map(&y.message)))
        })
    {
        return Err(MISMATCH.into());
    }
    expected.notifications.clone_from(b);
    Ok(())
}
// Called only after a fresh OPEN-equivalent admission proved the original
// is byte-exact and the retained profile and sheet count are unchanged.
pub(super) fn revise(mut doc: CadDocument, before: &Model, edited: &Model) -> Result<Vec<u8>, String> {
    if before.blocks.len() != edited.blocks.len() {
        return Err(STRUCTURE.into());
    }
    apply(&mut doc, before, edited)?;
    let bytes = merge::write_native(&mut doc)?;
    if bytes.len() > delta::MAX_DELTA {
        return Err(delta::LIMIT.into());
    }
    let mut saved = source::strict(&bytes)?;
    verify_transport(&mut doc, &saved)?;
    if saved != doc || extract_as(&saved, true).as_ref() != Ok(edited) || merge::write_native(&mut saved)? != bytes {
        return Err(MISMATCH.into());
    }
    Ok(bytes)
}
