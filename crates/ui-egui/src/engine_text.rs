//! Engine messages as the command line shows them.
//!
//! The engine's error sentences are protocol text: scripts, the control channel and agents match
//! on them, so the log itself stays English. This module turns a log line into the words the
//! current interface language shows.
//!
//! A line is only reworded when the catalog has a translation for it: English (and any language
//! that has not translated these strings yet) keeps the engine's own sentence.

use std::borrow::Cow;

/// The line as the command history should show it: translated when its shape is known, and
/// unchanged otherwise.
pub fn shown(line: &str) -> Cow<'_, str> {
    if let Some((command, message)) = bad_params(line) {
        return match with_command(command, &message_text(message)) {
            Some(text) => Cow::Owned(text),
            None => Cow::Borrowed(line),
        };
    }
    match sentence(line) {
        Some(text) => Cow::Owned(text),
        None => Cow::Borrowed(line),
    }
}

/// `invalid parameters for `cmd`: what is wrong` as its two parts.
fn bad_params(s: &str) -> Option<(&str, &str)> {
    s.strip_prefix("invalid parameters for `")?.split_once("`: ")
}

/// `Invalid parameters for {command}: {message}`, or nothing when the catalog has no translation.
fn with_command(command: &str, message: &str) -> Option<String> {
    const SOURCE: &str = "Invalid parameters for {command}: {message}";
    if crate::tl!("Invalid parameters for {command}: {message}") == SOURCE {
        return None;
    }
    Some(crate::tf!("Invalid parameters for {command}: {message}", command = command, message = message))
}

/// The wrapper shapes every command failure has, plus the parameter messages worth naming.
/// `None` leaves the line as the engine wrote it.
fn sentence(s: &str) -> Option<String> {
    if let Some(cmd) = s.strip_prefix("unknown command `").and_then(|rest| rest.strip_suffix('`')) {
        const SOURCE: &str = "Unknown command: {command}";
        if crate::tl!("Unknown command: {command}") == SOURCE {
            return None;
        }
        return Some(crate::tf!("Unknown command: {command}", command = cmd));
    }
    if let Some((cmd, why)) = s.strip_prefix("command `").and_then(|rest| rest.split_once("` is not available right now: ")) {
        const SOURCE: &str = "Command {command} is not available right now: {why}";
        if crate::tl!("Command {command} is not available right now: {why}") == SOURCE {
            return None;
        }
        return Some(crate::tf!("Command {command} is not available right now: {why}", command = cmd, why = message_text(why)));
    }
    if let Some((cmd, why)) = s.strip_prefix("internal error in `").and_then(|rest| rest.split_once("` (the drawing was kept as it was): ")) {
        const SOURCE: &str = "Internal error in {command} (the drawing was kept as it was): {why}";
        if crate::tl!("Internal error in {command} (the drawing was kept as it was): {why}") == SOURCE {
            return None;
        }
        return Some(crate::tf!("Internal error in {command} (the drawing was kept as it was): {why}", command = cmd, why = message_text(why)));
    }
    match s {
        "no active document" if crate::tl!("No active document") != "No active document" => Some(crate::tl!("No active document").to_string()),
        _ => None,
    }
}

/// A parameter message: the shapes worth naming, the rest pass through.
fn message_text(msg: &str) -> String {
    const NO_PLAN: &str = "no plan in this drawing: use plan.new or plan.open first";
    const NO_PLAN_SHOWN: &str = "This drawing has no plan yet: use plan.new or plan.open first";
    if msg == NO_PLAN && crate::tl!("This drawing has no plan yet: use plan.new or plan.open first") != NO_PLAN_SHOWN {
        return crate::tl!("This drawing has no plan yet: use plan.new or plan.open first").to_string();
    }
    msg.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::with_language;

    #[test]
    fn the_command_wrappers_are_translated() {
        let zh = |s: &str| with_language("zh", || shown(s).to_string());
        assert_eq!(zh("unknown command `nope`"), "未知命令：nope");
        assert_eq!(zh("no active document"), "没有打开的图形");
        assert_eq!(zh("command `mirror` is not available right now: select objects first"), "命令 mirror 现在不可用：select objects first");
        assert!(zh("invalid parameters for `line`: `p1` and `p2` are the same point").starts_with("命令 line 的参数无效："));
        assert!(zh("invalid parameters for `plinedit`: no plan in this drawing: use plan.new or plan.open first").contains("还没有平面"));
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
        let de = with_language("de", || shown("unknown command `nope`").to_string());
        assert_eq!(de, "unknown command `nope`");
    }
}
