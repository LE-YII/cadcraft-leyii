//! Bounded desktop geometry stream. Only the DXF writer's enumeration lists
//! change, never the entity index or source database. Runs start at an owner
//! boundary or follow a retained record. Each item carries its own style.
use acadrust::{
    CadDocument, DxfVersion,
    entities::EntityType,
    types::{Color, Vector3},
};
use std::collections::HashSet;

pub(super) const MAGIC: &[u8] = b"\x00DWG-G2";
const MAX_ITEMS: usize = 500_000;
const MAX_RUNS: usize = 100_000;
const MAX_RUN: usize = 8192;
const MAX_VERTICES: usize = 1_000_000;
const MAX_BYTES: usize = 64 << 20;
const INVALID: &str = "DWG: invalid primitive frame";

pub struct Run {
    pub anchor: u64,
    pub owner: u64,
    pub model: bool,
    pub items: Vec<Item>,
}
pub struct Item {
    pub handle: u64,
    pub layer: String,
    pub linetype: String,
    pub color: u32,
    pub weight: i16,
    pub scale: f64,
    pub shape: Primitive,
}
pub enum Primitive {
    Line([f64; 6]),
    Point([f64; 3]),
    Circle([f64; 4]),
    Arc([f64; 6]),
    Polyline { flags: u8, width: f64, elevation: f64, vertices: Vec<[f64; 5]> },
    Insert { block: String, transform: [f64; 7] },
}

// Match the bridge's degree conversion: prefer an adjacent representation
// that recovers the original radians exactly when one exists.
fn angle(a: f64) -> f64 {
    let d = a.to_degrees();
    let mut lo = d;
    let mut hi = d;
    for _ in 0..4 {
        if lo.to_radians() == a || hi.to_radians() == a {
            return a;
        }
        lo = lo.next_down();
        hi = hi.next_up();
    }
    if lo.to_radians() == a || hi.to_radians() == a { a } else { d.to_radians() }
}
fn numbers(out: &mut Vec<u8>, values: &[f64]) -> Option<()> {
    for x in values {
        if !x.is_finite() {
            return None;
        }
        out.extend(x.to_le_bytes());
    }
    Some(())
}
fn text(out: &mut Vec<u8>, s: &str, utf8: bool) -> Option<()> {
    if !super::plain(s) || (!utf8 && !s.is_ascii()) {
        return None;
    }
    out.push(u8::try_from(s.len()).ok()?);
    out.extend_from_slice(s.as_bytes());
    Some(())
}
fn encode(e: &EntityType, out: &mut Vec<u8>, utf8: bool, room: usize) -> Option<usize> {
    let c = e.common();
    if !c.extended_data.is_empty()
        || !c.reactors.is_empty()
        || c.xdictionary_handle.is_some()
        || c.graphic_data.is_some()
        || c.color_name.is_some()
        || c.color_book_handle.is_some()
        || c.plotstyle_flags != 0
        || c.material_flags != 0
        || c.material_handle.is_some()
        || c.full_visual_style_handle.is_some()
        || c.face_visual_style_handle.is_some()
        || c.edge_visual_style_handle.is_some()
        || !c.transparency.is_by_layer()
        || c.invisible
        || !c.linetype_scale.is_finite()
        || c.linetype_scale <= 0.0
    {
        return None;
    }
    let color: u32 = match c.color {
        Color::ByLayer => 256,
        Color::ByBlock => 0,
        Color::Index(n) => u32::from(n),
        Color::Rgb { r, g, b } if utf8 => u32::from_be_bytes([1, r, g, b]),
        _ => return None,
    };
    out.extend(c.handle.value().to_le_bytes());
    text(out, &c.layer, utf8)?;
    text(out, if c.has_linetype() { &c.linetype } else { "ByLayer" }, utf8)?;
    out.extend(color.to_le_bytes());
    out.extend(c.line_weight.value().to_le_bytes());
    numbers(out, &[if (c.linetype_scale - 1.).abs() > 1e-12 { c.linetype_scale } else { 1. }])?;
    match e {
        EntityType::Line(l) if l.normal == Vector3::UNIT_Z && l.thickness == 0. => {
            out.push(1);
            let (a, b) = (l.start, l.end);
            numbers(out, &[a.x, a.y, a.z, b.x, b.y, b.z])?;
        }
        EntityType::Point(p) if p.normal == Vector3::UNIT_Z && p.thickness == 0. && p.x_axis_angle == 0. => {
            out.push(2);
            let a = p.location;
            numbers(out, &[a.x, a.y, a.z])?;
        }
        EntityType::Circle(c) if c.normal == Vector3::UNIT_Z && c.thickness == 0. && c.radius > 0. => {
            out.push(3);
            let a = c.center;
            numbers(out, &[a.x, a.y, a.z, c.radius])?;
        }
        EntityType::Arc(c) if c.normal == Vector3::UNIT_Z && c.thickness == 0. && c.radius > 0. => {
            out.push(4);
            let a = c.center;
            numbers(out, &[a.x, a.y, a.z, c.radius, angle(c.start_angle), angle(c.end_angle)])?;
        }
        EntityType::LwPolyline(p) if p.normal == Vector3::UNIT_Z && p.thickness == 0. && (2..=room.min(65535)).contains(&p.vertices.len()) => {
            out.push(5);
            out.push(u8::from(p.is_closed) | (u8::from(p.plinegen) << 1));
            numbers(out, &[p.constant_width, p.elevation])?;
            out.extend((p.vertices.len() as u16).to_le_bytes());
            for v in &p.vertices {
                if v.vertex_id != 0 {
                    return None;
                }
                numbers(out, &[v.location.x, v.location.y, v.bulge, v.start_width, v.end_width])?;
            }
            return Some(p.vertices.len());
        }
        EntityType::Insert(i)
            if i.normal == Vector3::UNIT_Z
                && !i.has_attributes()
                && !i.is_minsert()
                && !i.is_array()
                && i.view_rep_handle.is_none()
                && !i.block_name.is_empty()
                && i.column_spacing == 0.
                && i.row_spacing == 0. =>
        {
            out.push(6);
            text(out, &i.block_name, utf8)?;
            let a = i.insert_point;
            numbers(out, &[a.x, a.y, a.z, i.x_scale(), i.y_scale(), i.z_scale(), angle(i.rotation)])?;
        }
        _ => return None,
    }
    Some(0)
}

pub(super) fn extract(doc: &mut CadDocument) -> Vec<u8> {
    if doc.version < DxfVersion::AC1015 {
        return Vec::new();
    }
    // The writer recomputes registered class counts from its enumeration.
    // A registered legacy LWPOLYLINE must not disable unrelated primitives.
    let registered =
        ["LINE", "POINT", "ARC", "CIRCLE", "INSERT", "LWPOLYLINE"].map(|name| doc.classes.iter().any(|c| c.dxf_name.eq_ignore_ascii_case(name)));
    let eligible = |e: &EntityType| match e {
        EntityType::Line(_) => !registered[0],
        EntityType::Point(_) => !registered[1],
        EntityType::Arc(_) => !registered[2],
        EntityType::Circle(_) => !registered[3],
        EntityType::Insert(_) => !registered[4],
        EntityType::LwPolyline(_) => !registered[5],
        _ => false,
    };
    let mut excluded = HashSet::new();
    for e in doc.entities() {
        if let EntityType::Hatch(h) = e {
            for p in &h.paths {
                if excluded.len().saturating_add(p.boundary_handles.len()) > MAX_ITEMS {
                    return Vec::new();
                }
                excluded.extend(p.boundary_handles.iter().copied());
            }
        }
    }
    let mut removed = HashSet::new();
    let mut out = MAGIC.to_vec();
    out.extend(0u32.to_le_bytes());
    let mut runs = 0;
    let mut room = MAX_VERTICES;
    for b in doc.block_records.iter() {
        if b.handle.is_null() || b.is_paper_space() || b.flags.is_xref || b.flags.is_xref_overlay || b.flags.is_external || b.name.starts_with("*T") {
            continue;
        }
        let mut anchor = Some(0);
        let mut n = 0usize;
        let mut pos = 0;
        for &h in &b.entity_handles {
            let Some(e) = doc.get_entity(h).filter(|e| !h.is_null() && e.common().handle == h && e.common().owner_handle == b.handle) else {
                anchor = None;
                n = 0;
                continue;
            };
            if let Some(key) = anchor
                && eligible(e)
                && n < MAX_RUN
                && !excluded.contains(&h)
                && removed.len() < MAX_ITEMS
                && (n > 0 || runs < MAX_RUNS)
            {
                let start = out.len();
                if n == 0 {
                    out.extend(u64::to_le_bytes(key));
                    out.extend(b.handle.value().to_le_bytes());
                    out.push(u8::from(b.is_model_space()));
                    pos = out.len();
                    out.extend(0u16.to_le_bytes());
                }
                if let Some(vertices) = encode(e, &mut out, doc.version >= DxfVersion::AC1021, room)
                    && out.len() <= MAX_BYTES
                {
                    if !removed.insert(h) {
                        return Vec::new();
                    }
                    room -= vertices;
                    runs += usize::from(n == 0);
                    n += 1;
                    let Some(count) = out.get_mut(pos..pos + 2) else { return Vec::new() };
                    count.copy_from_slice(&(n as u16).to_le_bytes());
                    continue;
                }
                out.truncate(start);
            }
            // Records with followers are placed as a unit by parse_entities.
            anchor = matches!(
                e,
                EntityType::Line(_)
                    | EntityType::Point(_)
                    | EntityType::Circle(_)
                    | EntityType::Arc(_)
                    | EntityType::Insert(_)
                    | EntityType::Text(_)
                    | EntityType::MText(_)
                    | EntityType::LwPolyline(_)
                    | EntityType::Ellipse(_)
                    | EntityType::Spline(_)
            )
            .then_some(h.value());
            n = 0;
        }
    }
    if removed.is_empty() || doc.block_records.iter().flat_map(|b| &b.entity_handles).filter(|h| removed.contains(*h)).count() != removed.len() {
        return Vec::new();
    }
    let size = out.len() - MAGIC.len() - 4;
    out[MAGIC.len()..][..4].copy_from_slice(&(size as u32).to_le_bytes());
    for b in doc.block_records.iter_mut() {
        b.entity_handles.retain(|h| !removed.contains(h));
    }
    out
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (v, r) = self.0.split_first_chunk()?;
        self.0 = r;
        Some(*v)
    }
    fn byte(&mut self) -> Option<u8> {
        let [b] = self.take()?;
        Some(b)
    }
    fn word(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take()?))
    }
    fn text(&mut self) -> Option<String> {
        let n = usize::from(self.byte()?);
        let (s, r) = self.0.split_at_checked(n)?;
        self.0 = r;
        let s = std::str::from_utf8(s).ok()?;
        super::plain(s).then(|| s.to_owned())
    }
    fn numbers<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut a = [0.; N];
        for x in &mut a {
            *x = f64::from_le_bytes(self.take()?);
            if !x.is_finite() {
                return None;
            }
        }
        Some(a)
    }
    fn item(&mut self, room: &mut usize) -> Option<Item> {
        let handle = self.word()?;
        let layer = self.text()?;
        let linetype = self.text()?;
        let color = u32::from_le_bytes(self.take()?);
        let weight = i16::from_le_bytes(self.take()?);
        let [scale] = self.numbers()?;
        if handle == 0 || scale <= 0. || !matches!(color,0..=256|0x1000000..=0x1ffffff) {
            return None;
        }
        let shape = match self.byte()? {
            1 => Primitive::Line(self.numbers()?),
            2 => Primitive::Point(self.numbers()?),
            3 => {
                let a: [f64; 4] = self.numbers()?;
                if a[3] <= 0. {
                    return None;
                }
                Primitive::Circle(a)
            }
            4 => {
                let a: [f64; 6] = self.numbers()?;
                if a[3] <= 0. {
                    return None;
                }
                Primitive::Arc(a)
            }
            5 => {
                let flags = self.byte()?;
                let [width, elevation] = self.numbers()?;
                let n = usize::from(u16::from_le_bytes(self.take()?));
                if flags > 3 || n < 2 || self.0.len() < n * 40 {
                    return None;
                }
                *room = room.checked_sub(n)?;
                let mut vertices = Vec::new();
                vertices.try_reserve_exact(n).ok()?;
                for _ in 0..n {
                    vertices.push(self.numbers()?);
                }
                Primitive::Polyline { flags, width, elevation, vertices }
            }
            6 => {
                let block = self.text()?;
                if block.is_empty() {
                    return None;
                }
                Primitive::Insert { block, transform: self.numbers()? }
            }
            _ => return None,
        };
        Some(Item { handle, layer, linetype, color, weight, scale, shape })
    }
    fn runs(mut self) -> Option<Vec<Run>> {
        let mut runs = Vec::new();
        let mut remaining = MAX_ITEMS;
        let mut room = MAX_VERTICES;
        while !self.0.is_empty() {
            let anchor = self.word()?;
            let owner = self.word()?;
            let model = self.byte()?;
            let n = usize::from(u16::from_le_bytes(self.take()?));
            if owner == 0 || model > 1 || !(1..=MAX_RUN).contains(&n) || runs.len() >= MAX_RUNS || self.0.len() < n * 49 {
                return None;
            }
            remaining = remaining.checked_sub(n)?;
            let mut items = Vec::new();
            items.try_reserve_exact(n).ok()?;
            for _ in 0..n {
                items.push(self.item(&mut room)?);
            }
            runs.push(Run { anchor, owner, model: model != 0, items });
        }
        Some(runs)
    }
}
pub fn split_runs(bytes: &[u8]) -> Result<(&[u8], Vec<Run>), String> {
    let Some(rest) = bytes.strip_prefix(MAGIC) else { return Ok((bytes, Vec::new())) };
    let (size, rest) = rest.split_first_chunk::<4>().ok_or(INVALID)?;
    let (data, tail) = rest.split_at_checked(u32::from_le_bytes(*size) as usize).ok_or(INVALID)?;
    if data.is_empty() || data.len() > MAX_BYTES || tail.is_empty() {
        return Err(INVALID.into());
    }
    Ok((tail, Reader(data).runs().ok_or(INVALID)?))
}
