//! Host-independent control protocol. Hosts still own dispatch, input side effects and file roots.
use crate::Session;
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

/// JSON requests never pass the null sentinel for interactive file pickers to the UI.
pub fn command_request<'a>(method: &str, p: &'a Value) -> Result<(&'a str, Value), String> {
    let string = |key: &str| p.get(key).and_then(Value::as_str);
    match method {
        "engine.execute" | "command" => {
            let id = string("command").or_else(|| string("id")).ok_or("missing `command`")?;
            Ok((id, p.get("params").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!({}))))
        }
        "app.open" => Ok(("open", json!({"path": string("path").ok_or("missing path")?}))),
        "app.save" => Ok((if string("path").is_some() { "saveas" } else { "qsave" }, if p.is_null() { json!({}) } else { p.clone() })),
        _ => Err(format!("not a command method: {method}")),
    }
}

pub fn commands(s: &Session) -> Vec<Value> {
    crate::command_specs().iter().map(|c| json!(c.info(s))).collect()
}

/// Headless callers have no typed buffer or expanded history.
pub fn cmdline_state(s: &Session, buffer: &str, expanded: bool) -> Value {
    let p = s.current_prompt();
    json!({
        "prompt": s.prompt_text(),
        "running": s.running.as_ref().map(|r| &r.id),
        "keywords": p.as_ref().map(|p| p.keywords.as_slice()).unwrap_or_default(),
        "accept": p.as_ref().map(|p| p.accept),
        "buffer": buffer,
        "history": s.log.iter().rev().take(20).rev().collect::<Vec<_>>(),
        "historyExpanded": expanded,
    })
}

/// A refused line or Enter is part of the history and output, not a transport failure.
pub fn cmdline_reply(s: &Session, buffer: &str, expanded: bool, before: u64, error: Option<String>) -> Value {
    let mut state = cmdline_state(s, buffer, expanded);
    state["output"] = json!(s.log_since(before));
    if let Some(error) = error {
        state["error"] = Value::String(error);
    }
    state
}

/// Render the active space, optionally writing the same PNG inside the caller's automation roots.
pub fn render(s: &Session, p: &Value) -> Result<Value, String> {
    let f = |key: &str| p.get(key).and_then(Value::as_f64);
    let st = s.state().map_err(|_| "no drawing")?;
    let w = f("width").unwrap_or(1600.0).clamp(16.0, 8192.0) as u32;
    let h = f("height").unwrap_or(1000.0).clamp(16.0, 8192.0) as u32;
    let window = render_window(p);
    let look = crate::render_look::RenderLook::from_params(&st.doc, p)?;
    let opts = cadcraft_render::Options {
        view: window,
        transparency: s.settings.transparency_display,
        plot_style_table: look.plot_style_table.clone(),
        ..Default::default()
    };
    let list = cadcraft_render::build(&st.doc, &st.space, &opts);
    let v = st.view();
    let fit = p.get("fit").and_then(Value::as_bool).unwrap_or(true);
    let view = match &window {
        Some(win) => cadcraft_render::raster::View::of_window(win, f("width").map(|x| x as u32), f("height").map(|x| x as u32)),
        None => render_view(&list.bounds, v.center, v.height, fit, w, h),
    };
    let (w, h) = (view.width, view.height);
    let png = cadcraft_render::raster::render_png(&list, &view, &look.raster()).ok_or("render failed")?;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = p.get("path").and_then(Value::as_str) {
        crate::file_access::check_write(path)?;
        let file = std::path::Path::new(path);
        let folder = crate::atomic_write::missing_folder(file);
        crate::atomic_write::write_atomic_making_folders(file, &png).map_err(|e| format!("{path}: {e}"))?;
        let mut reply = render_reply(&png, w, h, Some(path), list.truncated);
        if let Some(folder) = folder {
            reply["createdFolder"] = json!(folder.display().to_string());
        }
        return Ok(reply);
    }
    Ok(render_reply(&png, w, h, None, list.truncated))
}

/// The `window` of a `ui.render` request: two finite corners [[x0, y0], [x1, y1]] around an area
/// (`None` when absent or unusable).
pub fn render_window(p: &Value) -> Option<cadcraft_geom::Bounds2> {
    let a = p.get("window")?.as_array().filter(|a| a.len() == 2)?;
    let pt = |v: &Value| -> Option<cadcraft_geom::Vec2> {
        let c = v.as_array().filter(|c| c.len() == 2)?;
        let (x, y) = (c[0].as_f64()?, c[1].as_f64()?);
        (x.is_finite() && y.is_finite()).then(|| cadcraft_geom::Vec2::new(x, y))
    };
    let b = cadcraft_geom::Bounds2::new(pt(&a[0])?, pt(&a[1])?);
    (b.width() > 0.0 && b.height() > 0.0).then_some(b)
}

/// The raster view for `ui.render`: fitted to the drawing's bounds, or the current screen view.
fn render_view(bounds: &cadcraft_geom::Bounds2, center: Vec2, height: f64, fit: bool, w: u32, h: u32) -> cadcraft_render::raster::View {
    if fit {
        cadcraft_render::raster::View::fit(bounds, w, h, 0.05)
    } else {
        cadcraft_render::raster::View { center, scale: f64::from(h) / height.max(1e-12), width: w, height: h }
    }
}

/// The `ui.render` reply, matching the headless backend (`pngBase64`, `width`, `height`), plus
/// `bytes`, `path` and `truncated` (the build left contents out, see #1070, or drew dashed runs
/// continuous past a dash limit, #1069).
fn render_reply(png: &[u8], w: u32, h: u32, path: Option<&str>, truncated: bool) -> Value {
    let mut v = json!({"pngBase64": crate::cmd::file::base64_encode(png), "width": w, "height": h, "bytes": png.len(), "truncated": truncated});
    if let (Some(path), Some(o)) = (path, v.as_object_mut()) {
        o.insert("path".to_string(), json!(path));
    }
    v
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn null_save_and_command_params_never_request_a_picker() {
        assert_eq!(command_request("app.save", &Value::Null).unwrap(), ("qsave", json!({})));
        assert_eq!(command_request("app.save", &json!({"path":null})).unwrap().0, "qsave");
        assert_eq!(command_request("app.save", &json!({"path":"a.dxf"})).unwrap().0, "saveas");
        assert_eq!(command_request("command", &json!({"id":"saveas", "params":null})).unwrap(), ("saveas", json!({})));
    }

    #[test]
    fn render_view_fit_finds_offscreen_drawing() {
        let far = cadcraft_geom::Bounds2::new(Vec2::new(9000.0, 9000.0), Vec2::new(9100.0, 9050.0));
        let fitted = render_view(&far, Vec2::ZERO, 100.0, true, 800, 500);
        assert_eq!(fitted.center, far.center());
        let kept = render_view(&far, Vec2::ZERO, 100.0, false, 800, 500);
        assert_eq!(kept.center, Vec2::ZERO);
        assert!((kept.scale - 5.0).abs() < 1e-9);
    }

    #[test]
    fn render_reply_has_base64_width_height_and_keeps_old_keys() {
        let r = render_reply(b"abc", 7, 5, Some("x.png"), false);
        assert_eq!(r["pngBase64"], "YWJj");
        assert_eq!(r["width"], 7);
        assert_eq!(r["height"], 5);
        assert_eq!(r["bytes"], 3);
        assert_eq!(r["path"], "x.png");
        assert_eq!(r["truncated"], false);
        assert!(render_reply(b"abc", 7, 5, None, true).get("path").is_none());
        assert_eq!(render_reply(b"abc", 7, 5, None, true)["truncated"], true);
    }
}
