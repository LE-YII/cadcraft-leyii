use cadcraft_doc::{Block, EntityKind};
/// An attribute INSERT asks for. The answer stays with its definition, not its tag: two
/// definitions can share a tag, and each keeps the answer given at its own prompt.
#[derive(Clone, Default)]
pub(in crate::cmd::blocks) struct AttAsk {
    /// The definition's place among the block's objects.
    pub(in crate::cmd::blocks) def: usize,
    pub(in crate::cmd::blocks) tag: String,
    pub(in crate::cmd::blocks) prompt: String,
    pub(in crate::cmd::blocks) default: String,
    /// Verify: asked again once every value is in.
    pub(in crate::cmd::blocks) verify: bool,
    /// The value given, once asked.
    pub(in crate::cmd::blocks) value: Option<String>,
}

impl AttAsk {
    /// The attributes INSERT asks for in block `b`, in its order: not constant, not Preset.
    pub(in crate::cmd::blocks) fn of(b: &Block) -> Vec<AttAsk> {
        b.entities
            .iter()
            .enumerate()
            .filter_map(|(def, e)| {
                if let EntityKind::AttDef(a) = &e.kind {
                    (!a.constant && !a.modes.preset).then(|| AttAsk {
                        def,
                        tag: a.tag.clone(),
                        prompt: a.prompt.clone(),
                        default: a.text.value.clone(),
                        verify: a.modes.verify,
                        value: None,
                    })
                } else {
                    None
                }
            })
            .collect()
    }

    /// The same definition, asked for at the same place in the block.
    pub(super) fn same_as(&self, other: &AttAsk) -> bool {
        (self.def, &self.tag, &self.prompt, self.verify) == (other.def, &other.tag, &other.prompt, other.verify)
    }
}
