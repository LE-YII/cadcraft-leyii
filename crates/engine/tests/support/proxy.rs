//! A synthetic proxy with an explicit class granting ERASE, but not MOVE.
use cadcraft_doc::{Drawing, Entity, RawTag, Unknown};

pub fn erasable(d: &mut Drawing, drawn: Entity) -> Unknown {
    let foreign = std::sync::Arc::make_mut(&mut d.foreign);
    assert!(foreign.classes.is_empty() && foreign.class_order.is_empty());
    let tag = |code, value: &str| RawTag { code, value: value.into() };
    foreign.classes.push(vec![tag(1, "TEST_PROXY"), tag(90, "1"), tag(281, "1")]);
    foreign.class_order.push("TEST_PROXY".into());
    foreign.complete_class_table = true;
    Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: vec![tag(91, "500")], graphics: vec![drawn] }
}
