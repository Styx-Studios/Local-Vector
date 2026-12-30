//! Software updates, background check at startup, and startup prompt modal.

use localvector_engine::Prefs;
use serde_json::Value;

use crate::LocalvectorApp;

use craft_update::updater::{Action, Updater};
use craft_update::{CheckResultDialog, CheckResultResponse};

#[derive(Default)]
pub(crate) struct Runtime {
    /// Only the installed app has one ([`LocalvectorApp::connect_updater`]): even idle it holds the
    /// window lock in the user's folders and calls off an update nothing waits for. Off in tests.
    pub(crate) updater: Option<Updater>,
    check_requested: bool,
    /// The updater had its first frame ([`tick`]).
    ticked: bool,
    /// The context of the last frame, to wake the UI when a check is queued from a menu callback.
    repaint: Option<egui::Context>,
    /// Whether the result of Help ▸ Check for Updates is in view.
    pub(crate) manual_window_open: bool,
}

impl LocalvectorApp {
    /// Lets the app look for a newer release, when it starts (the preference General › Check for
    /// Updates at Startup) and when asked, and install it. Only the desktop app's `main` calls it.
    pub fn connect_updater(&mut self) {
        self.updates_rt.updater = Some(Updater::new(&crate::UPDATE_APP, env!("CARGO_PKG_VERSION")));
    }
}

pub(crate) fn check(app: &mut LocalvectorApp) -> Result<Value, String> {
    if app.updates_rt.updater.is_none() {
        return Err("only the installed app looks for updates".into());
    }
    app.updates_rt.check_requested = true;
    app.updates_rt.manual_window_open = true;
    if let Some(ctx) = &app.updates_rt.repaint {
        ctx.request_repaint();
    }
    Ok(Value::Null)
}

/// Take the offer of an update off the screen, before the app opens a dialog of its own: the card
/// would cover it and keep its keys. The next start, or a check the person asks for, offers it again.
pub(crate) fn step_aside(app: &mut LocalvectorApp) {
    if let Some(updater) = &mut app.updates_rt.updater {
        // One that isn't on the screen yet waits for the dialog to close ([`tick`]) instead of being lost.
        if updater.prompt_open() {
            // Whether it was an offer or the strip, which stays, makes no difference.
            updater.dismiss_offer();
        }
        updater.dismiss_status();
    }
    app.updates_rt.manual_window_open = false;
}

/// Whether the check at start runs: the preference, on by default. The decision is a function of
/// its own because really calling the check goes to the network, which tests don't.
fn check_at_start_enabled(prefs: &Prefs) -> bool {
    prefs.check_updates_at_startup
}

pub(crate) fn tick(app: &mut LocalvectorApp, ctx: &egui::Context) {
    let startup = check_at_start_enabled(&app.session.prefs);
    let asking = app.is_asking();
    let rt = &mut app.updates_rt;
    rt.repaint = Some(ctx.clone());
    let Some(updater) = &mut rt.updater else { return };
    // What the updater finds, or a failed update has to say, waits while the app or the system asks
    // something: the card would come up over the question and take its keys. Not on the first frame, which has
    // nothing to show yet and takes the window's lock.
    let first = !std::mem::replace(&mut rt.ticked, true);
    if asking && !first {
        return;
    }
    if std::mem::take(&mut rt.check_requested) {
        updater.check_now(ctx);
    } else if startup {
        updater.check_at_start(ctx);
    }
    updater.tick(ctx);
}

/// Test-only: an updater whose files are all in `dir`.
#[cfg(test)]
fn updater_for_test(dir: &std::path::Path) -> Updater {
    Updater::new(&crate::UPDATE_APP, "0.0.1").with_paths(craft_update::Paths::under(dir))
}

/// Test-only: an update to 99.0.0.
#[cfg(test)]
fn release_for_test() -> craft_update::Release {
    craft_update::Release {
        tag: "v99.0.0".into(),
        version: craft_update::parse_version("99.0.0"),
        name: "Local Vector 99.0.0".into(),
        html_url: "https://github.com/Styx-Studios/Local-Vector/releases/tag/v99.0.0".into(),
        ..Default::default()
    }
}

/// Test-only: the check at start finds an update once `found` says so, or is dropped. Nothing goes to the
/// network.
#[cfg(test)]
pub(crate) fn find_for_test(app: &mut LocalvectorApp, dir: &std::path::Path, found: std::sync::mpsc::Receiver<()>) {
    let found = std::sync::Mutex::new(found);
    let source: craft_update::updater::CheckSource = std::sync::Arc::new(move || {
        let _ = found.lock().unwrap().recv();
        Ok(Some(release_for_test()))
    });
    app.session.prefs.check_updates_at_startup = true;
    app.updates_rt.updater = Some(updater_for_test(dir).with_source(source));
}

/// Test-only: the card of an update to 99.0.0, as after a check, from an updater whose files are all
/// in `dir`.
#[cfg(test)]
pub(crate) fn offer_for_test(app: &mut LocalvectorApp, dir: &std::path::Path) {
    let mut updater = updater_for_test(dir);
    updater.offer_without_a_pause(release_for_test());
    assert!(updater.prompt_open(), "the update card is up");
    // The check at start would go to the network.
    app.session.prefs.check_updates_at_startup = false;
    app.updates_rt.updater = Some(updater);
}

pub(crate) fn show(app: &mut LocalvectorApp, ctx: &egui::Context) {
    {
        let asking = app.is_asking();
        // The restart helper is scheduled before the app closes, so no update starts over open work.
        if app.updates_rt.updater.is_none() {
            return;
        }
        let held_by = app.open_work(ctx, std::time::Instant::now());
        let Some(updater) = &mut app.updates_rt.updater else { return };
        match updater.show_unless(ctx, held_by) {
            Action::OpenUrl(url) => app.open_url(&url),
            Action::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Action::None => {}
        }
        // An available update goes to the prompt above, which replaces the result dialog.
        let rt = &mut app.updates_rt;
        let Some(updater) = &mut rt.updater else { return };
        if rt.manual_window_open && updater.prompt_open() {
            rt.manual_window_open = false;
        }
        // Like the card, the result waits for the question to be answered ([`tick`]).
        if rt.manual_window_open && !asking {
            match CheckResultDialog::new(&crate::UPDATE_APP, env!("CARGO_PKG_VERSION")).show(ctx, updater.status()) {
                CheckResultResponse::None => {}
                CheckResultResponse::Close => rt.manual_window_open = false,
                CheckResultResponse::CheckAgain => updater.check_now(ctx),
            }
        }
        // Closing the dialog dismisses the outcome it showed.
        if !rt.manual_window_open {
            updater.dismiss_status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use localvector_engine::Session;

    /// General › Check for Updates at Startup: on as it ships, and off turns the check at start off.
    #[test]
    fn check_at_start_follows_the_preference() {
        assert!(check_at_start_enabled(&Prefs::default()));
        assert!(!check_at_start_enabled(&Prefs { check_updates_at_startup: false, ..Default::default() }));
    }

    #[test]
    fn default_runtime_is_idle() {
        let rt = Runtime::default();
        assert!(!rt.manual_window_open && rt.updater.is_none());
        // Without the installed app's updater the command says so instead of opening an empty window.
        let mut app = LocalvectorApp::new(Session::new(), Default::default());
        assert!(app.run("help.checkForUpdates", serde_json::json!({})).is_err());
        assert!(!app.updates_rt.manual_window_open);
    }

    #[test]
    fn startup_prompt_shows_and_closes() {
        let dir = localvector_testkit::TestDir::new();
        let mut app = LocalvectorApp::new(Session::new(), Default::default());
        let ctx = egui::Context::default();
        offer_for_test(&mut app, &dir);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            show(&mut app, ui.ctx());
        });
        output.textures_delta.clear();
        assert!(app.updates_rt.updater.as_ref().unwrap().prompt_open());
    }
}
