//! WBLOCKPICK collects a selection or base point for the Write Block dialog.
use crate::cmd::machines::{SelOutcome, SelectPhase};
use crate::cmd::ok;
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};
use cadcraft_doc::Handle;
use cadcraft_geom::Vec2;
use serde_json::Value;

/// The result kept for the Write Block dialog after a WBLOCKPICK session ends.
pub struct WblockPicks {
    /// Selected handles (mode "objects") — empty for a "base" pick.
    pub handles: Vec<Handle>,
    /// Base point picked (mode "base") — `None` for an "objects" pick.
    pub base: Option<Vec2>,
}

pub(super) fn run_wblockpick(_s: &mut Session, _p: &Value) -> Result<Value> {
    ok()
}

/// Which pick session WBLOCKPICK is running.
#[derive(Default)]
enum WblockPickMode {
    /// Waiting for the mode keyword ("objects" or "base").
    #[default]
    Waiting,
    Objects(SelectPhase),
    Base,
}

#[derive(Default)]
pub(super) struct WblockPickM {
    mode: WblockPickMode,
}

impl Interactive for WblockPickM {
    fn name(&self) -> &'static str {
        "WBLOCKPICK"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match &self.mode {
            WblockPickMode::Waiting => Prompt::new("Enter pick mode", Accept::TEXT).kw(&["Objects", "Base"]),
            WblockPickMode::Objects(sel) => sel.prompt(),
            WblockPickMode::Base => Prompt::new("Specify insertion base point", Accept::POINT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match &mut self.mode {
            WblockPickMode::Waiting => {
                match &i {
                    Input::Keyword(k) | Input::Text(k) => {
                        let k = k.to_ascii_lowercase();
                        if k.starts_with('o') {
                            self.mode = WblockPickMode::Objects(SelectPhase::default());
                        } else {
                            self.mode = WblockPickMode::Base;
                        }
                    }
                    Input::Cancel | Input::Enter => return Ok(Step::Cancel),
                    _ => {}
                }
                Ok(Step::Continue)
            }
            WblockPickMode::Objects(sel) => {
                if matches!(i, Input::Cancel) {
                    return Ok(Step::Cancel);
                }
                match sel.feed(s, &i)? {
                    SelOutcome::More => Ok(Step::Continue),
                    SelOutcome::Empty => Ok(Step::Cancel),
                    SelOutcome::Done(hs) => {
                        s.wblock_picks = Some(WblockPicks { handles: hs, base: None });
                        Ok(Step::Done)
                    }
                }
            }
            WblockPickMode::Base => match i {
                Input::Cancel => Ok(Step::Cancel),
                Input::Point(p) => {
                    s.wblock_picks = Some(WblockPicks { handles: Vec::new(), base: Some(p) });
                    Ok(Step::Done)
                }
                _ => Ok(Step::Continue),
            },
        }
    }
}
