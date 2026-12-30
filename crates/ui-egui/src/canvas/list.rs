use super::draw::{Look, draw_highlight};
use super::viewport::{split_viewport, stencil_clip, viewport_highlight_tolerance};
use super::{Bounds2, CadApp, DisplayList, Handle, ListKey, Tokens, Vec2, Weights, Xf, rebuild, same_content};
use cadcraft_render::paper;

/// One entry per contiguous run, not per primitive: a single block or hatch can produce
/// thousands. Disjoint runs of the same handle must still be returned in drawing order.
#[derive(Default)]
pub(super) struct PrimIndex {
    runs: Vec<(Handle, u32, u32)>,
}

impl PrimIndex {
    pub(super) fn build(list: &DisplayList) -> Self {
        // The display-list primitive budget fits u32, including the exclusive end.
        const _: () = assert!(cadcraft_render::MAX_DISPLAY_PRIMS <= u32::MAX as usize);
        let mut runs = Vec::new();
        let mut start = 0;
        for run in list.prims.chunk_by(|a, b| a.handle == b.handle) {
            let Some(first) = run.first() else { continue };
            let end = start + run.len() as u32;
            runs.push((first.handle, start, end));
            start = end;
        }
        runs.sort_unstable();
        Self { runs }
    }

    /// Indices of the primitives drawn for `handles` (in list order).
    pub(super) fn prims(&self, handles: &[Handle]) -> Vec<usize> {
        let mut out = Vec::new();
        for h in handles {
            let from = self.runs.partition_point(|(k, ..)| k < h);
            for &(k, start, end) in &self.runs[from..] {
                if k != *h {
                    break;
                }
                out.extend(start as usize..end as usize);
            }
        }
        if handles.len() > 1 {
            out.sort_unstable();
            out.dedup();
        }
        out
    }
}

/// Indices of the primitives in `list` drawn for `handles` (a scan: the reference [`PrimIndex`]
/// is tested against).
#[cfg(test)]
pub(super) fn prims_of(list: &DisplayList, handles: &[Handle]) -> Vec<usize> {
    if handles.is_empty() {
        return Vec::new();
    }
    let set: std::collections::HashSet<Handle> = handles.iter().copied().collect();
    list.prims.iter().enumerate().filter(|(_, pr)| set.contains(&pr.handle)).map(|(i, _)| i).collect()
}

/// Leave one band of curve detail in the installed mesh: at 2x zoom the
/// previous geometry still has at most half a pixel of nominal chord error.
/// Dash and hatch density keep their own band, independent of curve quality.
pub(super) fn curve_tolerance(band: i32) -> f64 {
    2f64.powi(band) * 0.25
}

/// Build options for previews at `scale` pixels per drawing unit (opaque).
pub(super) fn preview_options(scale: f64) -> cadcraft_render::Options {
    cadcraft_render::Options { tolerance: 0.5 / scale, min_dash: 2.0 / scale, ..Default::default() }
}

/// The display list of preview entities the session builds with the current properties
/// ([`cadcraft_engine::Session::preview`], the extras of [`cadcraft_engine::Session::drag`]): the
/// command's rubber band and rebuilt copies of existing objects. They carry CLAYER's properties,
/// not the objects', so they are drawn opaque (the GPU drag of the objects themselves keeps their
/// transparency, see [`draw_drag_gpu`]).
pub(super) fn rebuilt_preview<'a>(doc: &cadcraft_doc::Drawing, ents: impl IntoIterator<Item = &'a cadcraft_doc::Entity>, scale: f64) -> DisplayList {
    cadcraft_render::build_entities(doc, ents, &preview_options(scale))
}

/// Move (not clone) the full sheet aside during a local refinement. The GPU
/// keeps it in its own layer. Leaving the detail window restores both in O(1).
pub(super) struct FullSheet {
    list: DisplayList,
    prim_index: PrimIndex,
    key: ListKey,
    window: Option<Bounds2>,
    generation: u64,
    mesh_key: Option<u64>,
    origin: Vec2,
    slot: crate::gpu::MeshSlot,
    infinite: Vec<usize>,
}

impl super::CanvasState {
    fn save_sheet(&mut self) {
        if self.full_sheet.is_some() {
            return;
        }
        let Some(list) = self.list.take() else { return };
        self.full_sheet = Some(Box::new(FullSheet {
            list,
            prim_index: std::mem::take(&mut self.prim_index),
            key: self.key,
            window: self.window,
            generation: self.list_gen,
            mesh_key: self.mesh_key,
            origin: self.mesh_origin,
            slot: std::mem::take(&mut self.mesh_slot),
            infinite: std::mem::take(&mut self.infinite),
        }));
    }

    fn restore_sheet(&mut self) {
        let Some(sheet) = self.full_sheet.take() else { return };
        self.list = Some(sheet.list);
        self.prim_index = sheet.prim_index;
        self.key = sheet.key;
        self.window = sheet.window;
        self.list_gen = sheet.generation;
        self.mesh_key = sheet.mesh_key;
        self.mesh_origin = sheet.origin;
        self.mesh_slot = sheet.slot;
        self.infinite = sheet.infinite;
    }
}

/// Paper units per drawing unit `space` plots at with its saved page setup; 1 in model space. It
/// sizes the drawing on the paper but not its lineweights, plain or drawn with a plot style's pen.
pub(super) fn saved_scale(doc: &cadcraft_doc::Drawing, space: &cadcraft_doc::Space) -> f64 {
    let Some(page) = space.layout().and_then(|name| doc.layout(name)).map(|l| &l.page) else { return 1.0 };
    paper::saved_plot(page).scale_on(&paper::Sheet::from_page(page, paper::page_unit_mm(doc, page)))
}

/// How lineweights show where one drawing unit is `points_per_unit` screen points (LWDISPLAY). On
/// a layout, also through its viewports, a line is as wide as it plots, so the sheet on screen
/// looks like the plot at any zoom; in model space, which has no paper size, its width on screen
/// is fixed. `points_per_unit` is then the layout's own, not that of a viewport in it.
pub(super) fn weights(session: &cadcraft_engine::Session, points_per_unit: f64) -> Weights {
    if !session.settings.lwdisplay {
        return Weights::Off;
    }
    let Some((st, page)) = session.state().ok().and_then(|st| Some((st, &st.doc.layout(st.space.layout()?)?.page))) else {
        return Weights::Screen;
    };
    let unit_mm = paper::Sheet::from_page(page, paper::page_unit_mm(&st.doc, page)).unit_mm;
    // Limited, or a scale close to zero would give an infinite width; a line is wider than any
    // screen long before the limit.
    Weights::Paper((points_per_unit / (unit_mm * saved_scale(&st.doc, &st.space))).min(1e6) as f32)
}

/// Rebuild the display list when needed. `xf`: the current view; `views`: every area on screen
/// that shows the list (the current view, other model tiles) with its drawing units per pixel.
///
/// A rebuild only the view asks for (a new zoom band, a pan out of the built area) runs in the
/// background while the current list is drawn (see [`rebuild`]). After an edit only the changed
/// objects are built, at once (see [`take_in_edit`]); when that can't be, or there is no list yet,
/// everything is.
pub(super) fn ensure_list(app: &mut CadApp, xf: &Xf, views: &[(Bounds2, f64)], ctx: &egui::Context) {
    app.canvas.refine_pending = false;
    let px = 1.0 / xf.scale;
    #[cfg(target_arch = "wasm32")]
    let _ = ctx;
    let Ok(st) = app.session.state() else { return };
    // Rebuild when the drawing changes, the zoom moves by more than 2x (tessellation band) or a
    // view leaves the area the list was built for.
    let band = |px: f64| app.options.detail_band(px);
    // Hatch level of detail follows the finest view showing the list.
    let lod_band = views.iter().map(|v| band(v.1)).fold(band(px), i32::min);
    // The active MSPACE viewport's contents are drawn apart (see `VpContent`), so panning and
    // zooming inside it leave this list alone. Without a stencil buffer a clipped viewport's
    // contents stay in the list, which then follows its view: realtime navigation changes it
    // without a new revision.
    let split = split_viewport(st, stencil_clip(app)).map(|(h, ..)| h);
    let vp_view = {
        use std::hash::{Hash, Hasher};
        let mut s = std::collections::hash_map::DefaultHasher::new();
        split.hash(&mut s);
        if split.is_none()
            && let Some((h, vp)) = st.active_viewport()
        {
            (h, vp.view_center.x.to_bits(), vp.view_center.y.to_bits(), vp.view_height.to_bits()).hash(&mut s);
        }
        s.finish()
    };
    let (lwdisplay, transparency_display) = (app.session.settings.lwdisplay, app.session.settings.transparency_display);
    let key = ListKey { geometry: super::GeometryKey::new(st), band: band(px), lod_band, lwdisplay, transparency_display, vp_view };
    // Returning to the installed zoom band can make a pending build obsolete too.
    // Never swap in a stale mesh only to request the previous one again next frame.
    let visible = views.iter().fold(Bounds2::EMPTY, |acc, v| acc.union(&v.0));
    if app.canvas.list.is_none() || !same_content(&app.canvas.key, &key) {
        app.canvas.full_sheet = None;
    } else if let Some(full) = &app.canvas.full_sheet
        && (app.canvas.window.is_some_and(|w| !w.contains_box(&visible)) || (full.key == key && full.window.is_none_or(|w| w.contains_box(&visible))))
    {
        app.canvas.restore_sheet();
    }
    if app.canvas.job.as_ref().is_some_and(|j| !j.serves(&key, &visible)) {
        app.canvas.job = None;
    }
    if let Some(job) = &app.canvas.job {
        match job.poll() {
            rebuild::Poll::Pending => {}
            rebuild::Poll::Done(built) => {
                let (job_key, opts) = (job.key, job.opts.clone());
                let (window, of) = (opts.view, BuiltOf::of(st, opts));
                app.canvas.job = None;
                if app.canvas.list.is_some() && same_content(&job_key, &key) {
                    if built.local_layout {
                        app.canvas.save_sheet();
                    } else {
                        app.canvas.full_sheet = None;
                    }
                    app.canvas.install(job_key, window, *built);
                    app.canvas.built_of = of;
                }
            }
            rebuild::Poll::Lost => {
                log::warn!("canvas: a background rebuild failed; rebuilding on the UI thread");
                app.canvas.job = None;
                app.canvas.list = None;
            }
        }
    }
    // An incremental edit can advance the document key but keep the old zoom
    // band. Decide whether this is a view-only frame before it does so.
    let view_only = app.canvas.list.is_some() && same_content(&app.canvas.key, &key);
    take_in_edit(&mut app.canvas, st, &key);
    let inside = app.canvas.window.is_none_or(|w| visible.is_empty() || w.contains_box(&visible));
    if app.canvas.list.is_some() && app.canvas.key == key && inside {
        return;
    }
    // Only the view moved: keep drawing the current list and build the new one in the background.
    if view_only && app.canvas.job.is_some() {
        return;
    }
    // Coalesce only while the installed list covers the screen. Zooming out
    // past its margin needs newly visible entities even during a wheel burst.
    if view_only && inside && app.canvas.zoom_until.is_some() {
        app.canvas.refine_pending = true;
        return;
    }
    // A build for another view, or for a drawing that has since changed, is no longer wanted:
    // dropping it cancels it.
    app.canvas.job = None;
    let t0 = crate::now_ms();
    let view = build_window(views);
    // Only keep an extra list for a deep zoom on a dense GPU layout. The
    // additional paper margin covers screen-width caps at the window edge.
    let base = app.canvas.full_sheet.as_ref().map(|s| &s.list).or(app.canvas.list.as_ref());
    let local_layout = view_only
        && app.canvas.gpu.is_some()
        && key != app.canvas.full_sheet.as_ref().map_or(app.canvas.key, |s| s.key)
        && split.is_none()
        && st.mspace.is_none()
        && view.is_some_and(|w| {
            base.is_some_and(|l| {
                l.sheet.is_some() && l.prims.len() >= 50_000 && w.width().max(w.height()) * 2. < l.bounds.width().max(l.bounds.height())
            })
        });
    let mut opts = cadcraft_render::Options {
        tolerance: curve_tolerance(key.band),
        coarser_hatches: &[],
        // Two pixels at the band's finest zoom: the list serves every zoom in the band, so its
        // level of detail must hold at the finest one.
        min_dash: 2f64.powi(lod_band) * 2.0,
        text: true,
        linetypes: true,
        fill: true,
        lineweights: lwdisplay,
        view_height: st.paper_view().height,
        plot_style_table: None,
        plot_scale: saved_scale(&st.doc, &st.space),
        view: if local_layout { view.map(|v| v.expand(32. * px)) } else { view },
        local_layout,
        transparency: app.session.settings.transparency_display,
        on_screen: true,
        skip_viewport: split,
        cancel: None,
        clip_frames: false,
        view_twist: 0.0,
        view_center: cadcraft_geom::Vec2::ZERO,
    };
    #[cfg(not(target_arch = "wasm32"))]
    if view_only {
        use super::Rgb;
        let t = Tokens::get();
        let paper = app.options.sheet_color(t.paper);
        let mesh = app.canvas.gpu.is_some().then(|| rebuild::MeshRequest {
            view_center: xf.center,
            view_height: f64::from(xf.rect.height()) / xf.scale.max(1e-300),
            model_bg: Rgb(t.canvas.r(), t.canvas.g(), t.canvas.b()),
            paper_bg: Rgb(paper.r(), paper.g(), paper.b()),
            weights: weights(&app.session, xf.scale),
            device: app.canvas.gpu_device.clone(),
        });
        let req = rebuild::Request { doc: st.doc.clone(), space: st.space.clone(), opts: opts.clone(), mesh };
        if let Some(job) = rebuild::spawn(req, key, ctx) {
            app.canvas.job = Some(job);
            return;
        }
    }
    let space = st.space.clone();
    opts.local_layout = false;
    let list = cadcraft_render::build(&st.doc, &space, &opts);
    app.canvas.prim_index = PrimIndex::build(&list);
    app.canvas.list = Some(list);
    app.canvas.key = key;
    app.canvas.window = opts.view;
    app.canvas.built_of = BuiltOf::of(st, opts);
    app.canvas.full_sheet = None;
    app.canvas.next_gen = app.canvas.next_gen.wrapping_add(1);
    app.canvas.list_gen = app.canvas.next_gen;
    app.canvas.build_ms = crate::now_ms() - t0;
}

/// What the display list of model space was built of (a layout's is always built whole).
pub(super) struct BuiltOf {
    /// The drawing as it was. An edit has left a copy of it for the undo anyway, sharing all it did
    /// not change. It goes with the next list built.
    pub(super) doc: std::sync::Arc<cadcraft_doc::Drawing>,
    /// [`cadcraft_engine::DocState::regens`] then: a REGEN since asks for everything to be built.
    regens: u64,
    pub(super) opts: cadcraft_render::Options,
}

impl BuiltOf {
    /// `None` in a layout: panning inside its viewport changes the drawing in place, which holding
    /// it here would make a copy each time.
    fn of(st: &cadcraft_engine::DocState, opts: cadcraft_render::Options) -> Option<BuiltOf> {
        (st.space == cadcraft_doc::Space::Model).then(|| BuiltOf { doc: st.doc.clone(), regens: st.regens, opts })
    }
}

/// The drawing was edited since the list was built: build the objects that changed and put them in
/// the list, which is then the list of the drawing as it is now for the view it was built for.
/// Nothing happens when the edit needs everything built ([`cadcraft_render::rebuild_changed`]).
fn take_in_edit(c: &mut super::CanvasState, st: &cadcraft_engine::DocState, key: &ListKey) {
    // The list as it was, but of the drawing as it is.
    let to = ListKey { band: c.key.band, lod_band: c.key.lod_band, ..*key };
    let same_but_edited = c.key != to
        && c.key.geometry.uid == key.geometry.uid
        && c.key.geometry.fonts == key.geometry.fonts
        && to == (ListKey { geometry: key.geometry, ..c.key });
    let (true, Some(list), Some(built)) = (same_but_edited, &mut c.list, &mut c.built_of) else { return };
    if built.regens != st.regens {
        return;
    }
    let t0 = crate::now_ms();
    let view_height = st.paper_view().height;
    let updated = cadcraft_render::rebuild_changed(list, &built.doc, &st.doc, &st.space, &built.opts, view_height);
    if updated == cadcraft_render::Updated::No {
        return;
    }
    built.doc = st.doc.clone();
    c.key = to;
    // A build started before the edit is of the drawing as it was.
    c.job = None;
    // With the list as it was (another layer made current, say), so is its vertex data.
    if updated == cadcraft_render::Updated::Yes {
        c.prim_index = PrimIndex::build(list);
        c.next_gen = c.next_gen.wrapping_add(1);
        c.list_gen = c.next_gen;
    }
    c.build_ms = crate::now_ms() - t0;
}

/// The selected annotative objects at their other scales (SELECTIONANNODISPLAY), tessellated in
/// model units from [`cadcraft_engine::Session::selection_anno_others`]; rebuilt only when the
/// drawing, the selection, the setting, the active viewport or the zoom band change.
#[derive(Default)]
pub(super) struct AnnoOthers {
    pub(super) key: Option<u64>,
    list: DisplayList,
}

impl AnnoOthers {
    /// Forget what was drawn, and free it.
    pub(super) fn clear(&mut self) {
        self.key = None;
        self.list = DisplayList::default();
    }
    pub(super) fn update(&mut self, session: &cadcraft_engine::Session, sel: &[Handle], scale: f64) -> &DisplayList {
        let tolerance = viewport_highlight_tolerance(scale);
        let key = session.state().ok().map(|st| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            let on = session.settings.selectionannodisplay;
            // An unlocked viewport's zoom changes its scale without a new revision.
            let vp_scale = st.anno_view().map(f64::to_bits);
            (super::GeometryKey::new(st), tolerance.to_bits(), sel, on, st.mspace, vp_scale).hash(&mut h);
            h.finish()
        });
        if self.key != key {
            let others = session.selection_anno_others();
            self.list = match session.state() {
                Ok(st) if !others.is_empty() => {
                    cadcraft_render::build_entities(&st.doc, others.iter(), &cadcraft_render::Options { tolerance, ..Default::default() })
                }
                _ => DisplayList::default(),
            };
            self.key = key;
        }
        &self.list
    }
}

/// Draw the selected annotative objects' other scales faded (SELECTIONANNODISPLAY), under the
/// selection highlight; `xf` maps model units to the screen.
pub(super) fn draw_anno_others(others: &mut AnnoOthers, session: &cadcraft_engine::Session, p: &egui::Painter, xf: &Xf, sel: &[Handle], look: Look) {
    let list = others.update(session, sel, xf.scale);
    if !list.prims.is_empty() {
        let all: Vec<usize> = (0..list.prims.len()).collect();
        draw_highlight(p, xf, list, &all, Tokens::get().selection_faded, Look { width: 1.0, ..look });
    }
}

/// The display list of what a running command shows in place of the drawing
/// ([`cadcraft_engine::Session::display_only`]: DVIEW's preview set), rebuilt when the drawing,
/// the set or the 2x zoom band changes.
#[derive(Default)]
pub(super) struct OnlyList {
    key: Option<u64>,
    pub(super) list: DisplayList,
}

impl OnlyList {
    /// Forget what was drawn, and free it.
    pub(super) fn clear(&mut self) {
        self.key = None;
        self.list = DisplayList::default();
    }
    /// `outline`: a clipped viewport's outline (model units) the preview is clipped to.
    pub(super) fn update(&mut self, st: &cadcraft_engine::DocState, only: &cadcraft_engine::DisplayOnly, scale: f64, outline: Option<&[Vec2]>) {
        let band = (1.0 / scale.max(1e-300)).log2().floor() as i32;
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (super::GeometryKey::new(st), band, &only.handles, format!("{:?}", only.extra)).hash(&mut h);
            outline.into_iter().flatten().for_each(|q| (q.x.to_bits(), q.y.to_bits()).hash(&mut h));
            h.finish()
        };
        if self.key != Some(key) {
            let ents = only.handles.iter().filter_map(|h| st.doc.entity(*h)).map(|e| e.as_ref()).chain(only.extra.iter());
            let list = rebuilt_preview(&st.doc, ents, 2f64.powi(-band));
            self.list = match outline.and_then(cadcraft_render::clip::PolyClip::new) {
                Some(c) => cadcraft_render::clip_list(&list, &c),
                None => list,
            };
            self.key = Some(key);
        }
    }
}

/// The area a display list is built for: each view with half its larger side of margin all
/// round (panning by up to that much doesn't rebuild), joined. `None` (everything) when a view
/// isn't usable.
fn build_window(views: &[(Bounds2, f64)]) -> Option<Bounds2> {
    let mut w = Bounds2::EMPTY;
    for (v, _) in views {
        let side = v.width().max(v.height());
        if v.is_empty() || !side.is_finite() {
            return None;
        }
        w = w.union(&v.expand(side * 0.5));
    }
    (!w.is_empty()).then_some(w)
}

#[cfg(test)]
mod detail_tests {
    use super::*;
    use crate::canvas::CanvasState;
    use std::sync::Arc;

    #[test]
    fn changed_fonts_cannot_reuse_a_sheet_or_defer_the_rebuild() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        let xf = Xf { rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300., 200.)), center: Vec2::ZERO, scale: 1., twist: 0. };
        let views = [(xf.world_bounds(), 1.)];
        ensure_list(&mut app, &xf, &views, &ctx);
        let generation = app.canvas.list_gen;
        // Simulate a stale substitution epoch without mutating other tests' process-wide fonts.
        app.canvas.key.geometry.fonts.2 = app.canvas.key.geometry.fonts.2.wrapping_sub(1);
        app.canvas.save_sheet();
        app.canvas.list = Some(DisplayList::default());
        app.canvas.zoom_until = Some(f64::MAX);
        ensure_list(&mut app, &xf, &views, &ctx);
        assert_ne!(generation, app.canvas.list_gen);
        assert!(app.canvas.full_sheet.is_none());
        assert!(!app.canvas.refine_pending);
    }

    #[test]
    fn leaving_the_detail_region_restores_the_original_gpu_slot_and_pick_index() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("line", serde_json::json!({"points":[[0,0],[10,0]]})).unwrap();
        let ctx = egui::Context::default();
        let xf = Xf { rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300., 200.)), center: Vec2::ZERO, scale: 1., twist: 0. };
        let view = [(xf.world_bounds(), 1.)];
        ensure_list(&mut app, &xf, &view, &ctx);
        let c: &mut CanvasState = &mut app.canvas;
        let handle = c.list.as_ref().unwrap().prims[0].handle;
        let slot = c.mesh_slot.clone();
        let generation = c.list_gen;
        c.save_sheet();
        c.list = Some(DisplayList::default());
        c.key.band -= 4;
        c.window = Some(Bounds2::new(Vec2::new(500., 500.), Vec2::new(501., 501.)));
        c.list_gen += 1;
        let zoom = Xf { scale: 16., ..xf };
        app.canvas.zoom_until = Some(1.);
        ensure_list(&mut app, &zoom, &[(zoom.world_bounds(), 1. / 16.)], &ctx);
        assert!(app.canvas.full_sheet.is_none());
        assert!(Arc::ptr_eq(&slot, &app.canvas.mesh_slot));
        assert_eq!(app.canvas.list_gen, generation);
        assert_eq!(app.canvas.prim_index.prims(&[handle]), vec![0]);
        assert!(app.canvas.refine_pending);
    }
}
