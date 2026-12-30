//! Real archive reader and writer in a separate process from the mock file fixture.
#![cfg(not(target_arch = "wasm32"))]
#[path = "../../engine/tests/support/temp_dir.rs"]
mod temp_dir;
use cadcraft_engine::{
    Session,
    cmd::file::{IoHooks, set_io, set_write_as},
};
use cadcraft_ui_egui::{CadApp, Services, dialogs, framework, i18n, theme};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;
use std::time::{Duration, Instant};

fn advance(h: &mut Harness<'_, CadApp>, ready: impl Fn(&Harness<'_, CadApp>) -> bool) {
    let limit = Instant::now() + Duration::from_secs(15);
    while !ready(h) {
        assert!(Instant::now() < limit, "{:?}", h.state().status);
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    h.run_steps(3);
}

#[test]
fn review_approves_only_selected_files_and_finishes_in_the_drawing() {
    run_export(false);
}

#[test]
fn review_requires_explicit_consent_to_keep_original_paths_after_a_failed_rewrite() {
    run_export(true);
}

fn run_export(warning: bool) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        assert!(set_io(IoHooks {
            read: |b, n| {
                let mut drawing = cadcraft_io::read(b, n).map_err(|e| e.to_string())?;
                if n.ends_with("unverified.dxf") {
                    drawing.read_notes.push("simulated reader warning".into());
                }
                Ok(drawing)
            },
            write: |d, n| cadcraft_io::write(d, n).map_err(|e| e.to_string()),
            plot: None,
        }));
        assert!(set_write_as(
            |d, n, o| cadcraft_io::write_with(d, n, &cadcraft_io::SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string())
        ));
    });
    let dir = temp_dir::TempDir::new("archive-ui");
    let csv = dir.file("schedule.csv", "A,1\n");
    let mut s = Session::new();
    let table = s.execute("table", &json!({"at":[0,0]})).unwrap();
    s.execute("datalink", &json!({"handle":table["handle"],"path":csv})).unwrap();
    s.execute("saveas", &json!({"path":dir.path_str(if warning { "unverified.dxf" } else { "plan.dxf" })})).unwrap();
    let path = dir.path_str("plan.zip");
    let mut app = CadApp::new(s, Services { pick_save: Some(Box::new(move |_| Some(path.clone()))), ..Default::default() });
    app.start("archive");
    let shots = std::env::var_os("CRAFT_UI_VISUAL_DIR").filter(|_| !warning).map(std::path::PathBuf::from);
    let builder = Harness::builder()
        .with_context_setup(|ctx| {
            framework::install_headless(ctx);
            theme::install_fonts(ctx, "zh");
        })
        .with_size(egui::vec2(780., 530.));
    let builder = if shots.is_some() { builder.wgpu() } else { builder };
    let appearance = std::cell::Cell::new(egui::Theme::Dark);
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            theme::apply(ui.ctx(), appearance.get(), false);
            i18n::with_language("zh", || dialogs::show(app, ui.ctx()));
        },
        app,
    );
    advance(&mut h, |h| h.query_by_label("创建归档包...").is_some());
    assert!(h.query_by_label("已包含 1 个文件").is_some());
    assert!(h.query_by_label("schedule.csv").is_some());
    if let Some(dir) = &shots {
        std::fs::create_dir_all(dir).unwrap();
        h.render().unwrap().save(dir.join("archive-review.png")).unwrap();
    }
    h.get_by_label("打包表格数据").click();
    h.run_steps(2);
    advance(&mut h, |h| h.query_by_label("创建归档包...").is_some() && h.query_by_label("已包含 2 个文件").is_some());
    assert!(h.query_by_label("schedule.csv").is_some(), "selected data is shown only once");
    assert!(h.query_by_label("整理归档").is_none() && h.query_by_label("原样归档").is_none());
    assert!(h.query_by_label_contains("保留原文件打包").is_none());
    if let Some(dir) = &shots {
        appearance.set(egui::Theme::Light);
        h.run_steps(5);
        h.render().unwrap().save(dir.join("archive-review-light.png")).unwrap();
    }
    h.get_by_label("创建归档包...").click();
    if warning {
        advance(&mut h, |h| h.query_by_label_contains("图纸副本未通过校验").is_some());
        assert!(!dir.join("plan.zip").exists());
        h.get_by_label("保留原文件打包，不修改引用路径").click();
        advance(&mut h, |h| h.query_by_label_contains("图纸副本未通过校验").is_none());
        assert!(!dir.join("plan.zip").exists());
        assert!(h.query_by_label("已包含 2 个文件").is_some());
        h.get_by_label("创建归档包...").click();
    }
    advance(&mut h, |h| h.state().ui.dialog.is_none());
    assert!(dir.join("plan.zip").is_file(), "{:?}", h.state().status);
    assert!(h.state().session.log.iter().any(|l| l.contains("归档成功")));
    assert!(!h.state().session.state().unwrap().is_dirty());
}
