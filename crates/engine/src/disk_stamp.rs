//! What a drawing file held when this session last read or wrote it.
//!
//! Without an exclusive writer reservation, another program (a CAD editor on a shared
//! folder, a sync client, another CADCraft) can save the same file, and a plain save would
//! silently replace that work. A save over the drawing's own file therefore first checks that the
//! file still holds what was read or last written, and refuses otherwise (QSAVE/SAVEAS
//! `overwrite: true` replaces it anyway).

use std::hash::{DefaultHasher, Hasher};

/// The length and a 64-bit hash of a file's bytes. The hash only has to notice a change made by
/// someone else within this process's lifetime, so the standard library's hasher is enough.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskStamp {
    len: u64,
    hash: u64,
    // The exact DWG signature belongs to the last successful read/write, not
    // the undoable drawing header or the provenance of its foreign records.
    pub(crate) dwg_version: Option<craft_dxf::Version>,
    /// A readable DWG signature older than our oldest writer, not a DXF or a new file.
    pub(crate) pre_2000_dwg: bool,
}

impl DiskStamp {
    /// Opaque change detector for an archive review, not a persistent file ID.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn review_token(self) -> String {
        format!("{}:{:016x}", self.len, self.hash)
    }

    pub fn of(bytes: &[u8]) -> Self {
        let mut h = DefaultHasher::new();
        h.write(bytes);
        let dwg_version = craft_dxf::Version::ALL.iter().copied().find(|v| bytes.starts_with(v.code().as_bytes()));
        let pre_2000_dwg = matches!(bytes.get(..6), Some(b"AC1009" | b"AC1012" | b"AC1014"));
        DiskStamp { len: bytes.len() as u64, hash: h.finish(), dwg_version, pre_2000_dwg }
    }
}

/// What a file holds compared with a [`DiskStamp`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnDisk {
    /// It holds what the stamp says, or it is gone (a file that is gone has nothing to lose).
    Same,
    /// It holds something else.
    Changed,
    /// It could not be read; the reason.
    Unchecked(String),
}

/// What the file at `path` holds compared with `stamp`. Only a file of the stamp's length is read,
/// up to `max` or that length if this session wrote more.
#[cfg(not(target_arch = "wasm32"))]
pub fn compare(path: &std::path::Path, stamp: DiskStamp, max: usize) -> OnDisk {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return OnDisk::Same,
        Err(e) => return OnDisk::Unchecked(e.to_string()),
        Ok(meta) if meta.len() != stamp.len => return OnDisk::Changed,
        Ok(_) => {}
    }
    let cap = max.max(usize::try_from(stamp.len).unwrap_or(usize::MAX));
    match crate::capped_read::read_capped(path, cap) {
        Ok(bytes) if DiskStamp::of(&bytes) == stamp => OnDisk::Same,
        Ok(_) => OnDisk::Changed,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => OnDisk::Same,
        Err(e) => OnDisk::Unchecked(e.to_string()),
    }
}
