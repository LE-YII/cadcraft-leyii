//! Table links contain arbitrary user data. A drawing can suggest a path for
//! review, but only an explicit list of resolved files authorizes inclusion.
use super::Kind;
use cadcraft_doc::{Drawing, Entity, EntityKind};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Default)]
pub(super) struct Links {
    pub approved: BTreeSet<String>,
    pub available: BTreeSet<String>,
    pub omitted: BTreeSet<String>,
}

fn path_of(e: &Entity) -> Option<&str> {
    let EntityKind::Table(t) = &e.kind else { return None };
    Some(&t.data_link.as_ref()?.path)
}

fn resolve(link: &str, host: &Path) -> Option<String> {
    let path = crate::doc_path::resolve(link, Some(host)).ok()?;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !Kind::Data.accepts(&ext) {
        return None;
    }
    crate::file_access::check_read(&path).ok()?;
    let real = path.canonicalize().ok()?;
    crate::file_access::check_read(&real).ok()?;
    if !real.is_file() || !real.extension()?.eq_ignore_ascii_case(&ext) {
        return None;
    }
    real.into_os_string().into_string().ok()
}

impl Links {
    pub fn new(params: &Value) -> Result<Self, &'static str> {
        let mut links = Self::default();
        if let Some(list) = params.get("dataLinks") {
            let paths = list.as_array().filter(|a| a.len() <= 4096).ok_or("Expected a list of approved data links.")?;
            for value in paths {
                let path = value.as_str().filter(|p| !p.is_empty() && p.len() <= 32768).ok_or("Invalid data link path.")?;
                links.approved.insert(path.to_owned());
            }
        }
        Ok(links)
    }

    pub fn collect(
        &mut self,
        d: &mut Drawing,
        host: &Path,
        kind: Kind,
        organized: bool,
        pending: &mut VecDeque<(PathBuf, Kind)>,
        refs: &mut usize,
    ) -> Result<bool, &'static str> {
        let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
        let mut seen = BTreeSet::new();
        let mut names = BTreeMap::new();
        for link in stores.flat_map(|s| s.iter()).filter_map(|e| path_of(e)) {
            if !seen.insert(link) {
                continue;
            }
            *refs += 1;
            if *refs > 4096 || link.len() > 4096 {
                return Err("Too many or oversized data links");
            }
            if let Some(real) = resolve(link, host) {
                self.available.insert(real.clone());
                if self.approved.contains(&real) {
                    let file = PathBuf::from(real);
                    // Keep the data under *its own drawing's* directory, including
                    // for nested references. DATALINKUPDATE confines stored paths there.
                    let target = if kind == Kind::Root { Kind::Data } else { Kind::NestedData };
                    if organized {
                        let leaf = file.file_name().and_then(|n| n.to_str()).ok_or("Invalid data link path.")?;
                        let relative = format!("./Data/{leaf}");
                        if relative != link {
                            names.insert(link.to_owned(), relative);
                        }
                    }
                    pending.push_back((file, target));
                    continue;
                }
            }
            let leaf = link.rsplit(['/', '\\']).next().unwrap_or(link).replace(['\r', '\n'], " ");
            self.omitted.insert(format!("{} → {leaf}", host.file_name().unwrap_or_default().to_string_lossy()));
        }
        if names.is_empty() {
            return Ok(false);
        }
        let take = |e: &Entity| names.get(path_of(e)?).cloned();
        let put = |e: &mut Entity, path: String| {
            if let EntityKind::Table(t) = &mut e.kind
                && let Some(link) = &mut t.data_link
            {
                link.path = path;
            }
        };
        d.model.modify_each(take, put);
        for l in d.layouts.iter_mut() {
            l.entities.modify_each(take, put);
        }
        for b in d.blocks.values_mut().filter(|b| b.entities.iter().any(|e| take(e).is_some())) {
            Arc::make_mut(b).entities.modify_each(take, put);
        }
        Ok(true)
    }
}
