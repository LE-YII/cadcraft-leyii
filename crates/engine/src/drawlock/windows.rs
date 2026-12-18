//! The Windows desktop uses the drawing itself for exclusion. Sidecars are only
//! hints about the owner: a crashed editor can leave them behind indefinitely.
use super::Access;
use std::{fs::OpenOptions, io, os::windows::fs::OpenOptionsExt, path::Path, sync::Arc};

#[derive(Debug)]
pub struct Conflict {
    pub in_use: bool,
    pub owner: Option<String>,
    pub reason: String,
}

fn owner_hint(path: &Path) -> Option<String> {
    if crate::file_access::check_read(super::lock_path(path)).is_ok()
        && let Some(h) = super::holder(path)
    {
        return Some(format!("CADCraft · {}", h.describe()));
    }
    let sidecar = |ext| {
        let p = path.with_extension(ext);
        crate::file_access::check_read(&p).ok()?;
        let bytes = crate::capped_read::read_capped(&p, 8192).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    };
    // Extract plain fields only. Never expand XML entities or follow external references.
    if let Some(xml) = sidecar("dwl2") {
        let fields = ["username", "machinename", "datetime"]
            .into_iter()
            .filter_map(|tag| {
                let (_, rest) = xml.split_once(&format!("<{tag}>"))?;
                let value = rest.split_once(&format!("</{tag}>"))?.0.trim();
                (!value.is_empty() && !value.contains('<')).then_some(value)
            })
            .collect::<Vec<_>>();
        if !fields.is_empty() {
            return Some(format!("DWL2 · {}", fields.join(" · ")));
        }
    }
    let text = sidecar("dwl")?;
    let user = text.split(['\0', '\n', '\r']).next()?.trim();
    (!user.is_empty() && !user.contains(char::is_control)).then(|| format!("DWL · {user}"))
}

impl Access {
    /// Allow readers, but not another writer or a rename over this file.
    pub(crate) fn acquire(path: &Path) -> io::Result<Self> {
        crate::file_access::check_write(path).map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))?;
        const FILE_SHARE_READ: u32 = 1;
        let file = OpenOptions::new().read(true).write(true).share_mode(FILE_SHARE_READ).open(path)?;
        Ok(Self::Writable(Arc::new(file)))
    }

    pub(crate) fn for_open(path: &Path) -> Result<Self, Conflict> {
        if crate::file_access::check_read(path).is_err() || !path.is_file() {
            return Ok(Self::Unmanaged);
        }
        Self::acquire(path).map_err(|e| {
            // ERROR_SHARING_VIOLATION or ERROR_LOCK_VIOLATION, not a read-only attribute.
            let in_use = matches!(e.raw_os_error(), Some(32 | 33));
            let owner = in_use.then(|| owner_hint(path)).flatten().map(|s| s.chars().filter(|c| !c.is_control()).take(240).collect());
            Conflict { in_use, owner, reason: e.to_string() }
        })
    }

    /// Hold the old file through backup, encoding, staging and flush. Windows cannot
    /// replace our own deny-delete handle. Yield it only at rename, then protect the
    /// resulting path again even if rename failed. If another writer won, fail closed.
    pub(crate) fn replace(&mut self, tmp: &Path, path: &Path) -> io::Result<()> {
        if matches!(self, Self::Unmanaged) && path.try_exists()? {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "a file appeared at the save destination"));
        }
        *self = Self::ReadOnly;
        let result = std::fs::rename(tmp, path);
        if let Ok(lease) = Self::acquire(path) {
            *self = lease;
        }
        result
    }

    pub(crate) fn writable(&self) -> bool {
        matches!(self, Self::Writable(file) if file.metadata().is_ok())
    }
}
