//! Help ▸ Check for Updates… and the card that reports its outcome (desktop only; the web build is
//! always the latest). The check itself is `craft_update::updater::Updater`.
//!
//! **A startup check is deliberately absent on this branch.** The app carries local features
//! upstream does not have, so an upstream release is neither newer nor compatible for it; a
//! prompt offering one invites replacing this build with a version missing them.
//!
//! The update *card* is `craft-update`'s own dialog, whose buttons ("LATER", "DOWNLOAD",
//! "What's new") are that crate's English strings. They are only reachable after the user asks for
//! a check, and this branch never offers an update: `show` skips the card when a release exists
//! and reports the release page instead, in the interface's language.

use craft_update::updater::{Status, Updater};
use craft_update::{CheckResultDialog, CheckResultResponse};

use crate::CadApp;

/// The version this build reports to the update check.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the update check and prompt are doing between frames.
pub struct Runtime {
    updater: Updater,
    /// Whether the host asked for a startup check (see [`CadApp::enable_update_check`]).
    enabled: bool,
    /// Help ▸ Check for Updates… was chosen; the next frame's `tick` starts it with the context.
    check_requested: bool,
    /// The check-result dialog is open (from a requested check until it is closed).
    result_open: bool,
    /// The current result was already written to the command history.
    result_echoed: bool,
}

impl Default for Runtime {
    fn default() -> Self {
        Self { updater: Updater::new(&crate::UPDATE_APP, VERSION), enabled: false, check_requested: false, result_open: false, result_echoed: false }
    }
}

impl CadApp {
    /// Turn on the startup update check (the desktop host does; tests and the web build do not).
    pub fn enable_update_check(&mut self) {
        self.updates_rt.enabled = true;
    }
}

/// Help ▸ Check for Updates…: check now, and show the result when there is nothing newer.
pub fn check_now(app: &mut CadApp) {
    app.updates_rt.check_requested = true;
    app.updates_rt.result_open = true;
    app.updates_rt.result_echoed = false;
}

/// Start the checks and collect the answers.
pub fn tick(app: &mut CadApp, ctx: &egui::Context) {
    let rt = &mut app.updates_rt;
    if std::mem::take(&mut rt.check_requested) {
        rt.updater.check_now(ctx);
    } else if rt.enabled {
        rt.updater.check_at_start(ctx);
    }
    rt.updater.tick(ctx);
    let outcome = match rt.updater.status() {
        Status::UpToDate => Some(crate::tl!("CADCraft is up to date.")),
        Status::Failed(_) => Some(crate::tl!("Could not check for updates.")),
        Status::Idle | Status::Checking => None,
    };
    let Some(message) = outcome else {
        // A check that found an update leaves `Idle`; the prompt takes over from the dialog.
        if rt.result_open && matches!(rt.updater.status(), Status::Idle) {
            rt.result_open = false;
        }
        return;
    };
    if !rt.result_open {
        rt.updater.dismiss_status();
    } else if !std::mem::replace(&mut rt.result_echoed, true) {
        app.session.echo(message);
    }
}

/// Draw the result card while it is open, and skip the update prompt.
///
/// A check that finds a release leaves the status `Idle` with a prompt queued inside the updater.
/// This branch does not offer that update, so the prompt is never shown: the release page is named
/// in the command history instead, which is the only useful thing to say about another build.
pub fn show(app: &mut CadApp, ctx: &egui::Context) {
    let rt = &mut app.updates_rt;
    if rt.updater.prompt_open() {
        let _ = rt.updater.show_if(ctx, false);
        rt.updater.dismiss_status();
        app.session.echo(format!(
            "{} — {}",
            crate::tl!("This build updates with its own source tree; the release page is:"),
            crate::UPDATE_APP.releases_url()
        ));
        return;
    }
    if rt.result_open {
        match CheckResultDialog::new(&crate::UPDATE_APP, VERSION).show(ctx, rt.updater.status()) {
            CheckResultResponse::Close => {
                rt.result_open = false;
                rt.updater.dismiss_status();
            }
            CheckResultResponse::CheckAgain => {
                rt.result_echoed = false;
                rt.check_requested = true;
            }
            CheckResultResponse::None => {}
        }
    }
}
