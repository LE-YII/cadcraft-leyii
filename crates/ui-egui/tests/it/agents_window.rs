//! Agents in the open window: a request through the agent link runs in the app, held to the agent
//! folders of Options › AI Agents.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cadcraft_engine::Session;
use cadcraft_ui_egui::agents::Agents;
use cadcraft_ui_egui::{CadApp, Services};
use craft_automation::agents::{AgentLink, AgentSwitch, TOKEN_FILE};
use craft_automation::client::ControlClient;
use serde_json::json;

/// A file an agent asks the window to write outside its folders is refused, one inside them is
/// written: the agent link's requests run inside the agent folders, as headless ones do.
#[test]
fn a_window_request_is_held_to_the_agent_folders() {
    let dir = std::env::temp_dir().join(format!("cadcraft-agents-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("agents");
    std::fs::create_dir_all(&folder).unwrap();
    let mut app = CadApp::new(Session::new(), Services::default());
    let link = AgentLink::new(Some(dir.clone()), "CADCraft test");
    app.agents = Agents::new(link, AgentSwitch::fixed(true, true), Some(dir.clone())).with_default_folder(Some(folder.clone()));
    let ctx = egui::Context::default();
    app.logic(&ctx);
    let port = app.agents.status().port.expect("the window takes agents while the switch allows");
    let token = std::fs::read_to_string(dir.join(TOKEN_FILE)).unwrap().trim().to_string();

    let (outside, inside): (PathBuf, PathBuf) = (dir.join("outside.png"), folder.join("inside.png"));
    let paths = (outside.to_string_lossy().into_owned(), inside.to_string_lossy().into_owned());
    let agent = std::thread::spawn(move || {
        let mut client = ControlClient::connect(([127, 0, 0, 1], port).into(), &token).map_err(|e| format!("{e:?}"))?;
        Ok::<_, String>((client.call("ui.render", json!({"path": paths.0})), client.call("ui.render", json!({"path": paths.1}))))
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while !agent.is_finished() {
        assert!(Instant::now() < deadline, "the window never answered");
        app.logic(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    let (refused, written) = agent.join().unwrap().unwrap();
    let refused = refused.unwrap_err();
    assert!(refused.contains("outside the write root"), "{refused}");
    assert!(!outside.exists());
    written.unwrap();
    assert!(inside.is_file());
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

/// The actual standalone Options tab grants and revokes access without restarting the app.
#[test]
fn standalone_checkbox_controls_the_desktop_link() {
    use cadcraft_ui_egui::{chrome, dialogs, framework, i18n, theme};
    use egui_kittest::{Harness, kittest::Queryable};
    let dir = std::env::temp_dir().join(format!("cadcraft-agent-tab-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = CadApp::new(Session::new(), Services::default());
    let link = AgentLink::new(Some(dir.clone()), "CADCraft standalone test");
    app.agents = Agents::new(link, AgentSwitch::fixed(false, false), Some(dir.clone())).with_default_folder(Some(dir.join("files")));
    app.ui.dialog = Some("options:agents".into());
    let shots = std::env::var_os("CRAFT_UI_VISUAL_DIR").map(PathBuf::from);
    let builder = Harness::builder()
        .with_context_setup(|ctx| {
            framework::install_headless(ctx);
            theme::install_fonts(ctx, "zh");
        })
        .with_size(egui::vec2(920., 640.));
    let builder = if shots.is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            theme::apply(ui.ctx(), egui::Theme::Dark, false);
            app.logic(ui.ctx());
            i18n::with_language("zh", || {
                chrome::status_bar(app, ui);
                dialogs::show(app, ui.ctx());
            });
        },
        app,
    );
    let label = "允许本机 AI 助手查看和编辑已打开的图纸";
    h.run_steps(4);
    let port = h.state().agents.status().port.unwrap();
    assert!(h.query_by_label("MCP 已连接").is_none());
    let token = std::fs::read_to_string(dir.join(TOKEN_FILE)).unwrap();
    let client =
        std::thread::spawn(move || ControlClient::connect(([127, 0, 0, 1], port).into(), token.trim()).unwrap().call("ping", json!({"mcp":true})));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !client.is_finished() {
        assert!(Instant::now() < deadline);
        h.run_steps(1);
    }
    assert_eq!(client.join().unwrap().unwrap(), "pong");
    h.run_steps(2);
    h.get_by_label("MCP 已连接");
    if let Some(dir) = shots {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(dir.join("agents.png")).unwrap();
    }
    h.get_by_label(label).click();
    h.run_steps(4);
    assert!(h.state().agents.status().port.is_none());
    assert!(h.query_by_label("MCP 已连接").is_none());
    h.get_by_label(label).click();
    h.run_steps(4);
    assert!(h.state().agents.status().port.is_some());
    assert!(!h.state().agents.mcp_connected());
    drop(h);
    std::fs::remove_dir_all(dir).unwrap();
}
