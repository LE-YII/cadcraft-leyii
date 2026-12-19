//! One ordered set of INSERT questions for both the command line and the dialog.
use crate::{Accept, AttribAsk, AttribEntry, Input, Prompt, Session};
use cadcraft_doc::{Block, EntityKind};
use serde_json::{Map, Value};

#[derive(Default)]
pub(super) struct Questions {
    rows: Vec<AttribAsk>,
    // Index the Verify pass once. Duplicate tags still have distinct prompts.
    verify: Vec<usize>,
    next: usize,
    dialog: bool,
    pub(super) values: Map<String, Value>,
}

impl Questions {
    pub(super) fn for_block(block: &Block, dialog: bool) -> Self {
        let mut questions = Self { dialog, ..Self::default() };
        for e in block.entities.iter() {
            let EntityKind::AttDef(a) = &e.kind else { continue };
            if a.constant || a.modes.preset {
                continue;
            }
            if a.modes.verify {
                questions.verify.push(questions.rows.len());
            }
            questions.rows.push(AttribAsk { tag: a.tag.clone(), prompt: a.prompt.clone(), default: a.text.value.clone(), verify: a.modes.verify });
        }
        questions
    }

    fn current(&self) -> Option<&AttribAsk> {
        // First ask every row, then revisit just the Verify rows in definition order.
        let index = match self.next.checked_sub(self.rows.len()) {
            None => self.next,
            Some(i) => *self.verify.get(i)?,
        };
        self.rows.get(index)
    }

    pub(super) fn pending(&self, s: &mut Session) -> bool {
        if self.current().is_none() {
            return false;
        }
        if self.next == 0 {
            s.echo("Enter attribute values");
        } else if self.next == self.rows.len() {
            s.echo("Verify attribute values");
        }
        true
    }

    pub(super) fn prompt(&self) -> Prompt {
        let Some(row) = self.current() else { return Prompt::new("Enter attribute value", Accept::TEXT) };
        let label = if row.prompt.is_empty() { "Enter attribute value" } else { &row.prompt };
        let prompt = Prompt::new(label, Accept::TEXT);
        if self.next >= self.rows.len() {
            let typed = self.values.get(&row.tag).and_then(Value::as_str).unwrap_or_default();
            prompt.default(typed)
        } else if row.default.is_empty() {
            // Don't show an empty default during the first pass.
            prompt
        } else {
            prompt.default(&row.default)
        }
    }

    /// Clicks don't answer text questions. Enter accepts the default on the first
    /// pass, and keeps the typed value on the Verify pass.
    pub(super) fn answer(&mut self, input: Input) -> bool {
        let Some(row) = self.current() else { return false };
        let verifying = self.next >= self.rows.len();
        let value = match input {
            Input::Text(t) => Some(t),
            Input::Point(_) => return false,
            Input::Enter if verifying => None,
            _ if verifying => return false,
            _ => Some(row.default.clone()),
        };
        if let Some(value) = value {
            self.values.insert(row.tag.clone(), Value::String(value));
        }
        self.next += 1;
        true
    }

    pub(super) fn entry(&self, name: &str) -> Option<AttribEntry> {
        // Once an answer was typed, the command line owns the remaining questions.
        (self.dialog && self.next == 0 && !self.rows.is_empty()).then(|| AttribEntry::idle(name.to_string(), self.rows.clone()))
    }
}
