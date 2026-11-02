//! Engine messages as the command line shows them.
//!
//! The engine's error sentences are protocol text: scripts, the control channel and agents match
//! on them, so the log itself stays English. This module turns a log line into the words the
//! current interface language shows. `plan.import` also appends a machine-readable reason after
//! [`ERROR_DETAIL`] — a marker no user should ever see — and that reason is what makes a real
//! explanation possible in the reader's own language.
//!
//! A line is only reworded when the catalog has a translation for it: English (and any language
//! that has not translated these strings yet) keeps the engine's own sentence, minus the marker.

use std::borrow::Cow;

use cadcraft_engine::cmd::plan::ERROR_DETAIL;
use serde_json::Value;

const UNREADABLE_BODY: &str = "The image cannot be decoded: it is not a PNG or JPEG this build reads";
const NO_WALLS: &str = "No walls were recognised in this picture";

/// The line as the command history should show it: translated when its shape is known, and
/// unchanged otherwise (bar the marker).
pub fn shown(line: &str) -> Cow<'_, str> {
    let (body, detail) = match line.split_once(ERROR_DETAIL) {
        Some((body, detail)) => (body, serde_json::from_str::<Value>(detail).ok()),
        None => (line, None),
    };
    // A structured reason is the best account: word it, then name the command it came from.
    if let Some(reason) = detail.as_ref().and_then(reason) {
        return Cow::Owned(match bad_params(body) {
            Some((command, _)) => with_command(command, &reason).unwrap_or(reason),
            None => reason,
        });
    }
    if let Some((command, message)) = bad_params(body) {
        return match with_command(command, &message_text(message)) {
            Some(text) => Cow::Owned(text),
            None => Cow::Borrowed(body),
        };
    }
    match sentence(body) {
        Some(text) => Cow::Owned(text),
        None => Cow::Borrowed(body),
    }
}

/// The English sentence alone, for places that hand the line to a script rather than to a user.
pub fn plain(line: &str) -> &str {
    line.split_once(ERROR_DETAIL).map_or(line, |(body, _)| body)
}

/// `invalid parameters for `cmd`: what is wrong` as its two parts.
fn bad_params(s: &str) -> Option<(&str, &str)> {
    s.strip_prefix("invalid parameters for `")?.split_once("`: ")
}

/// `Invalid parameters for {command}: {message}`, or nothing when the catalog has no translation.
fn with_command(command: &str, message: &str) -> Option<String> {
    if crate::tl!("Invalid parameters for {command}: {message}") == "Invalid parameters for {command}: {message}" {
        return None;
    }
    Some(crate::tf!("Invalid parameters for {command}: {message}", command = command, message = message))
}

/// The wrapper shapes every command failure has, plus the parameter messages worth naming.
/// `None` leaves the line as the engine wrote it.
fn sentence(s: &str) -> Option<String> {
    if let Some(cmd) = s.strip_prefix("unknown command `").and_then(|rest| rest.strip_suffix('`')) {
        if crate::tl!("Unknown command: {command}") == "Unknown command: {command}" {
            return None;
        }
        return Some(crate::tf!("Unknown command: {command}", command = cmd));
    }
    if let Some((cmd, why)) = s.strip_prefix("command `").and_then(|rest| rest.split_once("` is not available right now: ")) {
        if crate::tl!("Command {command} is not available right now: {why}") == "Command {command} is not available right now: {why}" {
            return None;
        }
        return Some(crate::tf!("Command {command} is not available right now: {why}", command = cmd, why = message_text(why)));
    }
    if let Some((cmd, why)) = s.strip_prefix("internal error in `").and_then(|rest| rest.split_once("` (the drawing was kept as it was): ")) {
        let source = "Internal error in {command} (the drawing was kept as it was): {why}";
        if crate::tl!("Internal error in {command} (the drawing was kept as it was): {why}") == source {
            return None;
        }
        return Some(crate::tf!("Internal error in {command} (the drawing was kept as it was): {why}", command = cmd, why = message_text(why)));
    }
    match s {
        "no active document" if crate::tl!("No active document") != "No active document" => Some(crate::tl!("No active document").to_string()),
        _ => None,
    }
}

/// A parameter message: the two shapes that name a setting matter, the rest pass through.
fn message_text(msg: &str) -> String {
    if let Some(reason) = msg.strip_prefix("cannot read the image: ") {
        if crate::tl!("Cannot read the image: {reason}") != "Cannot read the image: {reason}" {
            return crate::tf!("Cannot read the image: {reason}", reason = reason);
        }
    }
    if msg == "no plan in this drawing: use plan.new or plan.import first"
        && crate::tl!("This drawing has no plan yet: use plan.new or plan.import first")
            != "This drawing has no plan yet: use plan.new or plan.import first"
    {
        return crate::tl!("This drawing has no plan yet: use plan.new or plan.import first").to_string();
    }
    msg.to_string()
}

/// The structured reason `plan.import` appended, said as a sentence — or nothing when this
/// language has not translated the explanation.
fn reason(v: &Value) -> Option<String> {
    match v.get("kind")?.as_str()? {
        "noWalls" if crate::tl!("No walls were recognised in this picture") != NO_WALLS => Some(no_walls(v)),
        "badSize" => {
            let size = (v.get("width")?.as_u64()?, v.get("height")?.as_u64()?);
            if v.get("tooBig").and_then(Value::as_bool).unwrap_or(false) {
                let source = "The image is {width}×{height}: larger than the {limit} pixel limit";
                if crate::tl!("The image is {width}×{height}: larger than the {limit} pixel limit") == source {
                    return None;
                }
                Some(crate::tf!(
                    "The image is {width}×{height}: larger than the {limit} pixel limit",
                    width = size.0,
                    height = size.1,
                    limit = v.get("limit").and_then(Value::as_u64).unwrap_or(0)
                ))
            } else {
                let source = "The image is {width}×{height}, too small to read";
                if crate::tl!("The image is {width}×{height}, too small to read") == source {
                    return None;
                }
                Some(crate::tf!("The image is {width}×{height}, too small to read", width = size.0, height = size.1))
            }
        }
        "unreadable" if crate::tl!("The image cannot be decoded: it is not a PNG or JPEG this build reads") != UNREADABLE_BODY => {
            Some(crate::tl!("The image cannot be decoded: it is not a PNG or JPEG this build reads").to_string())
        }
        _ => None,
    }
}

/// Why nothing was recognised, and what to try — the same account the engine gives in English.
fn no_walls(v: &Value) -> String {
    let count = |key: &str| v.get(key).and_then(Value::as_u64).unwrap_or(0);
    let ink = match v.get("foreground").and_then(Value::as_str) {
        Some("light") => crate::tl!("light ink on a dark background"),
        _ => crate::tl!("dark ink on a light background"),
    };
    let mut text = crate::tl!("No walls were recognised in this picture").to_string();
    text.push_str(&crate::tf!("(read as {ink}, runs of at least {length} px)", ink = ink, length = count("minRun")));
    let thick = count("tooThick");
    let short = count("tooShort");
    if thick > 0 && short == 0 {
        text.push_str(&crate::tf!(
            "; {n} runs were too thick to be a wall face: the plan may draw walls as solid bands, which needs `solidWalls`, or the picture is too small to resolve them",
            n = thick
        ));
    } else if short > 0 && thick == 0 {
        text.push_str(&crate::tf!("; {n} runs were shorter than that: try a larger picture or a smaller `minRunFraction`", n = short));
    } else if count("unpaired") > 0 && count("strokes") > 0 {
        text.push_str(&crate::tf!(
            "; {n} lines were found but no two sat a wall's thickness apart: set the wall thickness range to match the drawing, or pass `mmPerPixel` so thicknesses are in real units",
            n = count("strokes")
        ));
    } else {
        text.push_str(crate::tl!("; is this a floor plan? A key, a site map or a photo of a building will not read as one"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::with_language;
    use serde_json::json;

    /// A `plan.import` failure as the engine logs it.
    fn import_failure(detail: Value) -> String {
        format!("invalid parameters for `plan.import`: no walls were recognised in this picture{ERROR_DETAIL}{detail}")
    }

    fn no_walls_line() -> String {
        import_failure(json!({
            "kind": "noWalls",
            "foreground": "dark",
            "minRun": 72,
            "strokes": 40,
            "tooThick": 0,
            "tooShort": 40,
            "unpaired": 0,
        }))
    }

    #[test]
    fn an_import_failure_explains_itself_in_chinese() {
        let line = no_walls_line();
        let text = with_language("zh", || shown(&line).to_string());
        assert!(text.contains("图片里没有识别到墙体"), "{text}");
        assert!(text.contains("浅底深线"), "{text}");
        assert!(text.contains("72"), "{text}");
        assert!(text.contains("40 条线短于这个长度"), "{text}");
        assert!(text.contains("plan.import"), "{text}");
        assert!(!text.contains("no walls were recognised"), "{text}");
        assert!(!text.contains(ERROR_DETAIL), "the marker must never be shown: {text}");
    }

    #[test]
    fn a_thick_stroke_failure_names_the_setting_to_turn_on() {
        let line = import_failure(json!({
            "kind": "noWalls", "foreground": "light", "minRun": 48,
            "strokes": 0, "tooThick": 12, "tooShort": 0, "unpaired": 0,
        }));
        let text = with_language("zh", || shown(&line).to_string());
        assert!(text.contains("深底浅线"), "{text}");
        assert!(text.contains("solidWalls"), "{text}");
    }

    #[test]
    fn an_image_size_failure_says_which_limit_was_crossed() {
        let big = import_failure(json!({"kind": "badSize", "width": 9000, "height": 8000, "tooBig": true, "limit": 64000000}));
        let text = with_language("zh", || shown(&big).to_string());
        assert!(text.contains("9000×8000"), "{text}");
        assert!(text.contains("64000000"), "{text}");
        let small = import_failure(json!({"kind": "badSize", "width": 4, "height": 4, "tooBig": false}));
        assert!(with_language("zh", || shown(&small).to_string()).contains("太小"));
    }

    #[test]
    fn the_ordinary_wrappers_are_translated() {
        let zh = |s: &str| with_language("zh", || shown(s).to_string());
        assert_eq!(zh("unknown command `nope`"), "未知命令：nope");
        assert_eq!(zh("no active document"), "没有打开的图形");
        assert_eq!(zh("command `mirror` is not available right now: select objects first"), "命令 mirror 现在不可用：select objects first");
        assert!(zh("invalid parameters for `line`: `p1` and `p2` are the same point").starts_with("命令 line 的参数无效："));
        assert!(zh("invalid parameters for `imageattach`: cannot read the image: bad header").contains("无法读取图片"));
        assert!(zh("invalid parameters for `plinedit`: no plan in this drawing: use plan.new or plan.import first").contains("还没有平面"));
    }

    #[test]
    fn english_and_untranslated_languages_keep_the_engine_words() {
        let en = |s: &str| with_language("en", || shown(s).to_string());
        assert_eq!(en("unknown command `nope`"), "unknown command `nope`");
        assert_eq!(en("Line: 3 lines drawn"), "Line: 3 lines drawn");
        assert_eq!(
            en("invalid parameters for `line`: `p1` and `p2` are the same point"),
            "invalid parameters for `line`: `p1` and `p2` are the same point"
        );
        // A language without these strings also keeps the engine's sentence, marker stripped.
        let line = no_walls_line();
        let de = with_language("de", || shown(&line).to_string());
        assert!(de.contains("no walls were recognised"), "{de}");
        assert!(!de.contains(ERROR_DETAIL), "{de}");
    }

    #[test]
    fn a_detail_nothing_understands_is_dropped_not_shown() {
        let line = "invalid parameters for `plan.import`: something odd\u{0}{not json";
        let line = &line.replace('\u{0}', &ERROR_DETAIL.to_string());
        let text = with_language("zh", || shown(line).to_string());
        assert!(text.contains("something odd"), "{text}");
        assert!(!text.contains(ERROR_DETAIL), "{text}");
        assert!(!text.contains("not json"), "{text}");
        assert_eq!(plain(&no_walls_line()), "invalid parameters for `plan.import`: no walls were recognised in this picture");
    }
}
