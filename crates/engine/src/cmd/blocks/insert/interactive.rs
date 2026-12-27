use super::{AttAsk, Grid, insert_entity, insert_file, insert_scaled};
use crate::cmd::machines::number;
use crate::{Accept, AttribAsk, AttribEntry, EngineError, Input, Interactive, Origin, Prompt, Result, Session, Step};
use cadcraft_doc::{Attrib, Block, EntityKind, Insert};
use cadcraft_geom::{Vec2, Vec3};
/// Where the command-line INSERT is in its prompt sequence.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::cmd::blocks) enum InsStage {
    #[default]
    Name,
    /// A file whose block already exists: redefine it from the file?
    Redefine,
    Point,
    /// Basepoint: a new base point, picked on the block dropped where it was (at the cursor).
    BasePoint,
    /// Scale preset before the insertion point.
    PresetScale,
    /// X, Y or Z scale preset (0, 1, 2) before the insertion point: that axis alone.
    PresetAxis(usize),
    /// Rotate preset before the insertion point.
    PresetRotation,
    XScale,
    Corner,
    YScale,
    /// XYZ: the Z scale factor, after X and Y.
    ZScale,
    Rotation,
    /// MINSERT: the number of rows, then of columns.
    Rows,
    Cols,
    /// MINSERT: the distance between rows, or a unit cell's first corner.
    RowSpacing,
    /// MINSERT: the unit cell's opposite corner (its width between columns, its height between
    /// rows).
    Cell(Vec2),
    ColSpacing,
    /// The second of two points a preset or the column spacing takes after a point (AutoCAD 2024
    /// asks "Specify second point:"), from the first.
    Second(TwoPoints, Vec2),
    Attribs,
    /// A Verify attribute asked again.
    Verify,
}

/// What two points give: a preset scale factor (all axes, or one) or the column spacing by their
/// distance, the preset rotation by their direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::cmd::blocks) enum TwoPoints {
    Scale,
    Axis(usize),
    Rotation,
    ColSpacing,
}

// AutoCAD 2024's messages at INSERT's and MINSERT's scale, rotation and spacing prompts (measured):
// a scale factor of 0; anything else that isn't a number where two points give a distance or an
// angle, where a point gives the distance from the insertion point, and where only a number does.
const NONZERO: &str = "Value must be nonzero.";
/// Exploded INSERT's scale factor, which must be positive.
const POSITIVE: &str = "Value must be positive and nonzero.";
const TWO_POINTS: &str = "Requires numeric distance or two points.";
const ANGLE_TWO_POINTS: &str = "Requires valid numeric angle or two points.";
const SECOND_POINT: &str = "Requires numeric distance or second point.";
const NUMERIC: &str = "Requires numeric value.";

#[derive(Default)]
pub(in crate::cmd::blocks) struct InsertM {
    /// Collect insertion answers for ROOMTAG, which places the reference and its link together.
    pub(in crate::cmd::blocks) collect_only: bool,
    pub(in crate::cmd::blocks) stage: InsStage,
    pub(in crate::cmd::blocks) name: Option<String>,
    pub(in crate::cmd::blocks) at: Option<Vec2>,
    pub(in crate::cmd::blocks) base: Option<Vec2>,
    pub(in crate::cmd::blocks) x_scale: Option<f64>,
    pub(in crate::cmd::blocks) scale: Option<Vec2>,
    /// The Z scale factor when given (a preset or XYZ); otherwise the X factor's size. AutoCAD
    /// keeps a Z factor typed at XYZ's Z prompt as given, and stores the size of any other.
    pub(in crate::cmd::blocks) z_scale: Option<f64>,
    /// X/Y/Z presets given so far.
    pub(in crate::cmd::blocks) axes: [Option<f64>; 3],
    /// XYZ at the X scale prompt: X, Y and Z are asked in turn.
    pub(in crate::cmd::blocks) xyz: bool,
    /// Where the block was dropped to pick a Basepoint on it.
    pub(in crate::cmd::blocks) dropped: Option<Vec2>,
    pub(in crate::cmd::blocks) rotation: Option<f64>,
    /// The attributes asked for, in the block's order, each with its answer.
    pub(in crate::cmd::blocks) attdefs: Vec<AttAsk>,
    /// How many of `attdefs` have their value.
    pub(in crate::cmd::blocks) asked: usize,
    /// ATTDIA 1 and a person started the command: the values are asked for in the Edit
    /// Attributes dialog. A script, LISP routine or JSON call that opened INSERT has nobody to
    /// answer a dialog, so it asks at the command line, even after the program is done.
    pub(in crate::cmd::blocks) dialog: bool,
    /// A person started this command ([`Session::command_origin`]), fixed for its whole life:
    /// only then may ATTDIA 1 open the dialog.
    pub(in crate::cmd::blocks) person: bool,
    /// Verify attributes asked again so far.
    pub(in crate::cmd::blocks) verified: usize,
    /// `*name`: insert the block's objects (one uniform scale factor, no attribute values).
    pub(in crate::cmd::blocks) explode: bool,
    /// The file waiting for the Redefine answer.
    pub(in crate::cmd::blocks) file: Option<insert_file::FileRef>,
    /// MINSERT: after the rotation, the grid's rows and columns and the distances between them.
    pub(in crate::cmd::blocks) minsert: bool,
    pub(in crate::cmd::blocks) rows: Option<u32>,
    pub(in crate::cmd::blocks) cols: Option<u32>,
    pub(in crate::cmd::blocks) row_spacing: Option<f64>,
    pub(in crate::cmd::blocks) col_spacing: Option<f64>,
}

impl InsertM {
    pub(in crate::cmd::blocks) fn single(s: &Session) -> Self {
        Self { person: s.command_origin() == Origin::Person, ..Default::default() }
    }
    pub(in crate::cmd::blocks) fn multiple(s: &Session) -> Self {
        Self { minsert: true, ..Self::single(s) }
    }
    pub(in crate::cmd::blocks) fn for_xref(name: String) -> Self {
        Self { name: Some(name), stage: InsStage::Point, ..Default::default() }
    }

    /// After the insertion point or a scale/rotation answer: the next prompt still needed.
    fn advance(&mut self, s: &mut Session) -> Result<Step> {
        self.stage = if self.scale.is_none() {
            if self.explode { InsStage::PresetScale } else { InsStage::XScale }
        } else if self.rotation.is_none() {
            InsStage::Rotation
        } else if let Some(g) = self.grid_stage() {
            g
        } else {
            InsStage::Attribs
        };
        if self.stage == InsStage::Attribs && self.asked == 0 && !self.attdefs.is_empty() {
            s.echo("Enter attribute values");
        }
        // Then the Verify attributes are asked again, with the values typed.
        if self.stage == InsStage::Attribs && self.asked >= self.attdefs.len() && self.verified < self.verifying().len() {
            if self.verified == 0 {
                s.echo("Verify attribute values");
            }
            self.stage = InsStage::Verify;
            return Ok(Step::Continue);
        }
        if self.stage == InsStage::Attribs && self.asked >= self.attdefs.len() && self.collect_only {
            return Ok(Step::Done);
        }
        if self.stage == InsStage::Attribs
            && self.asked >= self.attdefs.len()
            && let (Some(n), Some(a), Some(sc), Some(r)) = (self.name.clone(), self.at, self.scale, self.rotation)
        {
            // The answers belong to the definitions they were asked for. A block redefined since
            // (a JSON `block` call while INSERT asks) may hold others at those places: insert
            // nothing rather than give its attributes answers meant for other definitions.
            let now = s.doc()?.block(&n).map(|b| AttAsk::of(b)).unwrap_or_default();
            if !(self.attdefs.is_empty() || now.len() == self.attdefs.len() && now.iter().zip(&self.attdefs).all(|(a, b)| a.same_as(b))) {
                s.echo(format!("Block \"{n}\" was redefined while its attribute values were asked for; nothing was inserted."));
                return Ok(Step::Cancel);
            }
            let asked = &self.attdefs;
            let by_def = |i: usize, _: &Attrib| asked.iter().find(|a| a.def == i).and_then(|a| a.value.clone());
            let h = insert_scaled(s, &n, a, self.scale3(sc), r, self.base, &by_def, self.grid())?;
            if self.explode {
                insert_file::explode_insert(s, h)?;
            }
            // Written here, not when the name is given: a cancelled INSERT leaves the drawing as
            // it was, so it takes no undo step that would undo nothing visible.
            s.doc_mut()?.header.set_str("INSNAME", &n);
            return Ok(Step::Done);
        }
        Ok(Step::Continue)
    }

    /// MINSERT's next grid prompt, if any is left (as AutoCAD 2024 asks them): the rows, the
    /// columns, then the distance between rows when there is more than one row and between
    /// columns when there is more than one column. A unit cell gives both distances.
    fn grid_stage(&self) -> Option<InsStage> {
        if !self.minsert {
            return None;
        }
        let (Some(rows), Some(cols)) = (self.rows, self.cols) else {
            return Some(if self.rows.is_none() { InsStage::Rows } else { InsStage::Cols });
        };
        if rows > 1 && self.row_spacing.is_none() {
            Some(InsStage::RowSpacing)
        } else if cols > 1 && self.col_spacing.is_none() {
            Some(InsStage::ColSpacing)
        } else {
            None
        }
    }

    /// The reference of `b` the preview draws with the cursor at `c`.
    pub(in crate::cmd::blocks) fn reference_at(&self, b: &Block, c: Vec2) -> Insert {
        // Picking a new base point: the block sits at its definition position.
        if self.stage == InsStage::BasePoint {
            return insert_entity(b, self.dropped.unwrap_or(b.base.xy()), Vec3::new(1.0, 1.0, 1.0), 0.0, None);
        }
        let at = self.at.unwrap_or(c);
        let scale = self.scale.unwrap_or_else(|| match (self.stage, self.x_scale) {
            (InsStage::XScale | InsStage::Corner, _) => Self::corner(at, c).unwrap_or(Vec2::new(1.0, 1.0)),
            (_, Some(x)) => Vec2::new(x, x),
            _ => Vec2::new(1.0, 1.0),
        });
        let rot = self.rotation.unwrap_or(if self.stage == InsStage::Rotation { at.angle_to(c) } else { 0.0 });
        let mut ins = insert_entity(b, at, self.scale3(scale), rot, self.base);
        self.grid().apply(&mut ins);
        ins
    }

    /// The grid answered so far (one copy for INSERT).
    fn grid(&self) -> Grid {
        Grid::new(self.rows.unwrap_or(1), self.cols.unwrap_or(1), self.row_spacing.unwrap_or(0.0), self.col_spacing.unwrap_or(0.0))
    }

    /// The Verify attributes asked for.
    fn verifying(&self) -> Vec<&AttAsk> {
        self.attdefs.iter().filter(|a| a.verify).collect()
    }

    /// The Verify attribute asked again now.
    fn verifying_now(&mut self) -> Option<&mut AttAsk> {
        self.attdefs.iter_mut().filter(|a| a.verify).nth(self.verified)
    }

    /// Block `name` chosen: collect its attribute prompts and ask for the insertion point. Constant
    /// and Preset attributes take their values without asking, and so do all of them with ATTREQ 0.
    fn choose(&mut self, s: &mut Session, name: &str) -> Result<()> {
        let Some(b) = s.doc()?.block(name).cloned() else {
            s.echo(format!("Block \"{name}\" not found."));
            return Ok(());
        };
        // A program cannot click the dialog: it asks at the command line, as ATTDIA 0 does.
        self.dialog = s.settings.attdia && self.person;
        self.attdefs = if self.explode || !s.settings.attreq { Vec::new() } else { AttAsk::of(&b) };
        self.asked = 0;
        self.name = Some(b.name.clone());
        self.stage = InsStage::Point;
        Ok(())
    }

    /// Define the block from a file, then choose it; a file that can't be read is reported. The
    /// definition comes before the insertion point and stays when INSERT is then cancelled, as in
    /// AutoCAD 2027.
    fn choose_file(&mut self, s: &mut Session, f: &insert_file::FileRef) -> Result<()> {
        match f.define(s, self.explode) {
            // The removed links, if any, are told on the command line.
            Ok((name, _)) => self.choose(s, &name),
            Err(e) => {
                s.echo(e.to_string());
                Ok(())
            }
        }
    }

    /// X/Y scale factors with Z: as given, else the X factor's size (AutoCAD 2024: X -1 with Y
    /// as X stores Z +1).
    /// X and Y from a corner: XYZ still asks Z, which defaults to the size of X.
    fn corner_scale(&mut self, s: &mut Session, sc: Vec2) -> Result<Step> {
        self.scale = Some(sc);
        if self.xyz {
            self.x_scale = Some(sc.x);
            self.stage = InsStage::ZScale;
            return Ok(Step::Continue);
        }
        self.advance(s)
    }

    fn scale3(&self, sc: Vec2) -> Vec3 {
        Vec3::new(sc.x, sc.y, self.z_scale.unwrap_or(sc.x.abs()))
    }

    /// Scale factors from an opposite corner: the X and Y distances from the insertion point.
    fn corner(a: Vec2, p: Vec2) -> Result<Vec2> {
        let d = p - a;
        if d.x.abs() < 1e-12 || d.y.abs() < 1e-12 {
            return Err(EngineError::Other("The corner must not be level with the insertion point.".into()));
        }
        Ok(d)
    }

    /// The Scale preset `f` for every axis.
    fn preset_scale(&mut self, s: &mut Session, f: f64) -> Result<Step> {
        self.scale = Some(Vec2::new(f, f));
        self.z_scale = Some(f.abs());
        // An axis preset after it changes that axis alone (Scale -3 then X 2: 2/-3/3).
        self.axes = [Some(f), Some(f), Some(f.abs())];
        // Exploded insertion asks its one scale factor after the insertion point.
        if self.at.is_some() {
            return self.advance(s);
        }
        self.stage = InsStage::Point;
        Ok(Step::Continue)
    }

    /// One axis preset: the others are 1, and no scale factors are asked after the point.
    fn preset_axis(&mut self, ax: usize, f: f64) -> Result<Step> {
        if let Some(a) = self.axes.get_mut(ax) {
            *a = Some(f);
        }
        let [x, y, z] = self.axes.map(|a| a.unwrap_or(1.0));
        self.scale = Some(Vec2::new(x, y));
        self.z_scale = Some(z.abs());
        self.stage = InsStage::Point;
        Ok(Step::Continue)
    }

    fn preset_rotation(&mut self, r: f64) -> Result<Step> {
        self.rotation = Some(r);
        self.stage = InsStage::Point;
        Ok(Step::Continue)
    }

    /// The second of two points (AutoCAD 2024, measured): their distance is a preset scale factor
    /// (0 refused) or the column spacing (0 taken), their direction the preset rotation. Enter
    /// keeps a preset's default and is refused for the spacing, as anything else is; a refusal asks
    /// the first prompt again.
    fn second_point(&mut self, s: &mut Session, what: TwoPoints, a: Vec2, i: Input) -> Result<Step> {
        let (first, refused) = match what {
            TwoPoints::Scale => (InsStage::PresetScale, TWO_POINTS),
            TwoPoints::Axis(ax) => (InsStage::PresetAxis(ax), TWO_POINTS),
            TwoPoints::Rotation => (InsStage::PresetRotation, ANGLE_TWO_POINTS),
            TwoPoints::ColSpacing => (InsStage::ColSpacing, TWO_POINTS),
        };
        self.stage = first;
        match (what, i) {
            (TwoPoints::ColSpacing, Input::Point(b)) => {
                self.col_spacing = Some(a.dist(b));
                self.advance(s)
            }
            (TwoPoints::Rotation, Input::Point(b)) => self.preset_rotation(a.angle_to(b)),
            (TwoPoints::Rotation, Input::Enter) => self.preset_rotation(0.0),
            (TwoPoints::Scale | TwoPoints::Axis(_), Input::Point(b)) if a.dist(b) == 0.0 => Err(EngineError::Other(NONZERO.into())),
            (TwoPoints::Scale, Input::Point(b)) => self.preset_scale(s, a.dist(b)),
            (TwoPoints::Scale, Input::Enter) => self.preset_scale(s, 1.0),
            (TwoPoints::Axis(ax), Input::Point(b)) => self.preset_axis(ax, a.dist(b)),
            (TwoPoints::Axis(ax), Input::Enter) => self.preset_axis(ax, 1.0),
            _ => Err(EngineError::Other(refused.into())),
        }
    }
}

/// A distance typed at MINSERT's grid prompts: any finite number, negative or 0 too.
fn distance(t: &str) -> Result<f64> {
    number(t).filter(|v| v.is_finite()).ok_or_else(|| EngineError::Other("Requires a distance.".into()))
}

/// A scale factor typed at `t`: 0 gets AutoCAD 2024's "Value must be nonzero.", anything that
/// isn't a number the prompt's own message.
pub(in crate::cmd::blocks) fn nonzero(t: &str, not_a_number: &str) -> Result<f64> {
    let v = number(t).ok_or_else(|| EngineError::Other(not_a_number.into()))?;
    if v == 0.0 {
        return Err(EngineError::Other(NONZERO.into()));
    }
    Ok(v)
}

impl Interactive for InsertM {
    fn name(&self) -> &'static str {
        if self.minsert { "MINSERT" } else { "INSERT" }
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let at = self.at.unwrap_or_default();
        match self.stage {
            InsStage::Name => {
                let last = s.doc().map(|d| d.header.str("INSNAME", "")).unwrap_or_default();
                let p = Prompt::new("Enter block name", Accept::TEXT).kw(&["?"]);
                if last.is_empty() { p } else { p.default(last) }
            }
            InsStage::Redefine => {
                let name = self.file.as_ref().map(|f| f.name.clone()).unwrap_or_default();
                Prompt::new(format!("Block \"{name}\" already exists. Redefine it?"), crate::cmd::curves::KW).kw(&["Yes", "No"]).default("N")
            }
            InsStage::Point => Prompt::new("Specify insertion point", Accept::POINT).kw(&["Basepoint", "Scale", "X", "Y", "Z", "Rotate"]),
            InsStage::BasePoint => Prompt::new("Specify base point", Accept::POINT),
            // Exploded, after the insertion point, it takes a number only.
            InsStage::PresetScale if self.at.is_some() => Prompt::new("Specify scale factor for XYZ axes", Accept::NUMBER).default("1"),
            InsStage::PresetScale if self.collect_only => {
                Prompt::new("Specify scale factor for XYZ axes", Accept::POINT_OR_NUMBER).default(self.scale.map_or(1.0, |v| v.x).to_string())
            }
            InsStage::PresetScale => Prompt::new("Specify scale factor for XYZ axes", Accept::POINT_OR_NUMBER).default("1"),
            InsStage::PresetAxis(i) => {
                Prompt::new(format!("Specify {} scale factor", ["X", "Y", "Z"][i.min(2)]), Accept::POINT_OR_NUMBER).default("1")
            }
            // Typed text is read as before (`<<45` the angle, not an override for a point); a point
            // still comes from a click or LISP.
            InsStage::PresetRotation => Prompt::new("Specify rotation angle", Accept::NUMBER).default("0"),
            // Text is read here, not taken as a distance along the rubber band: the core console
            // refuses 5 at this prompt (measured).
            InsStage::Second(_, a) => Prompt::new("Specify second point", Accept::POINT_OR_NUMBER).base(a),
            InsStage::XScale if self.xyz => Prompt::new("Specify X scale factor", Accept::POINT_OR_NUMBER).kw(&["Corner"]).default("1").base(at),
            InsStage::XScale => {
                Prompt::new("Enter X scale factor, specify opposite corner", Accept::POINT_OR_NUMBER).kw(&["Corner", "XYZ"]).default("1").base(at)
            }
            InsStage::Corner => Prompt::new("Specify opposite corner", Accept::POINT).base(at),
            InsStage::YScale => Prompt::new("Enter Y scale factor", Accept::NUMBER).default("use X scale factor"),
            InsStage::ZScale => Prompt::new("Specify Z scale factor or", Accept::POINT_OR_NUMBER).default("use X scale factor").base(at),
            InsStage::Rotation => Prompt::new("Specify rotation angle", Accept::POINT_OR_NUMBER).default("0").base(at),
            InsStage::Rows => Prompt::new("Enter number of rows (---)", Accept::NUMBER).default("1"),
            InsStage::Cols => Prompt::new("Enter number of columns (|||)", Accept::NUMBER).default("1"),
            InsStage::RowSpacing => Prompt::new("Enter distance between rows or specify unit cell (---)", Accept::POINT_OR_NUMBER),
            InsStage::Cell(a) => Prompt::new("Specify opposite corner", Accept::POINT).corner(a),
            InsStage::ColSpacing => Prompt::new("Specify distance between columns (|||)", Accept::POINT_OR_NUMBER),
            InsStage::Attribs => {
                let AttAsk { prompt, default, .. } = self.attdefs.get(self.asked).cloned().unwrap_or_default();
                let p = Prompt::new(if prompt.is_empty() { "Enter attribute value".into() } else { prompt }, Accept::TEXT);
                // No default shown when there is none ("Value:", AutoCAD 2024), not "<>".
                if default.is_empty() { p } else { p.default(default) }
            }
            InsStage::Verify => {
                let (prompt, typed) =
                    self.verifying().get(self.verified).map(|a| (a.prompt.clone(), a.value.clone().unwrap_or_default())).unwrap_or_default();
                Prompt::new(if prompt.is_empty() { "Enter attribute value".into() } else { prompt }, Accept::TEXT).default(typed)
            }
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.stage {
            InsStage::Name => {
                let n = match i {
                    Input::Text(t) => t.trim().to_string(),
                    Input::Enter => s.doc()?.header.str("INSNAME", ""),
                    _ => return Ok(Step::Continue),
                };
                if n == "?" {
                    let names: Vec<String> = s.doc()?.blocks.values().filter(|b| !b.anonymous).map(|b| b.name.clone()).collect();
                    s.echo(format!("Defined blocks: {}", names.join(", ")));
                    return Ok(Step::Continue);
                }
                // `*name`: insert exploded (INSERT only: a grid has no exploded form).
                self.explode = !self.minsert && n.starts_with('*');
                let n = if self.explode { n.strip_prefix('*').map_or(n.as_str(), str::trim).to_string() } else { n };
                match insert_file::file_ref(s, &n) {
                    Some(f) if f.ask_redefine(s) => {
                        self.file = Some(f);
                        self.stage = InsStage::Redefine;
                    }
                    Some(f) => self.choose_file(s, &f)?,
                    None => self.choose(s, &n)?,
                }
            }
            InsStage::Redefine => {
                // Yes defines the block from the file; No (the default) inserts the existing block.
                let Some(f) = self.file.take() else { return Ok(Step::Continue) };
                let yes = matches!(&i, Input::Keyword(k) | Input::Text(k) if k.trim().to_ascii_lowercase().starts_with('y'));
                if yes {
                    self.choose_file(s, &f)?;
                } else {
                    self.choose(s, &f.name)?;
                }
            }
            InsStage::Point => match i {
                Input::Point(p) => {
                    self.at = Some(p);
                    return self.advance(s);
                }
                Input::Keyword(k) if k == "Basepoint" => {
                    // AutoCAD drops the block where it is being dragged, at the cursor (the origin
                    // in a script: 2024 inserted (15, 5) for base point (612350.678, 2398770.432)
                    // and insertion point (612365.678, 2398775.432)).
                    self.dropped = Some(s.cursor);
                    self.stage = InsStage::BasePoint;
                }
                Input::Keyword(k) if k == "Scale" => self.stage = InsStage::PresetScale,
                Input::Keyword(k) if k == "X" => self.stage = InsStage::PresetAxis(0),
                Input::Keyword(k) if k == "Y" => self.stage = InsStage::PresetAxis(1),
                Input::Keyword(k) if k == "Z" => self.stage = InsStage::PresetAxis(2),
                Input::Keyword(k) if k == "Rotate" => self.stage = InsStage::PresetRotation,
                _ => {}
            },
            InsStage::BasePoint => {
                if let Input::Point(p) = i {
                    // From the dropped block to its own coordinates.
                    let def = s.doc()?.block(self.name.as_deref().unwrap_or_default()).map_or(Vec2::ZERO, |b| b.base.xy());
                    self.base = Some(def + (p - self.dropped.unwrap_or(def)));
                    self.stage = InsStage::Point;
                }
            }
            // Exploded, after the insertion point: a positive number only (AutoCAD 2024 refuses a
            // point and x with "Requires numeric value.", 0 and -2 with "Value must be positive and
            // nonzero.", measured).
            InsStage::PresetScale if self.at.is_some() => {
                return match i {
                    Input::Text(t) => {
                        let f = number(&t).ok_or_else(|| EngineError::Other(NUMERIC.into()))?;
                        let f = Some(f).filter(|f| *f > 0.0).ok_or_else(|| EngineError::Other(POSITIVE.into()))?;
                        self.preset_scale(s, f)
                    }
                    Input::Enter => self.preset_scale(s, 1.0),
                    _ => Err(EngineError::Other(NUMERIC.into())),
                };
            }
            // A point at a preset is the first of two (AutoCAD 2024, measured).
            InsStage::PresetScale => {
                return match i {
                    Input::Point(p) => {
                        self.stage = InsStage::Second(TwoPoints::Scale, p);
                        Ok(Step::Continue)
                    }
                    Input::Text(t) => self.preset_scale(s, nonzero(&t, TWO_POINTS)?),
                    Input::Enter if self.collect_only => {
                        self.stage = InsStage::Point;
                        Ok(Step::Continue)
                    }
                    Input::Enter => self.preset_scale(s, 1.0),
                    _ => Err(EngineError::Other(TWO_POINTS.into())),
                };
            }
            InsStage::PresetAxis(ax) => {
                return match i {
                    Input::Point(p) => {
                        self.stage = InsStage::Second(TwoPoints::Axis(ax), p);
                        Ok(Step::Continue)
                    }
                    Input::Text(t) => self.preset_axis(ax, nonzero(&t, TWO_POINTS)?),
                    Input::Enter => self.preset_axis(ax, 1.0),
                    _ => Err(EngineError::Other(TWO_POINTS.into())),
                };
            }
            InsStage::PresetRotation => {
                return match i {
                    Input::Point(p) => {
                        self.stage = InsStage::Second(TwoPoints::Rotation, p);
                        Ok(Step::Continue)
                    }
                    Input::Text(t) => {
                        let r = s.angle_settings().direction(&t).ok_or_else(|| EngineError::Other(ANGLE_TWO_POINTS.into()))?;
                        self.preset_rotation(r)
                    }
                    Input::Enter => self.preset_rotation(0.0),
                    _ => Err(EngineError::Other(ANGLE_TWO_POINTS.into())),
                };
            }
            InsStage::Second(what, a) => return self.second_point(s, what, a, i),
            InsStage::XScale => match i {
                Input::Keyword(k) if k == "Corner" => self.stage = InsStage::Corner,
                Input::Keyword(k) if k == "XYZ" => self.xyz = true,
                Input::Point(p) => {
                    let sc = Self::corner(self.at.unwrap_or_default(), p)?;
                    return self.corner_scale(s, sc);
                }
                Input::Text(t) => {
                    self.x_scale = Some(nonzero(&t, "Requires a non-zero number.")?);
                    self.stage = InsStage::YScale;
                }
                Input::Enter => {
                    self.x_scale = Some(1.0);
                    self.stage = InsStage::YScale;
                }
                _ => {}
            },
            InsStage::Corner => {
                if let Input::Point(p) = i {
                    let sc = Self::corner(self.at.unwrap_or_default(), p)?;
                    return self.corner_scale(s, sc);
                }
            }
            InsStage::YScale => {
                let x = self.x_scale.unwrap_or(1.0);
                // A number only: AutoCAD 2024 refuses a point here (measured).
                let y = match i {
                    Input::Text(t) => nonzero(&t, NUMERIC)?,
                    Input::Enter => x,
                    _ => return Err(EngineError::Other(NUMERIC.into())),
                };
                self.scale = Some(Vec2::new(x, y));
                if self.xyz {
                    self.stage = InsStage::ZScale;
                    return Ok(Step::Continue);
                }
                return self.advance(s);
            }
            // A point gives its distance from the insertion point (AutoCAD 2024, measured).
            InsStage::ZScale => {
                self.z_scale = Some(match i {
                    Input::Text(t) => nonzero(&t, SECOND_POINT)?,
                    Input::Enter => self.x_scale.unwrap_or(1.0).abs(),
                    Input::Point(p) => {
                        Some(self.at.unwrap_or_default().dist(p)).filter(|d| *d != 0.0).ok_or_else(|| EngineError::Other(NONZERO.into()))?
                    }
                    _ => return Err(EngineError::Other(SECOND_POINT.into())),
                });
                return self.advance(s);
            }
            InsStage::Rotation => {
                let a = self.at.unwrap_or_default();
                self.rotation = Some(match i {
                    Input::Point(p) => a.angle_to(p),
                    Input::Text(t) => s.angle_settings().direction(&t).ok_or_else(|| EngineError::Other("Requires an angle.".into()))?,
                    _ => 0.0,
                });
                return self.advance(s);
            }
            InsStage::Rows | InsStage::Cols => {
                // A whole number as typed: AutoCAD 2024 takes +3 and 03 here and refuses 5.0, 5.,
                // 1e1, 8/2, 3', 4.5 and a point (measured at the rows, and 5.0 and +3 at the columns).
                let n = match i {
                    Input::Text(t) => t.trim().parse::<u32>().ok().filter(|v| (1..=Grid::MAX).contains(v)),
                    Input::Enter => Some(1),
                    _ => None,
                }
                .ok_or_else(|| EngineError::Other(format!("Requires an integer between 1 and {}.", Grid::MAX)))?;
                if self.stage == InsStage::Rows {
                    self.rows = Some(n);
                } else {
                    self.cols = Some(n);
                }
                return self.advance(s);
            }
            InsStage::RowSpacing => match i {
                Input::Point(a) => self.stage = InsStage::Cell(a),
                Input::Text(t) => {
                    self.row_spacing = Some(distance(&t)?);
                    return self.advance(s);
                }
                _ => {}
            },
            InsStage::Cell(a) => {
                if let Input::Point(b) = i {
                    (self.col_spacing, self.row_spacing) = (Some(b.x - a.x), Some(b.y - a.y));
                    return self.advance(s);
                }
            }
            // A distance, or two points (AutoCAD 2024, measured): Enter is refused too.
            InsStage::ColSpacing => {
                return match i {
                    Input::Text(t) => {
                        self.col_spacing = Some(number(&t).filter(|v| v.is_finite()).ok_or_else(|| EngineError::Other(TWO_POINTS.into()))?);
                        self.advance(s)
                    }
                    Input::Point(p) => {
                        self.stage = InsStage::Second(TwoPoints::ColSpacing, p);
                        Ok(Step::Continue)
                    }
                    _ => Err(EngineError::Other(TWO_POINTS.into())),
                };
            }
            InsStage::Attribs => {
                let Some(ask) = self.attdefs.get_mut(self.asked) else {
                    return self.advance(s);
                };
                let v = match i {
                    Input::Text(t) => t,
                    // A canvas click is no answer to a text prompt: the dialog stays up and the
                    // attribute is asked for again, as Verify does. Enter keeps the default.
                    Input::Point(_) => return Ok(Step::Continue),
                    _ => ask.default.clone(),
                };
                ask.value = Some(v);
                self.asked += 1;
                return self.advance(s);
            }
            // Enter keeps the value typed.
            InsStage::Verify => {
                match i {
                    Input::Text(t) => {
                        if let Some(a) = self.verifying_now() {
                            a.value = Some(t);
                        }
                    }
                    Input::Enter => {}
                    // A click or anything else is no answer: the value is asked for again.
                    _ => return Ok(Step::Continue),
                }
                self.verified += 1;
                return self.advance(s);
            }
        }
        Ok(Step::Continue)
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        let (Some(n), Ok(d)) = (&self.name, s.doc()) else { return Vec::new() };
        let Some(b) = d.block(n) else { return Vec::new() };
        vec![EntityKind::Insert(self.reference_at(b, c))]
    }
    fn attribute_entry(&self) -> Option<AttribEntry> {
        // Only before the first answer: values typed at the command line go on there.
        if !self.dialog || self.stage != InsStage::Attribs || self.asked > 0 || self.attdefs.is_empty() {
            return None;
        }
        let rows = self
            .attdefs
            .iter()
            .map(|a| AttribAsk { tag: a.tag.clone(), prompt: a.prompt.clone(), default: a.default.clone(), verify: a.verify })
            .collect();
        Some(AttribEntry::idle(self.name.clone().unwrap_or_default(), rows))
    }
}
