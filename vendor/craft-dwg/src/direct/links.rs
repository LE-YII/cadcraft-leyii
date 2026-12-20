//! Same-space geometry references and the owned DIMASSOC dictionary.
use super::{CadDocument, Geometry, Handle, HashSet, Measure, Model, ObjectType, Shape, display_name};
use acadrust::{
    entities::EntityCommon,
    objects::{AssocDimensionAssociation, AssocDimensionReference, AssociativeData, AssociativeObject},
    types::Vector3,
};

const MAX_LINKED_DIMENSIONS: usize = 256;

fn clip_boundary(g: &Geometry) -> bool {
    match g {
        Geometry::Primitive(Shape::Circle([_, _, z], _)) => *z == 0.,
        Geometry::Polyline { vertices, closed: true, elevation, .. } => *elevation == 0. && vertices.len() >= 3,
        Geometry::Curve(super::Curve::Ellipse { center, start, end, .. }) => center[2] == 0. && (*end - *start).abs() == std::f64::consts::TAU,
        _ => false,
    }
}

fn same_boundary(g: &Geometry, level: f64, path: &[[f64; 3]]) -> bool {
    match g {
        Geometry::Primitive(Shape::Circle([x, y, z], r)) => {
            let [a, b] = path else {
                return false;
            };
            *z == level
                && a[2].abs() == 1.
                && a[2] == b[2]
                && a[1] == *y
                && b[1] == *y
                && ((a[0] == x - r && b[0] == x + r) || (a[0] == x + r && b[0] == x - r))
        }
        Geometry::Polyline { vertices, closed: true, elevation, .. } => {
            *elevation == level && vertices.len() == path.len() && vertices.iter().zip(path).all(|(v, p)| [v[0], v[1], v[2]] == *p)
        }
        _ => false,
    }
}

impl Model {
    // Resolve only within the owning space. Do not let the writer strip a stale
    // association or synthesize a backlink to a different block or sheet.
    pub fn valid_links(&self) -> bool {
        let mut displays: HashSet<&str> = self.blocks.iter().filter(|b| display_name(&b.name)).map(|b| b.name.as_str()).collect();
        let mut count = 0;
        for (space, objects) in self.spaces() {
            if display_name(space)
                && (objects.is_empty()
                    || objects
                        .iter()
                        .any(|o| !matches!(o.geometry, Geometry::Primitive(_) | Geometry::Text(_) | Geometry::MText(_) | Geometry::Polyline { .. })))
            {
                return false;
            }
            let by_id: std::collections::HashMap<_, _> = objects.iter().map(|o| (o.handle, &o.geometry)).collect();
            for o in objects {
                match &o.geometry {
                    Geometry::Dimension(dim) => {
                        if let Some(name) = &dim.display
                            && !displays.remove(name.as_str())
                        {
                            return false;
                        }
                        if let Some(id) = dim.line {
                            count += 1;
                            let Measure::Linear { a, b, .. } = dim.measure else {
                                return false;
                            };
                            let Some(Geometry::Primitive(Shape::Line(p, q))) = by_id.get(&id) else {
                                return false;
                            };
                            if count > MAX_LINKED_DIMENSIONS || [a[0], a[1], 0.] != *p || [b[0], b[1], 0.] != *q {
                                return false;
                            }
                        }
                    }
                    Geometry::Window(w) => {
                        if let Some(id) = w.clip
                            && !by_id.get(&id).is_some_and(|g| clip_boundary(g))
                        {
                            return false;
                        }
                    }
                    Geometry::Hatch(f) if !f.sources.is_empty() => {
                        if f.sources.len() != f.paths.len()
                            || !f
                                .sources
                                .iter()
                                .zip(&f.paths)
                                .all(|(id, (_, path))| by_id.get(id).is_some_and(|g| same_boundary(g, f.elevation, path)))
                        {
                            return false;
                        }
                    }
                    _ => (),
                }
            }
        }
        displays.is_empty()
    }
}

/// The writer generates the boundary backlinks. Require them on strict
/// readback too, not just the forward handles in the hatch paths.
pub(super) fn hatch_reactors(doc: &CadDocument, m: &Model) -> Option<()> {
    let mut expected = HashSet::new();
    for o in m.spaces().flat_map(|(_, objects)| objects) {
        if let Geometry::Hatch(f) = &o.geometry {
            for &id in &f.sources {
                expected.insert((id, o.handle));
            }
        }
    }
    let mut budget = super::MAX_ITEMS;
    for o in m.spaces().flat_map(|(_, objects)| objects) {
        let reactors = &doc.get_entity(Handle::new(o.handle))?.common().reactors;
        budget = budget.checked_sub(reactors.len())?;
        for h in reactors {
            expected.remove(&(o.handle, h.value()));
        }
    }
    expected.is_empty().then_some(())
}

fn payload(id: Handle, source: Handle, measure: &Measure) -> Option<AssociativeData> {
    let Measure::Linear { a, b, .. } = measure else { return None };
    let mut assoc = AssocDimensionAssociation { dimension: id, associativity: 3, ..Default::default() };
    for (slot, ([x, y], osnap_type, osnap_distance)) in assoc.references.iter_mut().zip([(*a, 13, 0.), (*b, 1, 1.)]) {
        slot.push(AssocDimensionReference {
            class_name: "AcDbOsnapPointRef".into(),
            xrefs: vec![source],
            osnap_type,
            osnap_distance,
            osnap_point: Vector3::new(x, y, 0.),
            ..Default::default()
        });
    }
    Some(AssociativeData::DimensionAssociation(assoc))
}
pub(super) fn attach(doc: &mut CadDocument, m: &Model) -> Option<()> {
    for o in m.spaces().flat_map(|(_, objects)| objects) {
        let Geometry::Dimension(a) = &o.geometry else {
            continue;
        };
        let Some(line) = a.line else {
            continue;
        };
        let id = Handle::new(o.handle);
        let source = Handle::new(line);
        let owner = doc.ensure_extension_dictionary(id);
        let h = doc.allocate_handle();
        let ObjectType::Dictionary(d) = doc.objects.get_mut(&owner)? else { return None };
        d.add_entry("ACAD_DIMASSOC", h);
        d.reactors.push(id);
        let mut record = AssociativeObject::new("DIMASSOC", "AcDbDimAssoc");
        record.owner = owner;
        record.handle = h;
        record.reactors.push(owner);
        record.data = payload(id, source, &a.measure)?;
        for target in [id, source] {
            doc.get_entity_mut(target)?.common_mut().reactors.push(h);
        }
        if doc.objects.insert(h, ObjectType::Associative(record)).is_some() {
            return None;
        }
    }
    Some(())
}
pub(super) fn read(doc: &CadDocument, c: &EntityCommon, measure: &Measure) -> Option<Option<u64>> {
    let Some(owner) = c.xdictionary_handle else { return Some(None) };
    let ObjectType::Dictionary(d) = doc.objects.get(&owner)? else { return None };
    let h = d.get("ACAD_DIMASSOC")?;
    let ObjectType::Associative(r) = doc.objects.get(&h)? else { return None };
    let AssociativeData::DimensionAssociation(a) = &r.data else { return None };
    let source = *a.references.first()?.first()?.xrefs.first()?;
    if d.owner != c.handle
        || d.entries.len() != 1
        || !d.hard_owner
        || r.owner != owner
        || !c.reactors.contains(&h)
        || !doc.get_entity(source)?.common().reactors.contains(&h)
        || r.data != payload(c.handle, source, measure)?
    {
        return None;
    }
    Some(Some(source.value()))
}
