//! What a close would lose, and what is written when there is no time to ask.
//!
//! An update closes the app through the normal path, whose question covers the documents alone, so
//! it waits while anything else would go too ([`LocalvectorApp::open_work`]). The end of the
//! Windows session asks nothing at all: what can be written then is written
//! ([`LocalvectorApp::save_for_session_end`]).

use std::fmt::Write as _;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use localvector_engine::cmd::recovery::{self, RecoveryJob};
use localvector_engine::file_access::ScopeHandle;
use localvector_engine::guard::catch_panic;
use serde_json::{Map, Value};

use crate::state::Dialog;
use crate::{LocalvectorApp, unsaved};

mod notice;

/// How long background work that reports nothing new still holds an update. It should end by itself;
/// a printer driver or a network folder that never answers must not hold every update from then on.
const STUCK: Duration = Duration::from_secs(10 * 60);

/// How long one phase of the end of the session may take before it stops waiting for the recovery
/// copies, the writing of the preferences included. There are two phases, and the system gives about
/// five seconds for everything; a copy that takes longer goes on being written for as long as the
/// process lives.
const SESSION_END_WAIT: Duration = Duration::from_millis(1500);

/// How long, of that time, the preferences wait for the recovery folder to answer, so that the copies start
/// before them.
const FOLDER_FIRST: Duration = Duration::from_millis(200);

/// This module's state in the app.
#[derive(Default)]
pub(crate) struct Closing {
    progress: Progress,
    copies: LastCopies,
    asked: Option<Asked>,
    dialog: DialogWatch,
    notice: Option<notice::Notice>,
}

/// Most dialogs, one waiting behind another, that a close puts aside.
const MAX_DIALOGS: usize = 100;

/// What a person asked to close.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Close {
    /// The document with this uid.
    Document(u64),
    All,
    App,
}

/// A close on its way: it runs at the end of a pass, after what was being typed is in the document.
struct Asked {
    what: Close,
    /// The field that had the keyboard gave it up, in a pass that drew it since.
    let_go: bool,
    /// It waits for the work in the background, and the person goes on working.
    waits: bool,
}

/// How often a close that waits looks at the work again, which wakes nothing when it ends.
const LOOK_AGAIN: Duration = Duration::from_millis(100);

/// The open dialog as it came up, to tell whether the person changed anything in it.
#[derive(Default)]
struct DialogWatch {
    /// [`crate::dialogs::question`]: another dialog of the same kind can follow it with other answers.
    question: Option<egui::Id>,
    first: Map<String, Value>,
    touched: bool,
}

/// Whether field `key` of a dialog holds something to lose: not what the app keeps there for itself,
/// nor how the dialog is being looked at.
fn is_an_answer(key: &str) -> bool {
    !key.starts_with("__") && !matches!(key, "tab" | "section" | "category" | "search" | "filter" | "page" | "preview" | "view")
}

impl DialogWatch {
    /// After a pass: until a `hand` touches it, what changes in a dialog is the app still filling it in.
    fn note(&mut self, dialog: Option<&Dialog>, hand: bool) {
        let Some(d) = dialog else {
            *self = Self::default();
            return;
        };
        let question = Some(crate::dialogs::question(d));
        if self.question != question {
            *self = Self { question, first: d.fields.clone(), touched: false };
            return;
        }
        self.touched |= hand;
        if !self.touched && self.first != d.fields {
            self.first.clone_from(&d.fields);
        }
    }

    fn changed(&self, d: &Dialog) -> bool {
        let answers =
            |fields: &Map<String, Value>| fields.iter().filter(|(k, _)| is_an_answer(k)).map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>();
        self.question == Some(crate::dialogs::question(d)) && answers(&self.first) != answers(&d.fields)
    }
}

/// The background work as it was last seen, and since when it has said the same.
#[derive(Default)]
struct Progress(Option<(String, Instant)>);

impl Progress {
    /// Takes what the work says at `now` → whether it is still worth waiting for.
    fn moving(&mut self, says: String, now: Instant) -> bool {
        if says.is_empty() {
            self.0 = None;
            return false;
        }
        match &self.0 {
            Some((last, since)) if *last == says => now.saturating_duration_since(*since) < STUCK,
            _ => {
                self.0 = Some((says, now));
                true
            }
        }
    }
}

/// A copy's number and how its writing went.
type Written = (u64, Result<(), String>);

/// The recovery copies the end of a session started, each on a thread of its own: the background
/// worker may be busy with something slow.
#[derive(Default)]
struct LastCopies {
    done: Option<(Sender<Written>, Receiver<Written>)>,
    running: Vec<(u64, RecoveryJob)>,
    next: u64,
}

impl LocalvectorApp {
    /// Whether closing the app now would lose something the person started. Each line ends by itself
    /// in a bounded time or is on the screen for the person to end: what can stay for good out of
    /// sight is not here, or an update would never install and nobody would know why. What a close
    /// loses all the same is in `AGENTS.md`.
    ///
    /// → what to do about it, for the person who asked for the update, in the UI language.
    pub(crate) fn open_work(&mut self, ctx: &egui::Context, now: Instant) -> Option<&'static str> {
        let says = self.background_work();
        let working = self.closing.progress.moving(says, now);
        // A drag or a slider; text in a field, which the click on the card takes the keyboard from.
        let hands = ctx.input(|i| i.pointer.any_down()) || ctx.text_edit_focused();
        // A drag on the canvas, or a preview not applied yet.
        let drawing = self.session.in_interaction() || (self.session.tool_busy() && self.session.pointer_held());
        if self.is_asking() {
            Some(tl!("Answer the open dialog first; the update restarts the app."))
        } else if hands || drawing {
            Some(tl!("Finish what you are editing first; the update restarts the app."))
        } else if unsaved::any_dirty(self) {
            Some(tl!("Save or close your documents first; the update restarts the app."))
        } else if working || self.controlled() {
            Some(tl!("Wait for the work in progress to finish first; the update restarts the app."))
        } else {
            None
        }
    }

    /// A person closes `what`, with a key, a menu, a button of the window or the system. It runs at the
    /// end of this pass, or of the next one when a field has to take what was typed in it first. (A
    /// command of the control channel closes at once: it answers for what it finds.)
    pub(crate) fn person_closes(&mut self, what: Close) {
        self.closing.asked = Some(Asked { what, let_go: false, waits: false });
    }

    /// Work in the background failed. A close that waited for it doesn't go on: it would take the news of
    /// the failure with it.
    pub(crate) fn keep_open_after_a_failure(&mut self) {
        if self.closing.asked.take_if(|asked| asked.waits).is_some() {
            self.closing.notice = None;
        }
    }

    /// Whether the close on its way waits for a save, an export or a print to end: a document counts as
    /// saved only then, and the file would be cut short. Waiting on this thread would freeze the window for
    /// as long as it takes, and with it the Cancel of the export.
    fn close_waits_for_work(&mut self, ctx: &egui::Context) -> bool {
        let Some(asked) = &mut self.closing.asked else { return false };
        if self.background.jobs.is_empty() {
            if std::mem::take(&mut asked.waits) {
                // What was typed since has to be taken first, as when it was asked for.
                asked.let_go = false;
                self.closing.notice = None;
            }
            return false;
        }
        if !std::mem::replace(&mut asked.waits, true) {
            for job in &mut self.background.jobs {
                job.hidden = false;
            }
            self.say_waiting(ctx);
        }
        ctx.request_repaint_after(LOOK_AGAIN);
        true
    }

    /// Whether a close a person asked for has yet to run.
    pub(crate) fn close_is_under_way(&self) -> bool {
        self.closing.asked.is_some()
    }

    /// Whether closing the app has to wait for the end of the pass: something is begun, or not saved.
    pub(crate) fn close_has_to_ask(&self, ctx: &egui::Context) -> bool {
        let begun = typing_anywhere(ctx) || self.ui.dialog.is_some() || self.drag_under_way(ctx);
        begun || !self.background.jobs.is_empty() || unsaved::any_dirty(self)
    }

    /// Before a pass draws anything: with a close on its way, the field being typed in gives up the
    /// keyboard, and takes its text as after a click elsewhere.
    pub(crate) fn begin_closing_pass(&mut self, ctx: &egui::Context) {
        let Some(asked) = self.closing.asked.as_mut().filter(|asked| !asked.waits) else { return };
        asked.let_go = true;
        crate::widgets::take_the_keyboard_from_a_field(ctx);
    }

    /// Before a panel is drawn in a window of its own (`ctx` is that window's): the same for a field there.
    /// Each window has its own focus, and the one that closes says nothing of the others.
    pub(crate) fn close_takes_the_text_of_a_window(&self, ctx: &egui::Context) {
        if self.closing.asked.as_ref().is_some_and(|asked| asked.let_go && !asked.waits) {
            crate::widgets::take_the_keyboard_from_a_field(ctx);
        }
    }

    /// After a pass drew everything: the close on its way.
    pub(crate) fn end_closing_pass(&mut self, ctx: &egui::Context) {
        let hand = ctx.input(|i| {
            let by_hand = |e: &egui::Event| {
                matches!(
                    e,
                    egui::Event::Key { pressed: true, .. }
                        | egui::Event::PointerButton { pressed: true, .. }
                        | egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Cut
                        | egui::Event::Ime(_)
                        | egui::Event::MouseWheel { .. }
                )
            };
            i.events.iter().any(by_hand)
        });
        self.closing.dialog.note(self.ui.dialog.as_ref(), hand);
        if self.close_waits_for_work(ctx) {
            return;
        }
        let typing = typing_anywhere(ctx);
        let Some(asked) = self.closing.asked.take_if(|asked| asked.let_go || !typing) else {
            if self.closing.asked.is_some() {
                ctx.request_repaint();
            }
            return;
        };
        crate::app_menus::close_all(self, ctx);
        self.ui.palette_open = false;
        self.closing.notice = None;
        if self.drag_under_way(ctx) || !self.put_dialog_aside() {
            self.say_unfinished(ctx);
            bring_back(ctx);
            return;
        }
        let closed = match asked.what {
            // Gone already: nothing left to do.
            Close::Document(uid) => match self.session.documents().iter().position(|d| d.uid == uid) {
                Some(i) => unsaved::close(self, i),
                None => return,
            },
            Close::All => unsaved::close_all(self, "closeAll"),
            Close::App => unsaved::close_all(self, "quit"),
        };
        if let Err(e) = closed {
            self.status(e);
        }
        if self.ui.dialog.is_some() {
            bring_back(ctx);
        }
        ctx.request_repaint();
    }

    /// Whether a drag on the canvas is being made: what it does is not in the document yet.
    fn drag_under_way(&self, ctx: &egui::Context) -> bool {
        let held = self.session.pointer_held() && ctx.input(|i| i.pointer.any_down());
        held && (self.session.tool_busy() || self.session.in_interaction())
    }

    /// Cancels the open dialog, unless something was changed in it, or in the one it was opened over
    /// → whether none is left.
    fn put_dialog_aside(&mut self) -> bool {
        let Some(d) = &self.ui.dialog else { return true };
        // The question of the close before this one is asked again.
        if d.kind != unsaved::KIND && (d.fields.contains_key(crate::dialogs::PARENT) || self.closing.dialog.changed(d)) {
            return false;
        }
        // Closing one can bring up another that waited for its turn (the missing fonts of the next
        // document), which nobody has touched.
        for _ in 0..MAX_DIALOGS {
            crate::dialogs::cancel(self);
            if self.ui.dialog.is_none() {
                return true;
            }
        }
        false
    }

    /// Whether a dialog of the app or of the system, or the screen color sampler, waits for its answer.
    pub(crate) fn is_asking(&self) -> bool {
        self.ui.dialog.is_some() || self.file_dialog_open() || self.screen_sampler.is_some()
    }

    /// Is a request of the control channel still being carried out: input it has yet to inject, or a
    /// capture of the window it waits for?
    fn controlled(&self) -> bool {
        !self.synthetic.is_empty() || !self.pending_screenshots.is_empty() || !self.queued_screenshots.is_empty()
    }

    /// What the work off the UI thread says of itself; empty when there is none.
    fn background_work(&self) -> String {
        let mut says = String::new();
        // Writing to a `String` can't fail.
        for job in &self.background.jobs {
            let _ = write!(says, "job {} {:?};", job.id(), job.progress.as_ref().map(|p| p.counts()));
        }
        for file in &self.opening.pending {
            let _ = write!(says, "open {};", file.path);
        }
        for run in &self.plugin_runs.running {
            let _ = write!(says, "plugin {};", run.id());
        }
        for run in &self.trace_runs.running {
            let _ = write!(says, "trace {} {:?};", run.id(), run.fraction());
        }
        if !self.placing.pending.is_empty() {
            let _ = write!(says, "place {};", self.placing.pending.len());
        }
        if self.clipboard_publishing.is_pending() {
            let _ = write!(says, "copy {};", self.clipboard_publishing.latest());
        }
        says
    }

    /// The session ends and nobody will answer a question: every changed document goes to Data
    /// Recovery, and `save_preferences` writes the preferences. Runs inside the system's message: no
    /// dialog, and no wait without an end. The copies are written with Data Recovery's timer off too,
    /// and of complex documents: those preferences spare the person pauses while working, and here the
    /// work would be lost with no question asked → how many copies are still being written.
    pub fn save_for_session_end(&mut self, save_preferences: impl FnOnce(&mut Self)) -> usize {
        let deadline = Instant::now() + SESSION_END_WAIT;
        self.finish_last_copies(None);
        // Either folder may be on a network that is gone and never answer, and both are used here, on the UI
        // thread, with no limit of time: the preferences are written on it, and starting the copies reads the
        // recovery folder and takes an area in it. So that folder is asked on a thread of its own first. One
        // that answers has its copies on their way before the preferences can hang; one that doesn't comes
        // after them. A panic in one part (a bug, logged by the guard) doesn't keep the other from being written.
        let folder = self.ask_the_recovery_folder();
        let copies_first = folder.as_ref().is_some_and(|answer| answer.recv_timeout(FOLDER_FIRST).is_ok());
        if copies_first {
            self.try_last_copies();
        }
        let _ = catch_panic(|| save_preferences(self));
        if !copies_first {
            match folder.map(|answer| answer.recv_timeout(deadline.saturating_duration_since(Instant::now()))) {
                Some(Err(RecvTimeoutError::Timeout)) => log::warn!("the session ends without recovery copies: their folder doesn't answer"),
                // Whatever it answered: starting the copies says what is wrong.
                _ => self.try_last_copies(),
            }
        }
        self.finish_last_copies(Some(deadline));
        let left = self.closing.copies.running.len();
        if left > 0 {
            log::warn!("the session ends with {left} recovery copies still being written");
        }
        left
    }

    /// [`Self::start_last_copies`], with what kept it from starting them in the log.
    fn try_last_copies(&mut self) {
        if let Err(e) = catch_panic(|| self.start_last_copies()).unwrap_or_else(Err) {
            log::warn!("the session ends without recovery copies: {e}");
        }
    }

    /// Look at the recovery folder on a thread of its own, when there is a document to copy → where it says
    /// that the folder answered.
    fn ask_the_recovery_folder(&self) -> Option<Receiver<()>> {
        let store = crate::unsaved::any_dirty(self).then(|| recovery::store(&self.session)).flatten()?;
        let (answer, answered) = channel();
        let scope = ScopeHandle::capture();
        let spawned = std::thread::Builder::new().name("localvector-ask-recovery".into()).spawn(move || {
            // What it holds, or an error, is for `start_last_copies`: only the answer counts here.
            let _ = scope.run(|| catch_panic(|| store.areas()));
            // The app may have stopped waiting.
            let _ = answer.send(());
        });
        // Without a thread the channel is closed already, and nobody waits.
        spawned.is_ok().then_some(answered)
    }

    /// Start the copy of every changed document that has none up to date nor on its way.
    fn start_last_copies(&mut self) -> Result<(), String> {
        if !crate::unsaved::any_dirty(self) {
            return Ok(());
        }
        let store = recovery::store(&self.session).ok_or("there is nowhere to keep them")?;
        let jobs = recovery::last_jobs(&mut self.session, &store).map_err(|e| e.to_string())?;
        let copies = &mut self.closing.copies;
        for job in jobs {
            let on_its_way = |st| copies.running.iter().any(|(_, running)| running.holds(st));
            if self.session.documents().iter().any(|st| st.uid == job.uid && on_its_way(st)) {
                continue;
            }
            let (done, _) = copies.done.get_or_insert_with(channel);
            copies.next += 1;
            let (id, done, scope) = (copies.next, done.clone(), ScopeHandle::capture());
            let (work, store) = (job.clone(), store.clone());
            let spawned = std::thread::Builder::new().name("localvector-last-copy".into()).spawn(move || {
                let written = scope.run(|| catch_panic(|| work.write(store.as_ref()))).and_then(|r| r).map(|_| ());
                // The app may be gone: nobody is left to tell.
                let _ = done.send((id, written));
            });
            match spawned {
                Ok(_) => copies.running.push((id, job)),
                Err(e) => log::warn!("no recovery copy of {}: {e}", job.title),
            }
        }
        Ok(())
    }

    /// Take the results of the copies that are written: those there now, or, with a `deadline`, all
    /// of them until then. One the disk refused is started again by the next phase.
    pub(crate) fn finish_last_copies(&mut self, deadline: Option<Instant>) {
        while !self.closing.copies.running.is_empty() {
            let Some((_, results)) = &self.closing.copies.done else { return };
            let result = match deadline {
                Some(at) => results.recv_timeout(at.saturating_duration_since(Instant::now())).ok(),
                None => results.try_recv().ok(),
            };
            let Some((id, written)) = result else { return };
            let running = &mut self.closing.copies.running;
            let Some(i) = running.iter().position(|(n, _)| *n == id) else { continue };
            let (_, job) = running.remove(i);
            match written {
                Ok(()) => job.finish(&mut self.session),
                Err(e) => log::warn!("no recovery copy of {}: {e}", job.title),
            }
        }
    }
}

fn typing_in_a_window_id() -> egui::Id {
    egui::Id::unique("closing-typing-in-a-window")
}

/// After a panel was drawn in a window of its own (`ctx` is that window's): notes whether a field there is
/// being typed in, in passes of the main window.
pub(crate) fn note_typing_in_a_window(ctx: &egui::Context) {
    if ctx.text_edit_focused() {
        let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
        ctx.data_mut(|d| d.insert_temp(typing_in_a_window_id(), pass));
    }
}

/// Whether a field is being typed in, in the main window or in one a panel floats in.
fn typing_anywhere(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    ctx.text_edit_focused() || ctx.data(|d| d.get_temp::<u64>(typing_in_a_window_id())).is_some_and(|at| at + 1 >= pass)
}

/// The close of a minimized window has something to say: back on the screen, where it can be answered.
fn bring_back(ctx: &egui::Context) {
    if ctx.input(|i| i.viewport().minimized) == Some(true) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }
}

#[cfg(test)]
#[path = "closing_tests.rs"]
mod tests;
