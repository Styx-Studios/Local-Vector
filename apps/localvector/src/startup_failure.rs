//! Telling the person why the app did not open, when there is no window to say it in.
//!
//! The Windows build has no console: an app opened from the Explorer or the Start menu that failed to
//! start just wasn't there. The reason goes to a message box then, in the person's language, and to the log
//! when this start has one (a refused command line opens none). Whoever reads standard error (a terminal, a script, a program that drives the app through its
//! control channel) gets it there, and never a box that nobody would close.

use std::io::Write;
use std::path::{Path, PathBuf};

use craft_platform::graphics::FailureText;
use localvector_ui_egui::i18n;

/// The app's name, as the message has it.
const APP: &str = "Local Vector";

/// Where the person is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// The system's message box.
    Box,
    Stderr,
}

/// Only Windows has a program without a console, and there the box is for a standard error that goes
/// nowhere, in an app that no program drives.
fn place(windows: bool, stderr_lost: bool, automated: bool) -> Place {
    if windows && stderr_lost && !automated { Place::Box } else { Place::Stderr }
}

/// Whether nobody can read standard error: no handle at all, or the null device. A terminal, a file and a
/// pipe have somebody at the other end. (`craft_platform` tells the same way, and keeps it to itself.)
#[cfg(windows)]
fn stderr_lost() -> bool {
    use std::io::IsTerminal as _;
    if std::io::stderr().is_terminal() {
        return false;
    }
    winapi_util::file::typ(winapi_util::HandleRef::stderr()).map_or(true, |kind| kind.is_unknown() || kind.is_char())
}

#[cfg(not(windows))]
fn stderr_lost() -> bool {
    false
}

/// The suite's message for a window that never opened, in the person's language.
pub fn text() -> FailureText {
    let lang = i18n::system_lang();
    FailureText::default().translated(|source| i18n::tr(lang, source).to_owned())
}

/// What kept the window from opening.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "wgpu"), allow(dead_code, reason = "only `gpu` tells a graphics failure from another"))]
pub enum Cause {
    /// The graphics: a new driver, or another choice of graphics, may solve it. `chosen` when
    /// `WGPU_BACKEND` chose them.
    Graphics { chosen: bool },
    /// Anything else: only the error itself helps.
    Other,
}

/// The title and the body of the message: `why` is the error, in English, and `log` the file with the rest.
fn message(text: &FailureText, cause: Cause, why: &str, log: Option<&Path>) -> (String, String) {
    let filled = |s: &str| s.replace("{app}", APP).replace("{backends}", "dx12, gl, vulkan");
    let mut parts = Vec::new();
    match cause {
        Cause::Graphics { chosen } => {
            parts.push(filled(if chosen { &text.summary_chosen } else { &text.summary }));
            parts.push(format!("{}\n{why}", filled(&text.tried)));
            parts.push(filled(if cfg!(windows) { &text.driver } else { &text.driver_elsewhere }));
            parts.push(filled(if chosen { &text.chosen } else { &text.by_hand }));
        }
        Cause::Other => parts.push(why.to_owned()),
    }
    if let Some(log) = log {
        parts.push(format!("{}\n{}", filled(&text.record), log.display()));
    }
    (filled(&text.title), parts.join("\n\n"))
}

/// What the box says of an automation folder that can't be opened; the error itself names the folder.
pub const ROOT_REFUSED: &str = "a folder that confines automation (--automation-read-root, --automation-write-root) can't be opened";

/// Who hears of a start that failed.
#[derive(Clone, Debug, Default)]
pub struct Audience {
    /// The log file of this start, when it has one.
    pub log: Option<PathBuf>,
    /// A program drives the app: it reads the exit code, and nobody would close a box.
    pub automated: bool,
}

impl Audience {
    /// Tell the person that the app did not open. The caller logs `why`, which puts it on standard error
    /// too, so there is nothing to add for whoever reads that.
    pub fn tell(&self, cause: Cause, why: &str) {
        self.tell_through(place(cfg!(windows), stderr_lost(), self.automated), cause, why, show);
    }

    fn tell_through(&self, place: Place, cause: Cause, why: &str, show: impl FnOnce(String, String)) {
        if place == Place::Box {
            let (title, body) = message(&text(), cause, why, self.log.as_deref());
            show(title, body);
        }
    }

    /// The app refuses to start: `why` on standard error, and `shown` in the box, for a person who can't read
    /// that. `shown` never holds an option's value, which may be a secret in the wrong place.
    pub fn refuse(&self, why: &str, shown: &str) {
        self.refuse_through(&mut std::io::stderr(), place(cfg!(windows), stderr_lost(), self.automated), why, shown, show);
    }

    fn refuse_through(&self, stderr: &mut impl Write, place: Place, why: &str, shown: &str, show: impl FnOnce(String, String)) {
        // Not `eprintln!`, which panics when standard error is a closed pipe: nobody is left to tell then.
        let _ = stderr.write_all(format!("localvector: {why}\n").as_bytes());
        self.tell_through(place, Cause::Other, shown, show);
    }
}

#[cfg(windows)]
fn show(title: String, body: String) {
    // The one button closes it: there is no answer to look at.
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(body)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

/// Never reached: [`place`] gives the box to Windows alone.
#[cfg(not(windows))]
fn show(title: String, body: String) {
    log::error!("{title}: {body}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_person_without_a_console_gets_the_box() {
        assert_eq!(place(true, true, false), Place::Box);
        assert_eq!(place(true, false, false), Place::Stderr, "a terminal, a file or a pipe shows it");
        assert_eq!(place(true, true, true), Place::Stderr, "nobody would close it");
        assert_eq!(place(false, true, false), Place::Stderr);
    }

    #[test]
    fn the_message_says_what_failed_and_the_way_out() {
        let text = FailureText::default();
        let log = Path::new("logs").join("localvector.log");
        let (title, body) = message(&text, Cause::Graphics { chosen: false }, "no adapter", Some(&log));
        assert_eq!(title, "Local Vector could not start");
        for part in ["none of the graphics drivers", "no adapter", "WGPU_BACKEND to one of dx12, gl, vulkan", &log.display().to_string()] {
            assert!(body.contains(part), "{part:?} missing from {body:?}");
        }
        assert!(!body.contains('{') && !title.contains('{'), "{title} {body}");
        // Whoever chose the graphics is told to let go of the choice, not to make one.
        let (_, body) = message(&text, Cause::Graphics { chosen: true }, "no adapter", None);
        assert!(body.contains("Remove it and open Local Vector again") && !body.contains("to one of"), "{body}");
        assert!(!body.contains("in this file"), "no log, no word of one: {body}");
        let (_, body) = message(&text, Cause::Other, "the event loop", None);
        assert_eq!(body, "the event loop", "another failure isn't blamed on the video driver");
    }

    /// The box has the reason alone; standard error has all of it, for whoever reads it.
    #[test]
    fn a_refused_start_tells_a_person_without_a_console() {
        let who = Audience::default();
        let refused = |place: Place| {
            let (mut stderr, mut boxes) = (Vec::<u8>::new(), Vec::<String>::new());
            who.refuse_through(&mut stderr, place, "cannot open `C:/secret`", ROOT_REFUSED, |_, body| boxes.push(body));
            assert_eq!(String::from_utf8(stderr).unwrap(), "localvector: cannot open `C:/secret`\n");
            boxes
        };
        assert_eq!(refused(Place::Box), [ROOT_REFUSED]);
        assert!(refused(Place::Stderr).is_empty());
    }

    /// Every phrase is in the catalogs of the languages the suite translates itself.
    #[test]
    fn the_message_is_translated() {
        for code in ["pt-br", "es", "ja"] {
            let lang = i18n::Lang::from_code(code).unwrap();
            // Only the lookups matter here.
            let _ = FailureText::default().translated(|source| {
                assert_ne!(i18n::tr(lang, source), source, "{code}: no translation");
                String::new()
            });
        }
    }
}
