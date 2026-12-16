//! The tab body scrolls independently of the footer on short displays.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, dialogs, theme};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

/// The smallest window the app allows (`with_min_inner_size` in `apps/cadcraft`).
const SHORT: egui::Vec2 = egui::vec2(900.0, 560.0);
/// Room for the whole dialog.
const TALL: egui::Vec2 = egui::vec2(900.0, 1000.0);

fn harness(screen: egui::Vec2) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.ui.dialog = Some("dsettings".into());
    let mut h = Harness::builder().with_size(screen).build_ui_state(
        |ui, app: &mut CadApp| {
            theme::apply(ui.ctx(), egui::Theme::Dark, false);
            dialogs::show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(5);
    h
}

fn window(h: &Harness<'_, CadApp>) -> egui::Rect {
    h.get_by_role_and_label(Role::Window, "Drafting Settings").rect()
}

#[test]
fn tabs_keep_the_footer_on_screen_and_the_window_stable() {
    let mut h = harness(TALL);
    for size in [TALL, SHORT, TALL] {
        h.set_size(size);
        h.run_steps(5);
        let initial = window(&h);
        for page in ["Polar Tracking", "Object Snap", "3D Object Snap", "Dynamic Input", "Quick Properties", "Selection Cycling", "Snap and Grid"] {
            h.get_by_label(page).click();
            h.run_steps(3);
            let w = window(&h);
            assert!(w.bottom() <= size.y && w.contains_rect(h.get_by_label("OK").rect()), "{page} at {size:?} outside {w:?}");
            assert!((w.height() - initial.height()).abs() < 2.0, "{page} changed {initial:?} to {w:?}");
        }
    }
}
