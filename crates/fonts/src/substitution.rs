//! Explicit per-name replacements for missing fonts, for this process only.
//! Lookup happens after the original (including the SHX map) but before FONTALT.
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::shx::{self, ShxFont, ShxKind};

static CHANGES: AtomicU64 = AtomicU64::new(0);

fn key(name: &str, big: bool) -> (bool, String) {
    let mut name = name.trim().to_ascii_lowercase();
    if name.ends_with(".shx") {
        name.truncate(name.len() - 4);
    }
    (big, name)
}

/// Process-wide override shared by all sessions, not a change to any document or font file.
pub fn get(name: &str, big: bool) -> Option<String> {
    if generation() == 0 || name.len() > 1024 {
        return None;
    }
    shx::lock_table().choices.get(&key(name, big)).cloned()
}

/// Install a batch atomically. Empty values restore normal lookup. Return false
/// if it would exceed the process limit; never evict a user's earlier choices.
pub fn apply<'a>(edits: impl Iterator<Item = (&'a str, bool, &'a str)>) -> bool {
    apply_with_fonts(edits.map(|(name, big, replacement)| (name, big, replacement, None))).is_ok()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Limit,
    Invalid,
    Conflict(String),
    Changed,
}

/// Confirm a style's replacements and the SHX files browsed for them together.
/// No registration or substitution is made if any entry fails validation.
pub fn apply_with_fonts<'a>(edits: impl Iterator<Item = (&'a str, bool, &'a str, Option<&'a Arc<ShxFont>>)>) -> Result<(), Error> {
    // Run external iterators and font providers outside the table lock.
    let edits: Vec<_> = edits.take(1025).collect();
    if edits.len() > 1024 {
        return Err(Error::Limit);
    }
    let generation = edits.iter().any(|e| e.3.is_some()).then(shx::generation);
    let mut files = Vec::new();
    for &(name, big, replacement, picked) in &edits {
        if name.len() > 1024 || replacement.len() > 1024 {
            return Err(Error::Limit);
        }
        if let Some(font) = picked {
            if !font.is_font() || (font.kind() == ShxKind::BigFont) != big {
                return Err(Error::Invalid);
            }
            match shx::find(replacement) {
                Some(existing) if !existing.same_file(font) => return Err(Error::Conflict(replacement.to_owned())),
                Some(_) => {} // Reuse an identical file without shadowing its search path.
                None => files.push((replacement, font)),
            }
        }
    }
    let mut table = shx::lock_table();
    let mut next = table.choices.clone();
    for (name, big, replacement, _) in edits {
        if replacement.is_empty() {
            next.remove(&key(name, big));
        } else {
            next.insert(key(name, big), replacement.to_owned());
            if next.len() > 1024 {
                return Err(Error::Limit);
            }
        }
    }
    if let Some(generation) = generation {
        table.register_picked(generation, &files)?;
    }
    if table.choices != next {
        table.choices = next;
        CHANGES.fetch_add(1, Ordering::Release);
    }
    Ok(())
}

/// Used to invalidate geometry built with older font preferences.
pub fn generation() -> u64 {
    CHANGES.load(Ordering::Acquire)
}
