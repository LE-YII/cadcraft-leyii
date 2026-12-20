//! Alerts that appear in the frame that asks for them.
//!
//! An `egui::Modal` normally shows a frame late and then fades in over `animation_time`
//! (0.2 s): its area's first frame only measures it and draws nothing, and the dim behind it
//! fades with it. An alert that answers a key press or menu choice should be there at once.

/// A modal with no fade-in. On its first show it asks egui to run the pass again with the
/// measured size, so the first frame presented already draws it.
pub fn instant(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    if egui::AreaState::load(ctx, id).is_none() {
        ctx.request_discard("an instant modal's first show only measures it");
    }
    egui::Modal::new(id).area(egui::Modal::default_area(id).fade_in(false))
}

/// Only one file question can consume input in a pass. Keep the other workflows pending;
/// in particular, answering one prompt must not send the same Escape to the next one.
pub(crate) enum FilePrompt {
    Recovery,
    SaveLoss,
    SaveChanged,
    Close,
    #[cfg(windows)]
    ReadOnly,
    MissingGraphics,
    MissingFonts,
}

impl FilePrompt {
    pub(crate) fn active(app: &crate::CadApp) -> Option<Self> {
        if !app.recovery.items.is_empty() {
            return Some(Self::Recovery);
        }
        if app.save_loss.is_some() {
            return Some(Self::SaveLoss);
        }
        if app.save_changed.is_some() {
            return Some(Self::SaveChanged);
        }
        // The close queue also needs a pass if its current drawing was closed externally.
        if app.closing.is_some() {
            return Some(Self::Close);
        }
        #[cfg(windows)]
        if app.opening.asking() {
            return Some(Self::ReadOnly);
        }
        if app.opening.proxies.pending() {
            return Some(Self::MissingGraphics);
        }
        app.opening.fonts.pending().then_some(Self::MissingFonts)
    }

    pub(crate) fn show(self, app: &mut crate::CadApp, ctx: &egui::Context) {
        match self {
            Self::Recovery => crate::autosave::show(app, ctx),
            Self::SaveLoss => crate::save_loss::prompt(app, ctx),
            Self::SaveChanged => crate::save_changed::prompt(app, ctx),
            Self::Close => crate::closing::prompt(app, ctx),
            #[cfg(windows)]
            Self::ReadOnly => crate::opening::prompt(app, ctx),
            Self::MissingGraphics => crate::opening::proxies::show(app, ctx),
            Self::MissingFonts => crate::opening::fonts::show(app, ctx),
        }
    }
}
