//! Permissions for third-party entities. A compound operation that cannot skip
//! one member must check before changing the document or writing its output.
use crate::{Result, Session};
use cadcraft_doc::{Drawing, Entity, Handle};

pub(super) const ERASE: u16 = 1;
pub(super) const LAYER: u16 = 8;

pub(super) fn allows(d: &Drawing, e: &Entity, bit: u16) -> bool {
    d.foreign.proxy_edit_flags(e).is_none_or(|flags| flags & bit != 0)
}

pub(super) fn filter(s: &mut Session, hs: &mut Vec<Handle>, bit: u16) -> Result<()> {
    let d = s.doc()?;
    let before = hs.len();
    hs.retain(|h| d.entity(*h).is_none_or(|e| allows(d, e, bit)));
    if hs.len() != before {
        s.echo("Skipped proxy objects whose class does not allow this edit.");
    }
    Ok(())
}

pub(super) fn require_erase(d: &Drawing, hs: &[Handle]) -> Result<()> {
    if hs.iter().any(|h| d.entity(*h).is_some_and(|e| !allows(d, e, ERASE))) {
        return Err(crate::EngineError::Other("The selection includes proxy objects that cannot be erased.".into()));
    }
    Ok(())
}
