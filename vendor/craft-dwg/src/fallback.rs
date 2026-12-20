//! First disqualifying gate, not a diagnosis of every difference. The worker
//! transmits one bounded byte, never drawing content or decoder messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Fallback {
    Skipped,
    Diagnostics,
    Version,
    Budget,
    Template,
    DimStyles,
    Linetypes,
    TextStyles,
    Layers,
    ModelSpace,
    Blocks,
    Layouts,
    Validation,
    Links,
    Frame,
    Records,
    Rebuild,
    Verify,
    Mismatch,
    Probe,
    Container,
}
impl Fallback {
    pub fn code(self) -> &'static str {
        match self {
            Self::Skipped => "skipped-records",
            Self::Diagnostics => "decoder-diagnostics",
            Self::Version => "version",
            Self::Budget => "size-or-count-limit",
            Self::Template => "template",
            Self::DimStyles => "dimension-styles",
            Self::Linetypes => "linetypes",
            Self::TextStyles => "text-styles",
            Self::Layers => "layers",
            Self::ModelSpace => "model-space",
            Self::Blocks => "blocks",
            Self::Layouts => "layouts",
            Self::Validation => "model-validation",
            Self::Links => "relationships",
            Self::Frame => "model-frame",
            Self::Records => "native-records",
            Self::Rebuild => "reconstruction",
            Self::Verify => "reconstruction-read",
            Self::Mismatch => "database-mismatch",
            Self::Probe => "native-probe-error",
            Self::Container => "container-mismatch",
        }
    }
    #[cfg(not(no_dwg_bridge))]
    pub(crate) fn from_wire(code: u8) -> Option<Self> {
        const ALL: &[Fallback] = &[
            Fallback::Skipped,
            Fallback::Diagnostics,
            Fallback::Version,
            Fallback::Budget,
            Fallback::Template,
            Fallback::DimStyles,
            Fallback::Linetypes,
            Fallback::TextStyles,
            Fallback::Layers,
            Fallback::ModelSpace,
            Fallback::Blocks,
            Fallback::Layouts,
            Fallback::Validation,
            Fallback::Links,
            Fallback::Frame,
            Fallback::Records,
            Fallback::Rebuild,
            Fallback::Verify,
            Fallback::Mismatch,
            Fallback::Probe,
            Fallback::Container,
        ];
        ALL.get(usize::from(code)).copied().filter(|v| *v as u8 == code)
    }
}
