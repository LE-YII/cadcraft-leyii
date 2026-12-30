//! Interactive IMAGEATTACH. Only the final click changes the drawing.
use super::{
    Accept, Arc, Drawing, EntityKind, Frame, ID, Input, Interactive, MAX_PATH, Placement, Prompt, Raster, Result, Session, Step, Value, Vec2,
    add_image, bad, def_name, pixels, stem,
};
use std::sync::Weak;

enum Stage {
    Insert,
    Width(Vec2),
    Rotation(Vec2),
}

struct Attach {
    _preview: Arc<Drawing>,
    raster: Arc<Raster>,
    path: String,
    width: f64,
    rotation: f64,
    stage: Stage,
}

impl Session {
    /// Start placement for a file chosen by the desktop. The preview document holds
    /// only its pixels and expires on completion, cancellation or document switch.
    pub fn start_image_attach(&mut self, path: String) -> Result<Weak<Drawing>> {
        if path.trim().is_empty() || path.len() > MAX_PATH {
            return Err(bad(ID, "invalid image path"));
        }
        let raster = pixels(self, &Value::Null, &path)?;
        let aspect = f64::from(raster.width()) / f64::from(raster.height());
        let width = self.state()?.view().height * 0.35 * aspect.min(1.0);
        let mut preview = Drawing::new_imperial();
        preview.rasters.insert(&path, raster.clone());
        let preview = Arc::new(preview);
        let weak = Arc::downgrade(&preview);
        let machine = Attach { _preview: preview, raster, path, width, rotation: self.input_ucs().rotation(), stage: Stage::Insert };
        let spec = crate::find_command(ID).ok_or_else(|| crate::EngineError::UnknownCommand(ID.into()))?;
        self.launch_interactive(ID, spec.enabled, Box::new(machine))?;
        Ok(weak)
    }
}

impl Attach {
    fn frame(&self, at: Vec2, width: f64, rotation: f64) -> Result<Frame> {
        Placement { at, width, rotation }.frame(f64::from(self.raster.width()), f64::from(self.raster.height()))
    }
}

impl Interactive for Attach {
    fn name(&self) -> &'static str {
        "IMAGEATTACH"
    }
    fn prompt(&self, _: &Session) -> Prompt {
        match self.stage {
            Stage::Insert => Prompt::new("Specify insertion point", Accept::POINT),
            Stage::Width(at) => Prompt::new("Specify image width", Accept::POINT_OR_NUMBER)
                .kw(&["Rotation"])
                .base(at)
                .distance()
                .default(crate::units::format_distance(self.width, 2, 6)),
            Stage::Rotation(at) => Prompt::new("Specify rotation angle", Accept::POINT_OR_NUMBER).base(at).angle().default("0"),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Cancel) {
            return Ok(Step::Cancel);
        }
        match self.stage {
            Stage::Insert => match i {
                Input::Point(p) => self.stage = Stage::Width(p),
                Input::Enter => return Ok(Step::Cancel),
                _ => {}
            },
            Stage::Rotation(at) => {
                self.rotation = match i {
                    Input::Point(p) if p != at => at.angle_to(p),
                    Input::Enter => s.input_ucs().rotation(),
                    Input::Text(t) => s
                        .angle_settings()
                        .direction(&t)
                        .filter(|a| a.is_finite())
                        .ok_or_else(|| crate::EngineError::Other("Requires an angle.".into()))?,
                    _ => return Ok(Step::Continue),
                };
                self.stage = Stage::Width(at);
            }
            Stage::Width(at) => {
                let width = match i {
                    Input::Keyword(k) if k.eq_ignore_ascii_case("Rotation") => {
                        self.stage = Stage::Rotation(at);
                        return Ok(Step::Continue);
                    }
                    Input::Enter => Some(self.width),
                    Input::Text(t) => crate::units::parse_distance(&t),
                    Input::Point(p) => Some(at.dist(p)),
                    _ => None,
                }
                .filter(|w| w.is_finite() && *w > 0.0)
                .ok_or_else(|| crate::EngineError::Other("Requires a positive number.".into()))?;
                let frame = self.frame(at, width, self.rotation)?;
                let name = def_name(s.doc()?, &self.path, &stem(&self.path));
                add_image(s, frame.image(&self.path, &name, &self.raster), self.raster.clone())?;
                return Ok(Step::Done);
            }
        }
        Ok(Step::Continue)
    }
    fn preview(&self, _: &Session, c: Vec2) -> Vec<EntityKind> {
        let (at, width, rotation) = match self.stage {
            Stage::Insert => (c, self.width, self.rotation),
            Stage::Width(a) if a != c => (a, a.dist(c), self.rotation),
            Stage::Width(a) => (a, self.width, self.rotation),
            Stage::Rotation(a) => (a, self.width, a.angle_to(c)),
        };
        let Ok(frame) = self.frame(at, width, rotation) else { return vec![] };
        vec![EntityKind::Image(frame.image(&self.path, "", &self.raster))]
    }
}
