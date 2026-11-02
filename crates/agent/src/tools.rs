//! The tools the agent may call, and the two ways to reach a drawing with them.
//!
//! The tool surface is deliberately small: enough to trace a plan, look at it, correct it by id,
//! and draw it. Each tool maps to one engine command, so the agent and the user take exactly the
//! same path through the application — there is no privileged back door for the model.

use cadcraft_engine::Session;
use serde_json::{Value, json};

use crate::arguments_object;

/// A tool failed. The message goes back to the model, which can correct itself.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("{0}")]
    Arguments(String),
    #[error("{0}")]
    Call(String),
    #[error("unknown tool `{0}`")]
    Unknown(String),
}

/// Where a tool call goes.
pub trait Toolset {
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, ToolError>;
    /// The tool definitions, in the OpenAI function-tool shape.
    fn definitions(&self) -> Vec<Value> {
        definitions()
    }
}

/// What one call was.
#[derive(Clone, Debug)]
pub struct ToolCall {
    pub name: String,
    pub args: Value,
    pub result: Value,
}

/// The tools and their schemas, as `{type: "function", function: {...}}`.
pub fn definitions() -> Vec<Value> {
    let f = |name: &str, description: &str, params: Value| json!({"type": "function", "function": {"name": name, "description": description, "parameters": params}});
    vec![
        f(
            "plan_import",
            "Read a PNG or JPEG floor plan into the parametric building layer: walls, axes and rooms. Pass `path` or base64 `data`.",
            json!({"type": "object", "properties": {
                "path": {"type": "string"}, "data": {"type": "string"},
                "mmPerPixel": {"type": "number"}, "wallMin": {"type": "number"}, "wallMax": {"type": "number"},
                "name": {"type": "string"}, "autoSpaces": {"type": "boolean"}}}),
        ),
        f(
            "plan_inspect",
            "Every plan object with its id and parameters: axes, walls (thickness, path, openings), spaces and labels.",
            json!({"type": "object", "properties": {"detail": {"type": "boolean"}, "objects": {"type": "array", "items": {"type": "string"}}}}),
        ),
        f(
            "plan_view",
            "Annotated picture of the plan with object ids and a metre grid, as an image. Look at this before and after edits.",
            json!({"type": "object", "properties": {
                "width": {"type": "integer"}, "height": {"type": "integer"},
                "grid": {"type": "boolean"}, "labels": {"type": "boolean"}, "axes": {"type": "boolean"}, "spaces": {"type": "boolean"}}}),
        ),
        f(
            "plan_edit",
            "Object-level edits, one command per line: `W1 offset +120`, `O1 width 900`, `S1 name 客厅`. A rejected line says why.",
            json!({"type": "object", "properties": {"commands": {"type": "string"}, "autoSpaces": {"type": "boolean"}}, "required": ["commands"]}),
        ),
        f(
            "plan_spaces",
            "Find and label the enclosed rooms; returns each room's id, area in m² and centre.",
            json!({"type": "object", "properties": {
                "resolution": {"type": "number"}, "minArea": {"type": "number"}, "closePixels": {"type": "integer"},
                "seeds": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}}}}),
        ),
        f(
            "plan_build",
            "Draw the plan as ordinary CAD entities on the A-AXIS/A-WALL/A-DOOR/A-WINDOW/A-SPACE/A-ANNO layers. Wall faces stop at openings.",
            json!({"type": "object", "properties": {"layers": {"type": "array", "items": {"type": "string"}}, "replace": {"type": "boolean"}}}),
        ),
        f(
            "plan_calibrate",
            "Set the plan's scale from two points and the real distance in millimetres, or from mmPerPixel.",
            json!({"type": "object", "properties": {
                "p1": {"type": "array", "items": {"type": "number"}}, "p2": {"type": "array", "items": {"type": "number"}},
                "distance": {"type": "number"}, "mmPerPixel": {"type": "number"}}}),
        ),
        f(
            "plan_save",
            "Write the plan as a .cfplan file.",
            json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}),
        ),
        f(
            "plan_open",
            "Read a .cfplan file into the active drawing's plan.",
            json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}),
        ),
        f("plan_help", "The plan command language and the import→view→edit→build flow.", json!({"type": "object", "properties": {}})),
    ]
}

/// The tool names, for a client that only needs the list.
pub fn names() -> Vec<String> {
    definitions().iter().filter_map(|d| d.get("function")?.get("name")?.as_str().map(str::to_string)).collect()
}

/// Which engine command a tool maps to.
fn command_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "plan_import" => "plan.import",
        "plan_inspect" => "plan.inspect",
        "plan_view" => "plan.view",
        "plan_edit" => "plan.edit",
        "plan_spaces" => "plan.spaces",
        "plan_build" => "plan.build",
        "plan_calibrate" => "plan.calibrate",
        "plan_save" => "plan.save",
        "plan_open" => "plan.open",
        "plan_help" => "plan.help",
        _ => return None,
    })
}

/// Tools over a [`Session`] in this process: the CLI, a headless run, a test.
pub struct Direct<'a> {
    pub session: &'a mut Session,
}

impl<'a> Direct<'a> {
    pub fn new(session: &'a mut Session) -> Self {
        Direct { session }
    }
}

impl Toolset for Direct<'_> {
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, ToolError> {
        let command = command_of(name).ok_or_else(|| ToolError::Unknown(name.to_string()))?;
        let args = match args {
            Value::Null => json!({}),
            v => arguments_object(name, v)?.clone().into(),
        };
        self.session.execute(command, &args).map_err(|e| ToolError::Call(e.to_string()))
    }
}

/// Tools over a control connection: an agent working on a running desktop app.
#[cfg(not(target_arch = "wasm32"))]
pub struct Remote<'a> {
    pub call: &'a mut dyn FnMut(&str, Value) -> std::result::Result<Value, String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Toolset for Remote<'_> {
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, ToolError> {
        let command = command_of(name).ok_or_else(|| ToolError::Unknown(name.to_string()))?;
        let args = match args {
            Value::Null => json!({}),
            v => arguments_object(name, v)?.clone().into(),
        };
        (self.call)("engine.execute", json!({"command": command, "params": args})).map_err(ToolError::Call)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_maps_to_a_registered_command() {
        for name in names() {
            let command = command_of(&name).unwrap_or_else(|| panic!("{name} has no command"));
            assert!(cadcraft_engine::find_command(command).is_some(), "{command} is not registered");
        }
    }

    #[test]
    fn definitions_are_function_tools_with_schemas() {
        let defs = definitions();
        assert!(defs.len() >= 10);
        for d in defs {
            assert_eq!(d["type"], "function");
            assert!(d["function"]["name"].as_str().is_some());
            assert_eq!(d["function"]["parameters"]["type"], "object");
        }
    }

    #[test]
    fn a_direct_toolset_runs_the_command() {
        let mut session = Session::new();
        session.new_drawing(false);
        let mut ts = Direct::new(&mut session);
        let v = ts.call("plan_help", &json!({})).expect("help");
        assert!(v.get("edit").is_some());
    }

    #[test]
    fn an_unknown_tool_is_refused() {
        let mut session = Session::new();
        let mut ts = Direct::new(&mut session);
        assert!(matches!(ts.call("plan_magic", &json!({})), Err(ToolError::Unknown(_))));
    }
}
