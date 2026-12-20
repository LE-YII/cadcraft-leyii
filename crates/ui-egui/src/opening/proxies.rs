//! Report missing proxy geometry, not merely class declarations. Exported drawings may
//! retain a plug-in's class table after replacing all of its entities with lines and blocks.
use crate::{CadApp, theme::Tokens};
use cadcraft_doc::{Drawing, EntityKind, read_control::ReadControl};
use std::collections::{HashSet, VecDeque};

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Report {
    total: usize,
    proxies: usize,
    missing: usize,
}

impl Report {
    pub(crate) fn scan(doc: &Drawing, control: &ReadControl) -> Self {
        // A custom DXF entity can be named directly rather than wrapped in ACAD_PROXY_ENTITY.
        let classes: HashSet<_> = doc
            .foreign
            .classes
            .iter()
            .filter_map(|tags| {
                if !tags.iter().any(|t| t.code == 281 && t.value.trim() == "1") {
                    return None;
                }
                tags.iter().find(|t| t.code == 1).map(|t| t.value.trim().to_ascii_uppercase())
            })
            .collect();
        let mut report = Self::default();
        let mut seen = HashSet::new();
        let mut stores = vec![&doc.model];
        stores.extend(doc.layouts.iter().map(|layout| &layout.entities));
        // Visit each referenced block once, never expand arrays or recurse through cycles.
        while let Some(store) = stores.pop() {
            for e in store.iter() {
                if report.total.is_multiple_of(1024) && control.cancelled() {
                    return Self::default();
                }
                report.total += 1;
                match &e.kind {
                    EntityKind::Insert(insert) => {
                        if let Some(block) = doc.block(&insert.block)
                            && seen.insert(block.name.as_str())
                        {
                            stores.push(&block.entities);
                        }
                    }
                    EntityKind::Unknown(u)
                        if u.dxf_type.eq_ignore_ascii_case("ACAD_PROXY_ENTITY") || classes.contains(&u.dxf_type.to_ascii_uppercase()) =>
                    {
                        report.proxies += 1;
                        // Non-empty bytes can contain only state changes, without drawing anything.
                        report.missing += usize::from(u.graphics.is_empty());
                    }
                    _ => {}
                }
            }
        }
        report
    }

    fn summary(&self) -> String {
        let percent = format!("{:.1}", self.missing as f64 * 100. / self.total.max(1) as f64);
        crate::tf!("{missing} of {total} entities cannot be displayed ({percent}%).", missing = self.missing, total = self.total, percent = percent)
    }
}

#[derive(Default)]
pub(crate) struct Notices(VecDeque<(u64, Report)>);

impl Notices {
    pub(crate) fn add(&mut self, uid: u64, report: Report) {
        if report.missing > 0 {
            self.0.push_back((uid, report));
        }
    }

    pub(crate) fn pending(&self) -> bool {
        !self.0.is_empty()
    }
}

pub(crate) fn show(app: &mut CadApp, ctx: &egui::Context) {
    let notices = &mut app.opening.proxies.0;
    let Some((uid, report)) = notices.front() else { return };
    let Some(doc) = app.session.docs.iter().find(|d| d.uid == *uid) else {
        notices.pop_front();
        ctx.request_repaint();
        return;
    };
    let t = Tokens::get();
    let modal = crate::modal::instant(ctx, egui::Id::unique("cc_missing_proxy_graphics"))
        .frame(egui::Frame::window(&ctx.global_style()).inner_margin(14))
        .show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 55.).clamp(260., 430.));
            ui.strong(crate::tl!("Some graphics may require a third-party plug-in"));
            ui.add(egui::Label::new(egui::RichText::new(&doc.title).color(t.text_dim)).truncate()).on_hover_text(&doc.title);
            ui.separator();
            ui.add_space(6.);
            ui.label(egui::RichText::new(report.summary()).strong().color(t.icon_accent));
            ui.label(crate::tf!(
                "Plug-in entities: {count}. CADCraft can draw previews for {shown} of them.",
                count = report.proxies,
                shown = report.proxies - report.missing
            ));
            ui.label(
                egui::RichText::new(crate::tl!("Counts include model space, layouts and each referenced block definition once."))
                    .small()
                    .color(t.text_dim),
            );
            ui.add_space(6.);
            ui.label(crate::tl!("For the complete drawing, open it with the original plug-in or ask the author to export standard CAD entities."));
            ui.add_space(10.);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::Button::new(crate::tl!("OK")).fill(t.accent).min_size(egui::vec2(90., 24.))).clicked()
            })
            .inner
        });
    if modal.inner || crate::framework::escape_pressed(ctx) || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
        notices.pop_front();
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::{Notices, Report};
    use cadcraft_doc::{Block, Drawing, Entity, EntityKind, Handle, Insert, Point, RawTag, Space, Unknown};
    use std::sync::Arc;

    fn point() -> EntityKind {
        EntityKind::Point(Point { p: Default::default(), angle: 0. })
    }

    fn proxy(visible: bool) -> EntityKind {
        let graphics = if visible { vec![Entity::new(Handle(5), point())] } else { vec![] };
        EntityKind::Unknown(Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: vec![], graphics })
    }

    #[test]
    fn only_placed_undrawable_proxies_require_a_notice() {
        let mut d = Drawing::default();
        Arc::make_mut(&mut d.foreign).classes.push(vec![RawTag { code: 1, value: "CUSTOM".into() }, RawTag { code: 281, value: "1".into() }]);
        let mut block = Block::new("B");
        let insert = || EntityKind::Insert(Insert { block: "B".into(), ..Default::default() });
        block.entities.push(Entity::new(Handle(101), proxy(false)));
        block.entities.push(Entity::new(Handle(102), insert()));
        d.blocks.insert("B".into(), Arc::new(block));
        d.add(&Space::Model, Default::default(), point()).unwrap();
        d.add(&Space::Model, Default::default(), proxy(true)).unwrap();
        let scan = |d: &Drawing| Report::scan(d, &Default::default());
        let mut notices = Notices::default();
        notices.add(1, scan(&d));
        assert!(!notices.pending(), "no warning for a leftover class, unused block or drawable proxy");
        d.add(&Space::Model, Default::default(), insert()).unwrap();
        d.add(&Space::Model, Default::default(), insert()).unwrap();
        let custom = EntityKind::Unknown(Unknown { dxf_type: "CUSTOM".into(), tags: vec![], graphics: vec![] });
        d.add(&Space::Paper("Layout1".into()), Default::default(), custom).unwrap();
        assert_eq!(scan(&d), Report { total: 7, proxies: 3, missing: 2 });
    }

    #[test]
    fn opened_drawing_shows_the_missing_fraction_once() {
        use egui_kittest::{Harness, kittest::Queryable};
        let mut app = crate::CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.ui.interface_language = crate::i18n::Preference::Chinese;
        let d = app.session.doc_mut().unwrap();
        for i in 0..97 {
            d.add(&Space::Model, Default::default(), if i < 86 { proxy(false) } else { point() }).unwrap();
        }
        app.session.state_mut().unwrap().title = "Example.dwg".into();
        app.opened(Ok(serde_json::json!({"index":0})));
        let dir = std::env::var_os("CRAFT_UI_SUITE_SHOTS").map(std::path::PathBuf::from);
        let mut builder = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(1050., 720.));
        if dir.is_some() {
            builder = builder.wgpu();
        }
        let mut h = builder.build_ui_state(
            |ui, app: &mut crate::CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
        h.run_steps(4);
        h.get_by_label("全图共 97 个图元，其中 86 个无法显示，占 88.7%。");
        if let Some(dir) = dir {
            std::fs::create_dir_all(&dir).unwrap();
            h.render().unwrap().save(dir.join("plugin-notice.png")).unwrap();
        }
        h.get_by_label("确定").click();
        h.run_steps(4);
        assert!(!h.state().opening.proxies.pending());
        assert_eq!(h.state().session.doc().unwrap().entity_count(), 97);
    }
}
