//! Cursor command entry shares the command bar's keyboard handling and completion order.
use super::{CadApp, Pos2, Rect, Sense, Stroke, Tokens, pos2, suggestions_in, vec2};

const SUGGESTION_WIDTH: f32 = 208.;

pub(super) fn at_cursor(app: &CadApp) -> bool {
    let s = &app.session.settings;
    s.dynmode
        && s.dynprompt
        && !app.cmd.at_bar
        && !app.session.prompting()
        && !app.cmd.buffer.is_empty()
        && (app.canvas.cursor.is_some() || app.cmd.cursor_anchor.is_some())
}

fn beside(bounds: Rect, anchor: Pos2, size: egui::Vec2) -> Rect {
    let gap = 18.;
    let x = if anchor.x + gap + size.x <= bounds.right() { anchor.x + gap } else { anchor.x - gap - size.x };
    let y = if anchor.y + gap + size.y <= bounds.bottom() { anchor.y + gap } else { anchor.y - gap - size.y };
    let top_left = pos2(
        x.clamp(bounds.left(), (bounds.right() - size.x).max(bounds.left())),
        y.clamp(bounds.top(), (bounds.bottom() - size.y).max(bounds.top())),
    );
    Rect::from_min_size(top_left, size)
}

pub(crate) fn show(app: &mut CadApp, ui: &mut egui::Ui, bounds: Rect, hover: Option<Pos2>) {
    let t = Tokens::get();
    let p = ui.painter_at(bounds);
    if !at_cursor(app) {
        app.cmd.cursor_anchor = None;
        if let (Some(at), Some(text)) = (hover, &app.session.distance_readout)
            && app.session.settings.dynmode
            && app.session.settings.dynprompt
            && app.cmd.buffer.is_empty()
        {
            let text = text.lines().map(super::history_text).collect::<Vec<_>>().join("\n");
            let g = p.layout(text, crate::theme::body(), t.text, (bounds.width() - 20.).max(1.));
            let r = beside(bounds, at, g.size() + vec2(14., 10.));
            p.rect_filled(r, 3., t.cmd_bg);
            p.rect_stroke(r, 3., Stroke::new(1., t.cmd_border), egui::StrokeKind::Inside);
            p.galley(r.min + vec2(7., 5.), g, t.text);
        }
        return;
    }
    // Freeze the anchor while typing so the pointer can travel to a suggestion.
    let Some(at) = app.cmd.cursor_anchor.or(hover) else { return };
    app.cmd.cursor_anchor = Some(at);
    let rows = suggestions_in(&app.session, &app.cmd.buffer);
    let row_h = 23.;
    let width = if rows.is_empty() { 176. } else { SUGGESTION_WIDTH };
    // If neither side is wide enough, keep the list above or below the crosshair.
    // Scroll its visible slice with the keyboard selection in short drawing areas.
    let width = width.min(bounds.width());
    let horizontal = (at.x - bounds.left()).max(bounds.right() - at.x) - 18.;
    let vertical = (at.y - bounds.top()).max(bounds.bottom() - at.y) - 18.;
    let available = if width <= horizontal { bounds.height() } else { vertical };
    let count = rows.len().min(((available - 26.) / row_h).floor().max(0.) as usize);
    let selected = app.cmd.suggestion_index().unwrap_or(0).min(rows.len().saturating_sub(1));
    let first = (selected + 1).saturating_sub(count);
    let r = beside(bounds, at, vec2(width, 26. + count as f32 * row_h));
    let p = p.with_clip_rect(bounds.intersect(r));
    p.rect_filled(r, 3., t.list_bg);
    p.rect_stroke(r, 3., Stroke::new(1., t.cmd_border), egui::StrokeKind::Inside);
    let field = Rect::from_min_size(r.min, vec2(r.width(), 26.));
    p.rect_filled(field, 2., t.cmd_bg);
    p.rect_stroke(field, 2., Stroke::new(1., t.accent), egui::StrokeKind::Inside);
    let g = p.layout_no_wrap(app.cmd.buffer.clone(), crate::theme::body(), t.text);
    let x = (field.left() + 7.).min(field.right() - g.size().x - 6.);
    p.vline(x + g.size().x + 1., field.y_range().shrink(5.), Stroke::new(1., t.text));
    p.galley(pos2(x, field.center().y - g.size().y / 2.), g, t.text);
    ui.interact(field, ui.scope_id().with("cursor_entry"), Sense::click());
    for (i, s) in rows.iter().enumerate().skip(first).take(count) {
        let row = Rect::from_min_size(pos2(r.left(), field.bottom() + (i - first) as f32 * row_h), vec2(r.width(), row_h));
        let resp = ui.interact(row, ui.scope_id().with(("cursor_suggestion", i)), Sense::click());
        let selected = i == selected;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, resp.enabled(), selected, &s.display));
        if selected || resp.hovered() {
            p.rect_filled(row.shrink(1.), 2., if resp.hovered() { t.cmd_keyword_hover } else { t.list_row });
        }
        let icon = crate::palettes::DRAFTING
            .iter()
            .flat_map(|(_, a, b)| a.iter().chain(b.iter()))
            .find(|(_, id, _)| id.eq_ignore_ascii_case(&s.id))
            .map_or(crate::icons::Icon::Gear, |item| item.0);
        crate::icons::paint(&p, Rect::from_center_size(pos2(row.left() + 14., row.center().y), vec2(17., 17.)), icon, false);
        // Keep the command readable first. Elide long translations at the end, not the beginning.
        let text = |value: &str, font, color, width: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(value.to_owned(), font, color);
            job.wrap.max_width = width.max(0.);
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            p.layout_job(job)
        };
        let left = row.left() + 29.;
        let right = row.right() - 7.;
        let name = text(&s.display, crate::theme::body(), t.text, right - left);
        let room = right - left - name.size().x - 8.;
        p.galley(pos2(left, row.center().y - name.size().y / 2.), name, t.text);
        let label = crate::i18n::t(s.label);
        if room >= 24. {
            let hint = text(label, crate::theme::small(), t.text_dim, room);
            p.galley(pos2(right - hint.size().x, row.center().y - hint.size().y / 2.), hint, t.text_dim);
        }
        let resp = resp.on_hover_text(format!("{} — {label}", s.display));
        if resp.clicked() {
            app.cmd.suggestion = Some((app.cmd.buffer.clone(), i));
            super::submit(app);
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn avoids_corners_and_crosshair() {
        let bounds = Rect::from_min_size(Pos2::ZERO, vec2(800., 550.));
        for anchor in [bounds.min, bounds.max, bounds.left_bottom(), bounds.right_top(), bounds.center()] {
            let r = beside(bounds, anchor, vec2(SUGGESTION_WIDTH, 210.));
            assert!(bounds.contains_rect(r) && !r.contains(anchor));
        }
    }
}
