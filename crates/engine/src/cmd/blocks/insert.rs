//! INSERT and MINSERT: placement, attribute instantiation and JSON execution.
mod attributes;
mod interactive;

use super::{attedit, attribs, insert_file};
use crate::cmd::helpers::v3;
use crate::cmd::{bad, bool_or, f64_or, find_command, point_param, point_req, point_value, str_param};
use crate::{EngineError, Result, Session};
use cadcraft_doc::{Block, EntityKind, Handle, Insert};
use cadcraft_geom::{Vec2, Vec3};
pub(super) use interactive::InsertM;
use serde_json::{Value, json};

/// MINSERT's rectangular array of a block reference: rows and columns, and the distances between
/// them along the reference's rotated axes (not scaled with it). One row and one column is a plain
/// reference.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    rows: u32,
    cols: u32,
    row_spacing: f64,
    col_spacing: f64,
}

impl Grid {
    const ONE: Grid = Grid { rows: 1, cols: 1, row_spacing: 0.0, col_spacing: 0.0 };
    /// The most rows or columns MINSERT takes, as AutoCAD 2024 asks for them.
    const MAX: u32 = 32767;

    /// A distance is kept only along an axis with more than one copy: AutoCAD 2024 asks for no
    /// other and stores 0 for it (one row of three columns: 44 = 20, 45 = 0).
    fn new(rows: u32, cols: u32, row_spacing: f64, col_spacing: f64) -> Grid {
        Grid { rows, cols, row_spacing: if rows > 1 { row_spacing } else { 0.0 }, col_spacing: if cols > 1 { col_spacing } else { 0.0 } }
    }
}

/// The same placement creates the interactive preview and the committed reference.
struct Placement {
    at: Vec2,
    scale: Vec3,
    rotation: f64,
    base: Option<Vec2>,
    grid: Grid,
}

impl Placement {
    /// Programmatic insertion uses X for Z. Interactive XYZ can specify Z separately.
    fn planar(at: Vec2, scale: Vec2, rotation: f64, base: Option<Vec2>, grid: Grid) -> Self {
        Self { at, scale: Vec3::new(scale.x, scale.y, scale.x), rotation, base, grid }
    }

    /// A custom base (in block coordinates) lands on `at` instead of the block's own base.
    fn reference(self, blk: &Block) -> Insert {
        let Self { at, scale, rotation, base, grid } = self;
        let mut ins = Insert {
            block: blk.name.clone(),
            insert: v3(at),
            scale,
            rotation,
            attribs: Vec::new(),
            cols: grid.cols,
            rows: grid.rows,
            col_spacing: grid.col_spacing,
            row_spacing: grid.row_spacing,
            clip: None,
        };
        if let Some(b) = base {
            let landed = ins.transform(blk.base.xy()).apply(b);
            ins.insert = v3(at + (at - landed));
        }
        ins
    }
}

/// Insert a block reference, filling attributes from `values` (else their defaults).
pub(crate) fn insert(s: &mut Session, name: &str, at: Vec2, scale: f64, rotation: f64, values: &serde_json::Map<String, Value>) -> Result<Handle> {
    insert_with(s, name, at, Vec2::new(scale, scale), rotation, None, values)
}

/// Insert with separate X/Y scale factors and an optional base point.
pub(crate) fn insert_with(
    s: &mut Session,
    name: &str,
    at: Vec2,
    scale: Vec2,
    rotation: f64,
    base: Option<Vec2>,
    values: &serde_json::Map<String, Value>,
) -> Result<Handle> {
    place(s, name, Placement::planar(at, scale, rotation, base, Grid::ONE), values)
}

/// An array has one set of attributes, regardless of its number of rows or columns.
fn place(s: &mut Session, name: &str, placement: Placement, values: &serde_json::Map<String, Value>) -> Result<Handle> {
    let blk = s.doc()?.block(name).cloned().ok_or_else(|| EngineError::Other(format!("Block \"{name}\" not found.")))?;
    let mut ins = placement.reference(&blk);
    let m = ins.transform(blk.base.xy());
    for e in blk.entities.iter() {
        if let EntityKind::AttDef(ad) = &e.kind {
            if ad.constant {
                continue;
            }
            ins.attribs.push(attribs::reference_attribute(ad, &m, attedit::value_for(values, &ad.tag)));
        }
    }
    s.add_entity(EntityKind::Insert(ins))
}

pub(super) fn run_insert(s: &mut Session, p: &Value) -> Result<Value> {
    insert_json(s, p, "insert", Grid::ONE)
}

/// MINSERT's JSON form: INSERT's parameters and the grid.
pub(super) fn run_minsert(s: &mut Session, p: &Value) -> Result<Value> {
    // A whole number, as the array commands' JSON counts are: 2.0 and 1e2 are refused too.
    let count = |key: &str| -> Result<u32> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(1),
            Some(v) => v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| (1..=Grid::MAX).contains(n))
                .ok_or_else(|| bad("minsert", format!("`{key}` must be an integer between 1 and {}", Grid::MAX))),
        }
    };
    // A distance given must be a number: `"15"` is refused, not taken as 0.
    let spacing = |key: &str| -> Result<f64> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(0.0),
            Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad("minsert", format!("`{key}` must be a number"))),
        }
    };
    let grid = Grid::new(count("rows")?, count("columns")?, spacing("rowSpacing")?, spacing("columnSpacing")?);
    insert_json(s, p, "minsert", grid)
}

/// The X/Y scale factors of a JSON `scale` (a number or [x, y]).
pub(super) fn scale_param(cmd: &str, p: &Value) -> Result<Vec2> {
    let scale = match p.get("scale") {
        Some(v) if v.is_array() => point_value(v).ok_or_else(|| bad(cmd, "`scale` must be a number or [x, y]"))?,
        _ => {
            let f = f64_or(p, "scale", 1.0);
            Vec2::new(f, f)
        }
    };
    if scale.x == 0.0 || scale.y == 0.0 || !scale.x.is_finite() || !scale.y.is_finite() {
        return Err(bad(cmd, if cmd == "xattach" { "scale must be a non-zero number" } else { "scale cannot be 0" }));
    }
    Ok(scale)
}

/// Validate the placement before reading a file or replacing an existing definition.
fn insert_json(s: &mut Session, p: &Value, cmd: &str, grid: Grid) -> Result<Value> {
    let path = str_param(p, "file");
    let raw = str_param(p, "name").map(str::trim);
    let star = raw.and_then(|name| name.strip_prefix('*'));
    let name = star.map(str::trim).or(raw);
    let name = match path {
        Some(path) => name.filter(|n| !n.is_empty()).map(str::to_owned).unwrap_or_else(|| insert_file::stem(path)),
        None => name.ok_or_else(|| bad(cmd, "`name` is required"))?.to_owned(),
    };
    let at = point_req(cmd, p, "at")?;
    let scale = scale_param(cmd, p)?;
    let rot = f64_or(p, "rotation", 0.0).to_radians();
    let placement = Placement::planar(at, scale, rot, point_param(p, "basePoint"), grid);
    let empty = serde_json::Map::new();
    let vals = p.get("attribs").and_then(Value::as_object).unwrap_or(&empty);
    let explode = cmd == "insert" && (star.is_some() || bool_or(p, "explode", false));
    let finish = |s: &mut Session, name: &str| {
        let h = place(s, name, placement, vals)?;
        if explode {
            // Use the command body, not `execute`: INSERT records one undo step.
            let spec = find_command("explode").ok_or_else(|| EngineError::UnknownCommand("explode".into()))?;
            return (spec.run)(s, &json!({ "handles": [h.hex()] }));
        }
        Ok(attedit::with_unknown_tags(s, h, vals, json!({ "handle": h.hex() })))
    };
    let Some(path) = path else { return finish(s, &name) };
    let src = insert_file::read_drawing(path)?;
    let before = s.state()?.doc.clone();
    let name = insert_file::define_from(s, &src, &name, false)?;
    // A refusal after definition must not leave the imported tables or a replacement block.
    let result = finish(s, &name);
    if result.is_err() {
        s.state_mut()?.restore_drawing(before);
    }
    result
}
