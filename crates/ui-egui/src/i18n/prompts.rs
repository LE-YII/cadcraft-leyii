//! Localize presentation only: the command and its clickable options retain engine tokens.
use super::{CURRENT, t};
use cadcraft_engine::Prompt;

pub(crate) fn prompt_keyword(word: &str) -> String {
    if CURRENT.get() == "zh" {
        match word {
            "Yes" => return t("Yes (Y)").into(),
            "No" => return t("No (N)").into(),
            _ => {}
        }
        let translated = t(word);
        if translated != word {
            return format!("{translated}({word})");
        }
    }
    word.to_owned()
}

pub(crate) fn prompt_default(p: &Prompt) -> Option<String> {
    let d = p.default.as_deref()?;
    if !p.raw
        && (p.is_confirmation() || !p.accept.text)
        && let Some(k) = p.match_keyword(d)
        && CURRENT.get() == "zh"
    {
        return Some(t(&k).to_owned());
    }
    Some(d.to_owned())
}

pub(crate) fn prompt_message(p: &Prompt) -> String {
    if p.raw {
        return p.display();
    }
    let msg = t(&p.message);
    if CURRENT.get() == "zh" && msg == p.message {
        if let Some(snap) = msg.strip_suffix(" of")
            && (snap.starts_with('.') || cadcraft_engine::snap::mode::ALL.iter().any(|(_, name)| *name == snap))
        {
            return super::format("Specify {snap}", &[("snap", super::snap_label(snap).to_owned())]);
        }
        for template in PARAMETRIC {
            if let Some((prefix, suffix)) = template.split_once("{value}")
                && let Some(value) = msg.strip_prefix(prefix).and_then(|tail| tail.strip_suffix(suffix))
            {
                return super::format(template, &[("value", value.to_owned())]);
            }
        }
    }
    let mut text = msg.to_owned();
    if p.is_confirmation() && CURRENT.get() == "zh" && text.is_empty() {
        text.push_str(t("Yes/No"));
    }
    text
}

// Fixed English scaffolding only; never translate or reparse the captured drawing name.
const PARAMETRIC: &[&str] = &[
    "{value} already exists. Replace it?",
    r#"Enter name list of layer(s) for color {value}"#,
    r#"Enter name list of layer(s) for lineweight {value}mm"#,
    r#"Enter name list of layer(s) for transparency {value}%"#,
    r#"Group {value} is not selectable. Make it selectable?"#,
    r#"Group {value} is selectable. Make it unselectable?"#,
    r#"Purge block "{value}"?"#,
    r#"Purge dimension style "{value}"?"#,
    r#"Purge empty text object "{value}"?"#,
    r#"Purge group "{value}"?"#,
    r#"Purge layer "{value}"?"#,
    r#"Purge linetype "{value}"?"#,
    r#"Purge multileader style "{value}"?"#,
    r#"Purge multiline style "{value}"?"#,
    r#"Purge object "{value}"?"#,
    r#"Purge table style "{value}"?"#,
    r#"Purge text style "{value}"?"#,
    r#"Purge zero-length object "{value}"?"#,
    r#"Block "{value}" already exists. Redefine it?"#,
    r#"UCS "{value}" already exists. Replace it?"#,
    r#"Save changes to block "{value}"?"#,
    r#"Really want layer "{value}" (the CURRENT layer) off?"#,
    r#"ATTSYNC block {value}?"#,
    r#"Linetype {value} is already loaded. Reload it?"#,
    r#"Purge the unreferenced block definition {value}?"#,
    r#"{value} already exists, do you want to replace it?"#,
    r#"Attribute {value}: enter property to change"#,
    r#"Block {value}: enter an option"#,
    r#"Enter cell style name of table style {value}"#,
    r#"Enter datum reference {value}"#,
    r#"Enter description for block "{value}""#,
    r#"Enter direction for angle {value}"#,
    r#"Enter new path for "{value}""#,
    r#"Enter new value for dimension variable {value}"#,
    r#"Enter new value for {value}"#,
    r#"Enter new weight (current = {value})"#,
    r#"Enter plot offset in {value} (x,y)"#,
    r#"Enter plot scale (plotted {value}=drawing units)"#,
    r#"Enter text for cell {value} (=formula)"#,
    r#"Enter the name of the replacement block for {value}"#,
    r#"Enter the position of the first object to move (0-{value})"#,
    r#"Enter the position to move it to (0-{value})"#,
    r#"Enter value for {value}"#,
    r#"Property to ignore or compare again (ignored: {value})"#,
    r#"Specify {value} scale factor"#,
    r#"(need {value})"#,
    r#"Enter name list of layer(s) for linetype "{value}""#,
];
