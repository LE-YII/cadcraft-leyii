//! `cadcraft-cli plan`: drive the parametric building layer without a window.
//!
//! ```text
//! cadcraft-cli plan edit plan.cfplan -c "W1 thickness 240" -c "S1 name 客厅" -o plan.cfplan
//! cadcraft-cli plan build plan.cfplan -o plan.dxf
//! ```
//!
//! Each run reads the plan, applies what it was asked to, and writes the plan and/or the drawing.
//! That makes the whole flow scriptable: an agent (or a person) can inspect, correct and rebuild
//! without a GUI, and the same commands are available over MCP in the desktop app.

use std::path::Path;

use cadcraft_engine::Session;
use serde_json::{Value, json};

use crate::args::{PlanBuildArgs, PlanEditArgs, PlanInspectArgs, PlanSpacesArgs, PlanViewArgs};
use crate::error::{CliError, Result};
use crate::output::Streams;
use crate::unicode;

/// The session every plan subcommand runs in: no window, file I/O installed by `run`.
fn session() -> Session {
    let mut s = Session::new();
    s.new_drawing(false);
    s
}

fn load(s: &mut Session, path: &Path) -> Result {
    s.execute("plan.open", &json!({ "path": unicode(path)? }))?;
    Ok(())
}

fn save_plan(s: &mut Session, path: &Path) -> Result {
    s.execute("plan.save", &json!({ "path": unicode(path)? }))?;
    Ok(())
}

fn save_drawing(s: &mut Session, path: &Path) -> Result {
    s.execute("saveas", &json!({ "path": unicode(path)? }))?;
    Ok(())
}

/// `plan view PLAN`
pub(crate) fn view(a: &PlanViewArgs, io: &mut Streams) -> Result {
    let mut s = session();
    load(&mut s, &a.plan)?;
    let v = s.execute("plan.view", &json!({ "path": unicode(&a.output)?, "image": false, "width": a.width, "height": a.height }))?;
    io.json(&v, a.compact);
    Ok(())
}

/// `plan inspect PLAN`
pub(crate) fn inspect(a: &PlanInspectArgs, io: &mut Streams) -> Result {
    let mut s = session();
    load(&mut s, &a.plan)?;
    let v = s.execute("plan.inspect", &json!({}))?;
    io.json(&v, a.compact);
    Ok(())
}

/// `plan edit PLAN -c COMMAND...`
pub(crate) fn edit(a: &PlanEditArgs, io: &mut Streams) -> Result {
    let mut s = session();
    load(&mut s, &a.plan)?;
    let script = if let Some(file) = &a.script {
        std::fs::read_to_string(file).map_err(|e| CliError::EngineText(format!("{}: {e}", file.display())))?
    } else {
        a.command.join("\n")
    };
    if script.trim().is_empty() {
        return Err(CliError::Usage("`plan edit` needs --command or --script".into()));
    }
    if a.spaces {
        s.execute("plan.edit", &json!({ "commands": script, "autoSpaces": true }))?;
        s.execute("plan.spaces", &json!({}))?;
    } else {
        s.execute("plan.edit", &json!({ "commands": script }))?;
    }
    if let Some(out) = &a.output {
        save_plan(&mut s, out)?;
    }
    let v: Value = s.execute("plan.inspect", &json!({ "detail": false }))?;
    io.json(&v, a.compact);
    Ok(())
}

/// `plan spaces PLAN`
pub(crate) fn spaces(a: &PlanSpacesArgs, io: &mut Streams) -> Result {
    let mut s = session();
    load(&mut s, &a.plan)?;
    let v = s.execute("plan.spaces", &json!({ "resolution": a.resolution, "minArea": a.min_area, "closePixels": a.close_pixels }))?;
    if let Some(out) = &a.output {
        save_plan(&mut s, out)?;
    }
    io.json(&v, a.compact);
    Ok(())
}

/// `plan build PLAN -o DRAWING`
pub(crate) fn build(a: &PlanBuildArgs, io: &mut Streams) -> Result {
    let mut s = session();
    load(&mut s, &a.plan)?;
    let v = s.execute("plan.build", &json!({}))?;
    save_drawing(&mut s, &a.output)?;
    io.json(&v, a.compact);
    Ok(())
}

/// What the agent is asked when no task is given: the standard plan workflow, from an empty plan.
const DEFAULT_TASK: &str = "在这个图形里用 plan_new 建一个参数平面，按建筑常识布置轴线、墙体和门窗（住宅：客厅 4000×5000，卧室 3600×4200，厨房 2400×3000，卫生间 1800×2400，门 900，窗 1500），然后用 plan_view 看效果、plan_edit 精调、S1 name 之类命名房间，最后 plan_build 出图。";

/// `agent`: the built-in agent over a plan.
pub(crate) fn agent(a: &crate::args::AgentArgs, io: &mut Streams) -> Result {
    let cfg = cadcraft_agent::AgentConfig {
        endpoint: a.endpoint.clone(),
        model: a.model.clone(),
        api_key: a.api_key.clone(),
        max_steps: a.max_steps,
        temperature: 0.1,
        verbose: a.verbose,
        ..Default::default()
    };
    let task = a.task.clone().unwrap_or_else(|| DEFAULT_TASK.to_string());
    let mut s = session();
    let mut tools = cadcraft_agent::tools::Direct::new(&mut s);
    let run = cadcraft_agent::run(&cfg, &mut tools, &task).map_err(|e| CliError::EngineText(e.to_string()))?;
    if let Some(plan) = &a.plan {
        save_plan(&mut s, plan)?;
    }
    if let Some(view) = &a.view {
        s.execute("plan.view", &json!({ "path": unicode(view)?, "image": false }))?;
    }
    if let Some(drawing) = &a.drawing {
        save_drawing(&mut s, drawing)?;
    }
    io.json(
        &json!({
            "summary": run.summary,
            "steps": run.steps,
            "calls": run.calls.iter().map(|(n, a)| json!({"tool": n, "args": a})).collect::<Vec<_>>(),
        }),
        a.compact,
    );
    Ok(())
}
