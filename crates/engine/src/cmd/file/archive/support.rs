//! Resolve actual named files only: never substitute FONTALT or ship a font directory.
use super::Kind;
use crate::cmd::{blocks::xref, plotstyle_folder, props};
use cadcraft_doc::Drawing;
use cadcraft_fonts::{shx, ttf};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

fn find(name: &str, host: &str, kind: Kind, searches: &mut usize) -> Option<PathBuf> {
    let leaf = name.rsplit(['/', '\\']).next()?;
    if leaf.is_empty() || leaf.contains(':') || leaf == ".." {
        return None;
    }
    if let Some(p) = xref::find_file_within(name, Some(host), searches) {
        return Some(p);
    }
    let mut dirs = Vec::new();
    if let Some(parent) = Path::new(host).parent() {
        for dir in [Some(parent), parent.parent()].into_iter().flatten() {
            dirs.push(dir.join(kind.folder()));
        }
    }
    if kind == Kind::Font {
        dirs.extend(ttf::font_dirs().into_iter().map(PathBuf::from));
        dirs.extend(shx::search_path().split(';').filter(|s| !s.is_empty()).map(PathBuf::from));
    } else if let Some(dir) = plotstyle_folder::location() {
        dirs.push(dir.into());
    }
    dirs.into_iter().take(64).map(|dir| dir.join(leaf)).find(|p| crate::file_access::check_read(p).is_ok() && p.is_file())
}

pub(super) fn collect(
    d: &Drawing,
    host: &str,
    options: &serde_json::Value,
    searches: &mut usize,
    missing: &mut BTreeSet<String>,
) -> Result<Vec<(PathBuf, Kind)>, String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let used = props::text_styles_in_use(d).into_iter().map(|n| n.to_lowercase()).collect::<BTreeSet<_>>();
    let fonts = d
        .text_styles
        .iter()
        .filter(|s| used.contains(&s.name.to_lowercase()))
        .flat_map(|s| [s.font.as_str(), s.big_font.as_str()])
        .flat_map(|s| s.split(','))
        .chain(d.foreign.shape_files.iter().map(|(name, _)| name.as_str()))
        .chain(
            d.linetypes
                .iter()
                .flat_map(|lt| lt.pattern.iter())
                .filter_map(|part| part.style.as_deref())
                .filter(|s| s.to_ascii_lowercase().ends_with(".shx")),
        );
    let pages = d.layouts.iter().map(|l| &l.page).chain(d.model_page.iter()).chain(d.page_setups.iter().map(|s| &s.page));
    let plots = pages.flat_map(|p| [p.plot_style_table.as_str(), p.device.as_str()]);
    for (name, font) in fonts.map(|s| (s, true)).chain(plots.map(|s| (s, false))) {
        let name = name.trim();
        if name.is_empty() || !seen.insert((name, font)) {
            continue;
        }
        if seen.len() > 1024 || name.len() > 4096 {
            return Err("Too many support files".into());
        }
        let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let (kind, requested) = if font {
            if cadcraft_fonts::is_shx_name(name) {
                if !options["shx"].as_bool().unwrap_or(true) {
                    continue;
                }
                (Kind::Font, if ext.is_empty() { format!("{name}.shx") } else { name.into() })
            } else {
                if !options["systemFonts"].as_bool().unwrap_or(false) || !matches!(ext.as_str(), "" | "ttf" | "otf" | "ttc") {
                    continue;
                }
                (Kind::Font, name.into())
            }
        } else {
            if !options["plotStyles"].as_bool().unwrap_or(true) {
                continue;
            }
            match ext.as_str() {
                "ctb" | "stb" => (Kind::Style, name.to_owned()),
                "pc3" => (Kind::Device, name.to_owned()),
                _ => continue,
            }
        };
        let file = if kind == Kind::Font && Path::new(&requested).extension().is_none() {
            ttf::installed_font_path(&requested)
        } else {
            find(&requested, host, kind, searches).or_else(|| {
                if kind == Kind::Font && !requested.to_ascii_lowercase().ends_with(".shx") { ttf::installed_font_path(&requested) } else { None }
            })
        };
        if let Some(path) = file {
            out.push((path, kind));
        } else {
            missing.insert(requested.rsplit(['/', '\\']).next().unwrap_or(name).to_owned());
        }
    }
    Ok(out)
}
