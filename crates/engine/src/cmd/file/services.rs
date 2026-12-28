//! Select one format provider for the whole process. Individual hooks remain available
//! for partial hosts and isolated test fixtures, but cannot be mixed with a full provider.
use super::{
    DwgCompatLost, DwgNotes, EntityCodec, EntitySubRecord, ImageHook, IoHooks, NotedIo, ObjectRecords, PdfImportHook, ProxiesLost, WriteAsHook,
};
use std::sync::OnceLock;

/// The desktop, CLI and browser supply the same complete set. Cancellable reads,
/// browser delivery and printers are independent host facilities.
pub struct FileServices {
    pub io: IoHooks,
    pub noted_io: NotedIo,
    pub image_decoder: ImageHook,
    pub write_as: WriteAsHook,
    pub dwg_copy: DwgCopy,
    pub dwg_copy_lost: DwgCompatLost,
    pub pdf_import: PdfImportHook,
    pub entity_codec: EntityCodec,
    pub entity_sub_record: EntitySubRecord,
    pub object_records: ObjectRecords,
    pub proxies_lost: ProxiesLost,
    pub dwg_compat_lost: DwgCompatLost,
    pub dxf_compat_lost: super::DxfCompatLost,
    pub recovery_write: super::RecoveryWrite,
    pub dwg_notes: DwgNotes,
}

type DwgCopy = fn(&cadcraft_doc::Drawing, super::Version) -> Result<(Vec<u8>, std::collections::BTreeMap<String, usize>, Vec<String>, bool), String>;

pub(super) fn dwg_copy() -> Option<DwgCopy> {
    match PROVIDER.get()? {
        Provider::Shared(services) => Some(services.dwg_copy),
        Provider::Individual => None,
    }
}

pub(super) fn dwg_copy_lost() -> Option<DwgCompatLost> {
    match PROVIDER.get()? {
        Provider::Shared(services) => Some(services.dwg_copy_lost),
        Provider::Individual => None,
    }
}

enum Provider {
    Shared(&'static FileServices),
    Individual,
}

static PROVIDER: OnceLock<Provider> = OnceLock::new();

/// Publish every adapter at once. Repeated startup with the same static provider is safe.
pub fn install_services(services: &'static FileServices) -> Result<(), &'static str> {
    match PROVIDER.get_or_init(|| Provider::Shared(services)) {
        Provider::Shared(active) if std::ptr::eq(*active, services) => Ok(()),
        _ => Err("another file service provider is already installed"),
    }
}

/// Reading an absent hook must not prevent the host from installing services later.
pub(super) struct Hook<T> {
    shared: fn(&FileServices) -> &T,
    individual: OnceLock<T>,
}

impl<T> Hook<T> {
    pub(super) const fn new(shared: fn(&FileServices) -> &T) -> Self {
        Self { shared, individual: OnceLock::new() }
    }

    pub(super) fn get(&self) -> Option<&T> {
        match PROVIDER.get()? {
            Provider::Shared(services) => Some((self.shared)(services)),
            Provider::Individual => self.individual.get(),
        }
    }

    pub(super) fn set(&self, hook: T) -> bool {
        matches!(PROVIDER.get_or_init(|| Provider::Individual), Provider::Individual) && self.individual.set(hook).is_ok()
    }
}
