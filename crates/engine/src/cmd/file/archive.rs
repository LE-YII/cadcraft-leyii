//! Standard ZIP with either verified relative references or byte-identical flat copies.
mod data;
mod rewrite;
mod support;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Root,
    Drawing,
    Image,
    Font,
    Style,
    Device,
    Data,
    NestedData,
}
impl Kind {
    fn folder(self) -> &'static str {
        match self {
            Self::Root => "",
            Self::Drawing => "Xrefs",
            Self::Image => "Images",
            Self::Font => "Fonts",
            Self::Style => "PlotStyles",
            Self::Device => "Plotters",
            Self::Data => "Data",
            Self::NestedData => "Xrefs/Data",
        }
    }
    fn accepts(self, ext: &str) -> bool {
        match self {
            Self::Root | Self::Drawing => matches!(ext, "dwg" | "dxf"),
            Self::Image => image::is_image_ext(ext),
            Self::Font => matches!(ext, "shx" | "ttf" | "otf" | "ttc"),
            Self::Style => matches!(ext, "ctb" | "stb"),
            Self::Device => ext == "pc3",
            Self::Data | Self::NestedData => matches!(ext, "csv" | "tsv" | "txt"),
        }
    }
}
use super::{MAX_DRAWING_BYTES, bad, check_output, io};
use crate::{
    Session,
    cmd::{blocks::xref, image},
    disk_stamp::DiskStamp,
};
use cadcraft_doc::read_control::ReadControl;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};
use zip::{ZipWriter, write::SimpleFileOptions};

pub(super) fn run(s: &mut Session, p: &Value) -> crate::Result<Value> {
    prepare(s, p)?.build(&ReadControl::default(), |_, _| {})?.finish(s)
}

/// A saved drawing and its access policy, detached from the UI session. Only
/// `Staged::finish` may publish; dropping an unanswered job discards its ZIP.
pub struct Task {
    uid: u64,
    root: PathBuf,
    stamp: Option<DiskStamp>,
    output: Option<PathBuf>,
    params: Value,
    roots: Option<Arc<crate::file_access::AutomationRoots>>,
}

pub struct Staged {
    task: Task,
    control: ReadControl,
    result: Value,
    temp: Option<tempfile::NamedTempFile>,
}

pub fn prepare(s: &Session, p: &Value) -> crate::Result<Task> {
    let st = s.state()?;
    let Some(root) = st.path.as_deref().filter(|_| !st.is_dirty()) else {
        return Err(bad("archive", "Save the drawing before archiving."));
    };
    let output = p.get("path").map(|v| v.as_str().ok_or_else(|| bad("archive", "Expected a ZIP path."))).transpose()?;
    if let Some(path) = output {
        check_output(s, "archive", path)?;
        if !path.to_ascii_lowercase().ends_with(".zip") {
            return Err(bad("archive", "Expected a ZIP path."));
        }
    }
    Ok(Task {
        uid: st.uid,
        root: root.into(),
        stamp: st.disk,
        output: output.map(PathBuf::from),
        params: p.clone(),
        roots: crate::file_access::current(),
    })
}

impl Task {
    pub fn build(self, control: &ReadControl, mut progress: impl FnMut(usize, &str)) -> crate::Result<Staged> {
        let (result, temp) =
            crate::file_access::confine(self.roots.as_ref(), || collect(&self, control, &mut progress)).map_err(|e| bad("archive", e.to_string()))?;
        Ok(Staged { task: self, control: control.clone(), result, temp })
    }
}

impl Staged {
    pub fn finish(self, session: &Session) -> crate::Result<Value> {
        let st = session.state()?;
        if self.control.cancelled() {
            return Err(bad("archive", "Archive cancelled."));
        }
        if st.uid != self.task.uid
            || st.is_dirty()
            || st.disk != self.task.stamp
            || st.path.as_deref().map(Path::new) != Some(self.task.root.as_path())
        {
            return Err(bad("archive", "Drawing changed; review the archive again."));
        }
        if let (Some(temp), Some(dest)) = (self.temp, self.task.output) {
            crate::file_access::confine(self.task.roots.as_ref(), || crate::file_access::check_write(&dest)).map_err(|e| bad("archive", e))?;
            temp.persist_noclobber(dest).map_err(|e| bad("archive", e.error.to_string()))?;
        }
        Ok(self.result)
    }
}

type Collected = Result<(Value, Option<tempfile::NamedTempFile>), Box<dyn std::error::Error>>;
const COPY_FAILED: &str = "Archive copy verification failed: ";

/// Only a failed rewrite permits offering the user an unchanged copy. Do not
/// suggest it for cancelled jobs, changed inputs, I/O or permission errors.
pub fn copy_failure(error: &crate::EngineError) -> Option<&str> {
    let crate::EngineError::BadParams { cmd, msg } = error else { return None };
    if cmd != "archive" {
        return None;
    }
    msg.strip_prefix(COPY_FAILED)
}

const REPORT: &str = "归档报告.txt";
const CHANGED: &str = "References changed; review the archive again.";

fn collect(task: &Task, control: &ReadControl, progress: &mut dyn FnMut(usize, &str)) -> Collected {
    let (root, stamp, output, params) = (task.root.as_path(), task.stamp, task.output.as_deref(), &task.params);
    let mut tables = data::Links::new(params)?;
    let mut snapshot = BTreeMap::new();
    if control.cancelled() {
        return Err("Archive cancelled.".into());
    }
    let organized = params["organized"].as_bool().unwrap_or(true);
    let expected = params.get("files");
    let mut entries = Vec::new();
    let mut missing = std::collections::BTreeSet::new();
    let reader = io().ok_or("Drawing reader unavailable")?.read;
    let temp =
        output.map(|p| tempfile::NamedTempFile::new_in(p.parent().filter(|x| !x.as_os_str().is_empty()).unwrap_or(Path::new(".")))).transpose()?;
    let mut zip = temp.as_ref().map(|t| t.reopen().map(ZipWriter::new)).transpose()?;
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut pending = VecDeque::from([(root.to_owned(), Kind::Root)]);
    let mut names = BTreeMap::new();
    let mut files = Vec::new();
    let mut issues = Vec::new();
    let mut unsupported_version = false;
    let mut searches = 64;
    let mut remaining = 1024usize << 20;
    let mut refs = 0;
    crate::file_access::check_read(root)?;
    let real_root = root.canonicalize()?;
    while let Some((file, kind)) = pending.pop_front() {
        if control.cancelled() {
            return Err("Archive cancelled.".into());
        }
        let drawing = matches!(kind, Kind::Root | Kind::Drawing);
        let path = file.to_str().ok_or("Invalid file path")?;
        let name = file.file_name().and_then(|n| n.to_str()).ok_or("Invalid file name")?;
        if name.contains(['/', '\\', ':', '\n', '\r']) || name.ends_with([' ', '.']) {
            return Err("Invalid ZIP entry name".into());
        }
        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        if !kind.accepts(&ext) {
            issues.push(path.to_owned());
            continue;
        }
        crate::file_access::check_read(&file)?;
        let real = file.canonicalize()?;
        crate::file_access::check_read(&real)?;
        let entry = if organized && kind != Kind::Root { format!("{}/{name}", kind.folder()) } else { name.to_owned() };
        if entry.eq_ignore_ascii_case(REPORT) {
            issues.push(format!("{REPORT} ↔ {path}"));
            continue;
        }
        if let Some(prev) = names.insert(entry.to_lowercase(), real.clone()) {
            if prev != real {
                issues.push(format!("{} ↔ {path}", prev.display()));
            }
            continue;
        }
        if !real.is_file() {
            return Err(format!("Not a regular file: {path}").into());
        }
        entries.push(entry.clone());
        files.push(path.to_owned());
        progress(entries.len(), name);
        let limit = if matches!(kind, Kind::Data | Kind::NestedData) { crate::cmd::table::MAX_LINK_BYTES } else { MAX_DRAWING_BYTES };
        let data = crate::capped_read::read_capped_with(&real, remaining.min(limit), control).map_err(|e| format!("{path}: {e}"))?;
        remaining = remaining.checked_sub(data.len()).ok_or("Archive size limit")?;
        let actual = DiskStamp::of(&data);
        if file == root && stamp.is_some_and(|v| v != actual) {
            return Err("Drawing changed on disk; reopen it before archiving.".into());
        }
        let token = actual.review_token();
        if params.get("snapshot").is_some_and(|v| v.get(&entry).and_then(Value::as_str) != Some(&token)) {
            return Err(CHANGED.into());
        }
        snapshot.insert(entry.clone(), token);
        let mut candidate = None;
        if drawing {
            let mut d = reader(&data, path).map_err(|e| format!("{path}: {e}"))?;
            let changed_tables = tables.collect(&mut d, &file, kind, organized, &mut pending, &mut refs)?;
            let assets = support::collect(&d, path, params, &mut searches, &mut missing)?;
            refs += assets.len();
            if refs > 4096 || missing.len() > 4096 {
                return Err("Too many references".into());
            }
            pending.extend(assets);
            let mut links = BTreeMap::new();
            let mut pictures = BTreeMap::new();
            let drawings = d.blocks.values().filter_map(|b| b.xref_path.clone()).map(|p| (p, true));
            for (link, is_drawing) in drawings.chain(image::paths(&d).into_iter().map(|p| (p, false))) {
                refs += 1;
                if refs > 4096 {
                    return Err("Too many references".into());
                }
                if let Some(found) = xref::find_file_within(&link, Some(path), &mut searches) {
                    let target = if is_drawing { Kind::Drawing } else { Kind::Image };
                    let leaf = found.file_name().and_then(|n| n.to_str()).ok_or("Invalid reference name")?;
                    if organized {
                        let to_root = is_drawing && found.canonicalize()? == real_root;
                        let prefix = match (kind == Kind::Root, is_drawing, to_root) {
                            (true, _, true) => "./",
                            (false, _, true) => "../",
                            (true, true, _) => "./Xrefs/",
                            (true, false, _) => "./Images/",
                            (false, true, _) => "./",
                            (false, false, _) => "../Images/",
                        };
                        let relative = format!("{prefix}{leaf}");
                        if relative != link {
                            if is_drawing {
                                links.insert(link, relative);
                            } else {
                                pictures.insert(link, relative);
                            }
                        }
                        if to_root {
                            continue;
                        }
                    }
                    pending.push_back((found, target));
                } else {
                    issues.push(format!("{name} → {link}"));
                }
            }
            if control.cancelled() {
                return Err("Archive cancelled.".into());
            }
            if changed_tables || !links.is_empty() || !pictures.is_empty() {
                if rewrite::version(&d, path, &data).is_none() {
                    unsupported_version = true;
                    issues.push(format!("{name}: {}", d.header.str("ACADVER", "?")));
                } else if zip.is_some() && issues.is_empty() {
                    candidate = Some(rewrite::copy(d, path, &data, &links, &pictures).map_err(|e| format!("{COPY_FAILED}{name}: {e}"))?);
                }
            }
        }
        if let Some(bytes) = candidate.as_ref() {
            remaining = remaining.checked_sub(bytes.len().saturating_sub(data.len())).ok_or("Archive size limit")?;
        }
        if let Some(z) = &mut zip {
            z.start_file(entry, options)?;
            for chunk in candidate.as_deref().unwrap_or(&data).chunks(512 << 10) {
                if control.cancelled() {
                    return Err("Archive cancelled.".into());
                }
                z.write_all(chunk)?;
            }
        }
    }
    files.sort();
    entries.sort();
    if !tables.approved.is_subset(&tables.available) {
        return Err(CHANGED.into());
    }
    let result = json!({
        "root": root, "files": files, "entries": entries, "snapshot": snapshot,
        "issues": issues, "unsupportedVersion": unsupported_version, "missing": missing,
        "availableDataLinks": tables.available, "dataLinks": tables.approved, "omittedDataLinks": tables.omitted,
        "organized": organized, "shx": params["shx"], "plotStyles": params["plotStyles"], "systemFonts": params["systemFonts"],
    });
    if let Some(mut z) = zip {
        if !issues.is_empty() {
            return Err(format!("Unresolved references: {}", issues.join("; ")).into());
        }
        if expected.is_some_and(|v| v != &result["files"]) || params.get("snapshot").is_some_and(|v| v != &result["snapshot"]) {
            return Err(CHANGED.into());
        }
        z.start_file(REPORT, options)?;
        writeln!(z, "\u{feff}CADCraft ARCHIVE — {}\r\n{}", if organized { "整理归档" } else { "原样归档" }, entries.join("\r\n"))?;
        for item in missing {
            writeln!(z, "未收集：{item}")?;
        }
        for item in tables.omitted {
            writeln!(z, "未收集的数据链接：{item}")?;
        }
        if !organized && !tables.approved.is_empty() {
            writeln!(z, "原样归档未修改数据链接路径，解压后可能需要重新链接。")?;
        }
        z.finish()?.sync_all()?;
    }
    Ok((result, temp))
}
