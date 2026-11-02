//! `cadcraft-cli plan`: drive the parametric building layer without a window.
//!
//! ```text
//! cadcraft-cli plan import floor.png --mm-per-pixel 25 -o plan.cfplan --view draft.png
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

use crate::args::{PlanBuildArgs, PlanEditArgs, PlanImportArgs, PlanInspectArgs, PlanSpacesArgs, PlanViewArgs};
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

/// `plan import IMAGE`
pub(crate) fn import(a: &PlanImportArgs, io: &mut Streams) -> Result {
    let mut s = session();
    let mut params = json!({ "path": unicode(&a.image)?, "autoSpaces": !a.no_spaces });
    if let Some(m) = a.mm_per_pixel {
        params["mmPerPixel"] = json!(m);
    }
    if a.wall_min != 80.0 {
        params["wallMin"] = json!(a.wall_min);
    }
    if a.wall_max != 400.0 {
        params["wallMax"] = json!(a.wall_max);
    }
    let imported = s.execute("plan.import", &params)?;
    if !a.no_spaces {
        s.execute("plan.spaces", &json!({}))?;
    }
    if let Some(out) = &a.plan {
        save_plan(&mut s, out)?;
    }
    if let Some(view) = &a.view {
        s.execute("plan.view", &json!({ "path": unicode(view)?, "image": false }))?;
    }
    if let Some(drawing) = &a.drawing {
        s.execute("plan.build", &json!({}))?;
        save_drawing(&mut s, drawing)?;
    }
    io.json(&imported, a.compact);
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

/// `agent`: the built-in agent over a plan (or, without a model, the draft alone).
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
    let mut s = session();
    if a.draft_only {
        let Some(image) = &a.image else {
            return Err(CliError::Usage("`agent --draft-only` needs an image".into()));
        };
        let out = cadcraft_agent::draft_only(&mut s, unicode(image)?, a.mm_per_pixel).map_err(CliError::EngineText)?;
        if let Some(plan) = &a.plan {
            save_plan(&mut s, plan)?;
        }
        if let Some(view) = &a.view {
            s.execute("plan.view", &json!({ "path": unicode(view)?, "image": false }))?;
        }
        if let Some(drawing) = &a.drawing {
            save_drawing(&mut s, drawing)?;
        }
        io.json(&json!(out), a.compact);
        return Ok(());
    }
    let task = if let Some(image) = &a.image {
        format!(
            "这张建筑平面图在 `{}`。先用 plan_import 读入（比例尺 {}），再看图、精调、命名房间、最后 plan_build 出图。",
            unicode(image)?,
            a.mm_per_pixel.map_or("未知，按图估算".to_string(), |m| format!("{m} mm/px"))
        )
    } else if let Some(task) = &a.task {
        task.clone()
    } else {
        return Err(CliError::Usage("`agent` needs --task or --image".into()));
    };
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
