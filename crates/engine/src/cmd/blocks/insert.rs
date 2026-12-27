//! INSERT and MINSERT placement, including per-definition attribute values.
mod attributes;
mod interactive;
use super::{attedit, insert_file};
use crate::cmd::{bad, bool_or, f64_or, find_command, helpers::v3, point_param, point_req, point_value, str_param};
use crate::{EngineError, Result, Session};
pub(super) use attributes::AttAsk;
use cadcraft_doc::{Attrib, Block, EntityKind, Handle, Insert};
use cadcraft_geom::{Vec2, Vec3};
pub(super) use interactive::{InsStage, InsertM, nonzero};
use serde_json::{Value, json};
pub(crate) fn insert(s: &mut Session, name: &str, at: Vec2, scale: f64, rotation: f64, values: &serde_json::Map<String, Value>) -> Result<Handle> {
    insert_with(s, name, at, Vec2::new(scale, scale), rotation, None, values)
}

/// The block reference INSERT places: X/Y/Z scale factors, and an optional base point (in block
/// coordinates) that lands on `at` instead of the block's own base point.
fn insert_entity(blk: &Block, at: Vec2, scale: Vec3, rotation: f64, base: Option<Vec2>) -> Insert {
    let mut ins = Insert {
        block: blk.name.clone(),
        insert: v3(at),
        scale,
        rotation,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    if let Some(b) = base {
        let landed = ins.transform(blk.base.xy()).apply(b);
        ins.insert = v3(at + (at - landed));
    }
    ins
}

/// MINSERT's rectangular array of a block reference: rows and columns, and the distances between
/// them along the reference's rotated axes (not scaled with it). One row and one column is a plain
/// reference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Grid {
    rows: u32,
    cols: u32,
    row_spacing: f64,
    col_spacing: f64,
}

impl Grid {
    pub(super) const ONE: Grid = Grid { rows: 1, cols: 1, row_spacing: 0.0, col_spacing: 0.0 };
    /// The most rows or columns MINSERT takes, as AutoCAD 2024 asks for them.
    const MAX: u32 = 32767;

    /// A distance is kept only along an axis with more than one copy: AutoCAD 2024 asks for no
    /// other and stores 0 for it (one row of three columns: 44 = 20, 45 = 0).
    fn new(rows: u32, cols: u32, row_spacing: f64, col_spacing: f64) -> Grid {
        Grid { rows, cols, row_spacing: if rows > 1 { row_spacing } else { 0.0 }, col_spacing: if cols > 1 { col_spacing } else { 0.0 } }
    }

    fn apply(self, ins: &mut Insert) {
        (ins.rows, ins.cols, ins.row_spacing, ins.col_spacing) = (self.rows, self.cols, self.row_spacing, self.col_spacing);
    }
}

/// [`insert`] with separate X/Y scale factors (Z as X) and an optional base point (see
/// [`insert_entity`]).
pub(crate) fn insert_with(
    s: &mut Session,
    name: &str,
    at: Vec2,
    scale: Vec2,
    rotation: f64,
    base: Option<Vec2>,
    values: &serde_json::Map<String, Value>,
) -> Result<Handle> {
    insert_scaled(s, name, at, Vec3::new(scale.x, scale.y, scale.x), rotation, base, &|_, ad| attedit::value_for(values, &ad.tag), Grid::ONE)
}

/// [`insert_with`] with a Z scale factor of its own, and MINSERT's grid. A grid has the one set
/// of attributes (AutoCAD 2024 asks for their values once). `value` gives an attribute's value
/// from its definition and the definition's place among the block's objects (two definitions
/// can share a tag); `None` keeps the definition's default.
#[allow(clippy::too_many_arguments)]
fn insert_scaled(
    s: &mut Session,
    name: &str,
    at: Vec2,
    scale: Vec3,
    rotation: f64,
    base: Option<Vec2>,
    value: &dyn Fn(usize, &Attrib) -> Option<String>,
    grid: Grid,
) -> Result<Handle> {
    let blk = s.doc()?.block(name).filter(|b| b.name != crate::blockedit::OUTSIDE).cloned();
    let blk = blk.ok_or_else(|| EngineError::Other(format!("Block \"{name}\" not found.")))?;
    s.add_entity(EntityKind::Insert(new_reference(&blk, at, scale, rotation, base, value, grid)))
}

/// The reference [`insert_scaled`] adds.
pub(super) fn new_reference(
    blk: &Block,
    at: Vec2,
    scale: Vec3,
    rotation: f64,
    base: Option<Vec2>,
    value: &dyn Fn(usize, &Attrib) -> Option<String>,
    grid: Grid,
) -> Insert {
    let mut ins = insert_entity(blk, at, scale, rotation, base);
    grid.apply(&mut ins);
    let m = ins.transform(blk.base.xy());
    for (i, e) in blk.entities.iter().enumerate() {
        if let EntityKind::AttDef(ad) = &e.kind {
            if ad.constant {
                continue;
            }
            let mut t = ad.text.clone();
            let mut k = EntityKind::Text(t.clone());
            k.transform(&m);
            if let EntityKind::Text(tt) = k {
                t = tt;
            }
            t.value = value(i, ad).unwrap_or_else(|| ad.text.value.clone());
            ins.attribs.push(Attrib {
                tag: ad.tag.clone(),
                text: t,
                invisible: ad.invisible,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline: ad.multiline.as_ref().map(|ml| ml.transformed(&m)),
                modes: ad.modes.for_reference(),
            });
        }
    }
    ins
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

/// INSERT's and MINSERT's JSON form.
fn insert_json(s: &mut Session, p: &Value, cmd: &str, grid: Grid) -> Result<Value> {
    let at = point_req(cmd, p, "at")?;
    let scale = scale_param(cmd, p)?;
    let before = if str_param(p, "file").is_some() { Some(s.state()?.doc.clone()) } else { None };
    let result = (|| {
        let (p, cleared) = insert_file::json_params(s, p)?;
        let p = &p;
        let name = str_param(p, "name").ok_or_else(|| bad(cmd, "`name` is required"))?.to_string();
        let rot = f64_or(p, "rotation", 0.0).to_radians();
        let vals = p.get("attribs").and_then(Value::as_object).cloned().unwrap_or_default();
        let h = insert_scaled(s, &name, at, scale, rot, point_param(p, "basePoint"), &|_, ad| attedit::value_for(&vals, &ad.tag), grid)?;
        if cmd == "insert" && bool_or(p, "explode", false) {
            // The EXPLODE command body, not `execute`: INSERT records the one undo step.
            let explode = find_command("explode").ok_or_else(|| EngineError::UnknownCommand("explode".into()))?;
            return (explode.run)(s, &json!({ "handles": [h.hex()] })).map(|r| with_cleared(r, cleared));
        }
        Ok(with_cleared(attedit::with_unknown_tags(s, h, &vals, json!({ "handle": h.hex() })), cleared))
    })();
    if result.is_err()
        && let Some(before) = before
    {
        s.state_mut()?.restore_drawing(before);
    }
    result
}

/// `scale`: one factor, or [x, y] for different X and Y scale factors.
pub(super) fn scale_param(cmd: &str, p: &Value) -> Result<Vec3> {
    let scale = match p.get("scale") {
        Some(v) if v.is_array() => point_value(v).ok_or_else(|| bad(cmd, "`scale` must be a number or [x, y]"))?,
        _ => {
            let f = f64_or(p, "scale", 1.0);
            Vec2::new(f, f)
        }
    };
    if scale.x == 0.0 || scale.y == 0.0 {
        return Err(bad(cmd, "scale cannot be 0"));
    }
    Ok(Vec3::new(scale.x, scale.y, scale.x))
}

/// A result of INSERT of a file with `clearedReferences`, as IMPORT reports it: how many links in
/// the file's blocks' extension dictionaries pointed at objects that were not copied.
fn with_cleared(mut r: Value, cleared: Option<usize>) -> Value {
    if let (Some(n), Some(o)) = (cleared, r.as_object_mut()) {
        o.insert("clearedReferences".into(), json!(n));
    }
    r
}
