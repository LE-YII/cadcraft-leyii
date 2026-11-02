//! CADCraft's built-in agent.
//!
//! The agent is a tool-calling loop over an OpenAI-compatible chat-completions endpoint. It is
//! not a second implementation of the drawing commands: it calls the same engine commands the
//! command line, MCP and the control channel use, through [`Toolset`]:
//!
//! ```text
//! user: 把这张平面图整理成 CAD
//!   → plan_import   (the picture becomes a draft plan)
//!   → plan_view     (the agent looks at the annotated picture)
//!   → plan_edit     (object-level corrections, by id)
//!   → plan_view     (look again, until it matches the underlay)
//!   → plan_build    (the parameters become walls and openings)
//! ```
//!
//! Looking at the picture is the point. `plan_view` returns a PNG as an image content part, so
//! the model reasons over a picture with named objects and a metre grid instead of over
//! coordinates. Its edits are object-level (`W1 offset +120`), never raw geometry.
//!
//! The provider is whatever the user configures (a local server, a gateway, a hosted API): the
//! protocol is the one every OpenAI-compatible server speaks.

use std::collections::BTreeMap;

use cadcraft_engine::Session;
use serde_json::{Value, json};

pub mod tools;

pub use tools::{ToolCall, ToolError, Toolset};

/// How the agent talks to its model.
#[derive(Clone, Debug)]
pub struct AgentConfig {
    /// The chat-completions URL, e.g. `https://example.test/v1/chat/completions`.
    pub endpoint: String,
    pub model: String,
    /// The bearer token, when the endpoint wants one.
    pub api_key: Option<String>,
    /// The most tool-calling turns before the run stops (a guard against a loop).
    pub max_steps: usize,
    /// The most tokens one reply may use.
    pub max_tokens: u32,
    pub temperature: f64,
    /// Write each step's tool calls to the log (a run's audit trail).
    pub verbose: bool,
}

impl Default for AgentConfig {
    fn default() -> Self {
        AgentConfig {
            endpoint: std::env::var("CADCRAFT_AGENT_ENDPOINT").unwrap_or_else(|_| "https://api.openai.com/v1/chat/completions".into()),
            model: std::env::var("CADCRAFT_AGENT_MODEL").unwrap_or_else(|_| "gpt-4o".into()),
            api_key: std::env::var("CADCRAFT_AGENT_KEY").ok().filter(|k| !k.trim().is_empty()),
            max_steps: 24,
            max_tokens: 2048,
            temperature: 0.1,
            verbose: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("{0}")]
    Config(String),
    #[error("the model endpoint failed: {0}")]
    Http(String),
    #[error("the model reply could not be read: {0}")]
    Reply(String),
    #[error("the agent stopped after {0} steps without finishing")]
    StepLimit(usize),
}

pub type Result<T> = std::result::Result<T, AgentError>;

/// One message in the conversation, in the OpenAI wire shape.
#[derive(Clone, Debug)]
struct Message {
    role: &'static str,
    content: Value,
    /// A tool call the model asked for (`assistant` messages).
    tool_calls: Option<Value>,
    /// Which call this message answers (`tool` messages).
    tool_call_id: Option<String>,
}

/// What a finished run produced.
#[derive(Clone, Debug)]
pub struct AgentRun {
    /// The model's closing text, if it wrote one.
    pub summary: String,
    /// Every tool call made, in order, with its arguments.
    pub calls: Vec<(String, Value)>,
    pub steps: usize,
}

/// The agent's system prompt: how to work a plan.
pub fn system_prompt() -> String {
    format!(
        "You are CADCraft's drawing assistant, working inside a CAD application.\n\
         A building plan is a parametric model: axes (A1…), walls (W1…), openings (O1…, doors and windows), \
         spaces (S1…) and labels (T1…). You never move raw lines: you change parameters by id.\n\
         \n\
         Work in this order:\n\
         1. `plan_import` with the image to get a draft. `plan_inspect` shows every id and its parameters.\n\
         2. `plan_view` to see the plan drawn with ids and a metre grid. Compare it with the picture you were given.\n\
         3. `plan_edit` to correct it. One command per line, never coordinates for an existing object:\n\
         {help}\n\
         4. `plan_spaces` to label rooms, then `S1 name 客厅` for each one you can read.\n\
         5. `plan_build` to draw the walls, openings and rooms as CAD objects.\n\
         \n\
         Rules that matter:\n\
         - When a dimension is ambiguous, round it the way construction does: a wall length of 5931 becomes 5900 or 6000, \
         a wall thickness 198 becomes 200. Say what you rounded.\n\
         - A window centred on a wall's face is centred: measure the opening, do not nudge it.\n\
         - If `plan_edit` rejects a line, read the reason, fix that line and send it again. Do not send the whole script again.\n\
         - After every few edits, call `plan_view` again; ids in the picture are the ones the commands take.\n\
         - Say what you did in Chinese, briefly, and name the ids you changed.",
        help = cadcraft_plan::edit_help()
    )
}

/// Run the agent until it stops calling tools. `task` is the user's request; `tools` is how it
/// reaches the drawing (a [`Session`] in this process, or a control connection).
pub fn run(cfg: &AgentConfig, tools: &mut dyn Toolset, task: &str) -> Result<AgentRun> {
    if cfg.endpoint.trim().is_empty() {
        return Err(AgentError::Config("no endpoint: set CADCRAFT_AGENT_ENDPOINT or --endpoint".into()));
    }
    if cfg.model.trim().is_empty() {
        return Err(AgentError::Config("no model: set CADCRAFT_AGENT_MODEL or --model".into()));
    }
    let mut messages = vec![
        Message { role: "system", content: Value::String(system_prompt()), tool_calls: None, tool_call_id: None },
        Message { role: "user", content: Value::String(task.to_string()), tool_calls: None, tool_call_id: None },
    ];
    let mut calls = Vec::new();
    for step in 0..cfg.max_steps {
        let reply = complete(cfg, &messages)?;
        let choice = reply.get("choices").and_then(Value::as_array).and_then(|a| a.first()).ok_or_else(|| AgentError::Reply("no choices".into()))?;
        let message = choice.get("message").ok_or_else(|| AgentError::Reply("no message".into()))?;
        let text = message.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let requested: Vec<Value> = message.get("tool_calls").and_then(Value::as_array).cloned().unwrap_or_default();
        if requested.is_empty() {
            return Ok(AgentRun { summary: text, calls, steps: step + 1 });
        }
        // The assistant turn is recorded exactly as the endpoint wrote it; the tool results then
        // answer each call by id, as the protocol requires.
        messages.push(Message {
            role: "assistant",
            content: message.get("content").cloned().unwrap_or(Value::Null),
            tool_calls: Some(Value::Array(requested.clone())),
            tool_call_id: None,
        });
        for call in &requested {
            let id = call.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            let function = call.get("function").cloned().unwrap_or(Value::Null);
            let name = function.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let args = function.get("arguments").and_then(Value::as_str).map(parse_arguments).transpose()?.unwrap_or(Value::Null);
            if cfg.verbose {
                log::info!("agent tool {name} {args}");
            }
            calls.push((name.clone(), args.clone()));
            let result = tools.call(&name, &args);
            let body = match result {
                Ok(v) => v,
                Err(e) => json!({"error": e.to_string(), "hint": "fix the input and call the tool again"}),
            };
            let (content, image) = split_image(body);
            let content = if let Some(png) = image {
                // A picture is a content part, so the model can look at what it drew.
                json!([
                    {"type": "text", "text": serde_json::to_string(&content).unwrap_or_default()},
                    {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{png}")}}
                ])
            } else {
                json!(serde_json::to_string(&content).unwrap_or_default())
            };
            messages.push(Message { role: "tool", content, tool_calls: None, tool_call_id: Some(id) });
        }
    }
    Err(AgentError::StepLimit(cfg.max_steps))
}

/// Split a tool result into its JSON body and, for `plan_view`, its picture.
fn split_image(mut v: Value) -> (Value, Option<String>) {
    let png = v.get("pngBase64").and_then(Value::as_str).map(str::to_string);
    if let Some(o) = v.as_object_mut() {
        o.remove("pngBase64");
    }
    (v, png)
}

fn parse_arguments(s: &str) -> Result<Value> {
    if s.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(s).map_err(|e| AgentError::Reply(format!("tool arguments are not JSON: {e}")))
}

/// One chat-completions call.
fn complete(cfg: &AgentConfig, messages: &[Message]) -> Result<Value> {
    let tools: Vec<Value> = tools::definitions();
    let body = json!({
        "model": cfg.model,
        "messages": messages.iter().map(|m| {
            let mut o = serde_json::Map::new();
            o.insert("role".into(), json!(m.role));
            o.insert("content".into(), m.content.clone());
            if let Some(t) = &m.tool_calls {
                o.insert("tool_calls".into(), t.clone());
            }
            if let Some(id) = &m.tool_call_id {
                o.insert("tool_call_id".into(), json!(id));
            }
            Value::Object(o)
        }).collect::<Vec<_>>(),
        "tools": tools,
        "tool_choice": "auto",
        "max_tokens": cfg.max_tokens,
        "temperature": cfg.temperature,
    });
    let mut req = ureq::post(&cfg.endpoint).set("Content-Type", "application/json");
    if let Some(key) = cfg.api_key.as_deref() {
        req = req.set("Authorization", &format!("Bearer {key}"));
    }
    let response = req.send_json(&body).map_err(|e| AgentError::Http(describe(e)))?;
    response.into_json::<Value>().map_err(|e| AgentError::Reply(e.to_string()))
}

/// A ureq failure as one readable line, with the server's own message when it sent one.
fn describe(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, response) => {
            let body = response.into_string().unwrap_or_default();
            let body: String = body.chars().take(400).collect();
            format!("HTTP {code}: {body}")
        }
        ureq::Error::Transport(t) => t.to_string(),
    }
}

/// A tool call's arguments must be an object; helpers for a [`Toolset`] implementation.
pub fn arguments_object<'a>(name: &str, args: &'a Value) -> std::result::Result<&'a serde_json::Map<String, Value>, ToolError> {
    match args {
        Value::Object(m) => Ok(m),
        Value::Null => Err(ToolError::Arguments(format!("`{name}` needs an arguments object"))),
        _ => Err(ToolError::Arguments(format!("`{name}` arguments must be an object"))),
    }
}

/// The command-line flow the CLI runs: import, look, correct, build.
///
/// This is the fallback when no model endpoint is configured: the deterministic part is still
/// useful (a draft plan and its picture), and it says what it did not do.
pub fn draft_only(session: &mut Session, image: &str, mm_per_pixel: Option<f64>) -> std::result::Result<BTreeMap<String, Value>, String> {
    let mut out = BTreeMap::new();
    let mut params = json!({ "path": image, "autoSpaces": true });
    if let Some(m) = mm_per_pixel {
        params["mmPerPixel"] = json!(m);
    }
    out.insert("import".into(), session.execute("plan.import", &params).map_err(|e| e.to_string())?);
    out.insert("spaces".into(), session.execute("plan.spaces", &json!({})).map_err(|e| e.to_string())?);
    out.insert("build".into(), session.execute("plan.build", &json!({})).map_err(|e| e.to_string())?);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_prompt_carries_the_edit_language() {
        let p = system_prompt();
        assert!(p.contains("plan_import") && p.contains("plan_build"));
        assert!(p.contains("offset"), "the edit language is in the prompt");
        assert!(p.contains("5931"), "the rounding rule is in the prompt");
    }

    #[test]
    fn a_picture_is_split_out_of_the_tool_result() {
        let (body, png) = split_image(json!({"width": 10, "pngBase64": "AAAA"}));
        assert_eq!(png.as_deref(), Some("AAAA"));
        assert!(body.get("pngBase64").is_none());
        assert_eq!(body["width"], 10);
    }

    #[test]
    fn empty_arguments_read_as_an_empty_object() {
        assert_eq!(parse_arguments("").expect("empty"), json!({}));
        assert!(parse_arguments("{not json").is_err());
    }

    #[test]
    fn a_missing_endpoint_is_a_config_error() {
        let cfg = AgentConfig { endpoint: String::new(), ..Default::default() };
        let mut session = Session::new();
        let mut ts = tools::Direct::new(&mut session);
        let e = run(&cfg, &mut ts, "x").expect_err("no endpoint");
        assert!(matches!(e, AgentError::Config(_)));
    }
}
