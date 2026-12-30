//! Actual MCP session -> authenticated agent link -> desktop UI turns, without touching a user profile.
#![cfg(not(target_arch = "wasm32"))]
use cadcraft_engine::Session;
use cadcraft_mcp::{Live, LiveConfig, Server};
use cadcraft_ui_egui::{CadApp, Services, agents::Agents};
use craft_automation::agents::{AgentLink, AgentSwitch};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn tool(server: &mut Server, name: &str, args: Value) -> Result<Value, String> {
    let request = json!({"jsonrpc":"2.0", "id":42, "method":"tools/call", "params":{"name":name,"arguments":args}});
    let reply: Value = serde_json::from_str(&server.handle_line(&request.to_string()).unwrap()).unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    if reply["result"]["isError"] == true { Err(text.to_owned()) } else { Ok(serde_json::from_str(text).unwrap()) }
}

#[test]
fn standalone_mcp_targets_only_the_selected_desktop_tab() {
    let dir = std::env::temp_dir().join(format!("cadcraft-desktop-agents-{}-{}", std::process::id(), chrono::Utc::now().timestamp_micros()));
    std::fs::create_dir(&dir).unwrap();
    let mut session = Session::new();
    for folder in ["first", "second"] {
        session.execute("new", &json!({})).unwrap();
        let doc = session.state_mut().unwrap();
        doc.title = "1230示例图.dwg".into();
        doc.path = Some(dir.join(folder).join(&doc.title).to_string_lossy().into_owned());
    }
    session.execute("document.switch", &json!({"index":0})).unwrap();
    let mut app = CadApp::new(session, Services::default());
    let ctx = egui::Context::default();
    let link = AgentLink::new(Some(dir.clone()), "CADCraft standalone test");
    app.agents = Agents::new(link, AgentSwitch::fixed(false, false), Some(dir.clone())).with_default_folder(Some(dir.join("allowed")));
    app.logic(&ctx);
    assert!(app.agents.status().port.is_some());
    assert!(!app.agents.mcp_connected());
    let profile = dir.clone();
    let client = std::thread::spawn(move || {
        let mut cfg = LiveConfig::new(profile);
        cfg.allowed = |prefs| prefs.standalone_enabled;
        cfg.when_closed = Some(cadcraft_mcp::live::WhenAppClosed::Error);
        let mut server = Server::new(Box::new(Live::new(cfg)));
        let tabs = tool(&mut server, "list_drawings", json!({})).unwrap();
        assert_eq!(tabs[0]["active"], true);
        let unique = tool(&mut server, "select_drawing", json!({"name":"Drawing1"})).unwrap();
        assert_eq!(unique["title"], "Drawing1");
        let circle = json!({"command":"circle","params":{"center":[3,5],"radius":2}});
        for name in ["absent.dwg", "1230示例图", "1230示例图.dwg"] {
            assert!(tool(&mut server, "select_drawing", json!({"name":name})).is_err());
            assert!(tool(&mut server, "execute", circle.clone()).is_err());
        }
        let select = json!({"name":tabs[1]["path"]});
        let target = tool(&mut server, "select_drawing", select.clone()).unwrap();
        assert_eq!(target["path"], tabs[1]["path"]);
        tool(&mut server, "execute", circle.clone()).unwrap();
        assert_eq!(tool(&mut server, "inspect_drawing", json!({})).unwrap()["entityCount"], 1);
        tool(&mut server, "execute", json!({"command":"undo"})).unwrap();
        assert_eq!(tool(&mut server, "inspect_drawing", json!({})).unwrap()["entityCount"], 0);
        tool(&mut server, "execute", circle.clone()).unwrap();
        tool(&mut server, "execute", json!({"command":"document.switch","params":{"index":2}})).unwrap();
        assert!(tool(&mut server, "execute", circle).unwrap_err().contains("active drawing changed"));
        assert_eq!(tool(&mut server, "list_drawings", json!({})).unwrap()[2]["active"], true);
        tool(&mut server, "select_drawing", select).unwrap();
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while !client.is_finished() {
        assert!(Instant::now() < deadline);
        app.logic(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    client.join().unwrap();
    assert!(app.agents.mcp_connected());
    assert_eq!(app.session.active, 1);
    assert_eq!(app.session.docs.iter().map(|d| d.doc.entity_count()).collect::<Vec<_>>(), [0, 1, 0]);
    app.agents.set_standalone(false).unwrap();
    app.logic(&ctx);
    assert!(app.agents.status().port.is_none());
    assert!(!app.agents.mcp_connected());
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}
