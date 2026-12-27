//! What a close would lose, and what is written when there is no time to ask.
//!
//! An update closes the app through the normal path, whose question covers the documents alone, so
//! it waits while anything else would go too ([`LocalvectorApp::holds_open_work`]). The end of the
//! Windows session asks nothing at all: what can be written then is written
//! ([`LocalvectorApp::save_for_session_end`]).

use std::fmt::Write as _;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use localvector_engine::cmd::recovery::{self, RecoveryJob};
use localvector_engine::file_access::ScopeHandle;
use localvector_engine::guard::catch_panic;

use crate::LocalvectorApp;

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
    pub(crate) fn holds_open_work(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        let says = self.background_work();
        let working = self.closing.progress.moving(says, now);
        // A drag or a slider; text in a field, which the click on the card takes the keyboard from.
        let hands = ctx.input(|i| i.pointer.any_down()) || ctx.text_edit_focused();
        // A drag on the canvas, or a preview not applied yet.
        let drawing = self.session.in_interaction() || (self.session.tool_busy() && self.session.pointer_held());
        crate::unsaved::any_dirty(self) || working || hands || drawing || self.is_asking() || self.controlled()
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

#[cfg(test)]
#[path = "closing_tests.rs"]
mod tests;
