//! The system clipboard's formats: Copy and Cut publish every flavour the engine makes
//! ([`Session::clipboard_flavours`](localvector_engine::Session::clipboard_flavours): text, SVG,
//! PDF, PNG), and a Paste first turns what another app copied (SVG, PDF, EPS, an EMF, text, a bitmap,
//! or a copied file that is one of them) into the internal clipboard with the `clipboard.import*`
//! commands. The host installs the platform side as
//! [`Services::system_clipboard`](crate::Services::system_clipboard); without it (the web) Copy
//! publishes SVG text through egui and Paste takes SVG text, and the pictures and files the host
//! reads from a paste itself ([`LocalvectorApp::paste_from_host`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;

use localvector_engine::cmd::clipboard::{
    AI, BITMAP, Clipboard, EMF, EPS, Flavour, ImageRead, PASTE_ORDER, PDF, PNG, SVG, TEXT, looks_like_svg, names_a_picture,
};
use serde_json::{Value, json};

use crate::LocalvectorApp;
use crate::background::{self, Writer};

/// The platform clipboard, with every format it carries.
pub trait SystemClipboard {
    /// Replace the clipboard's contents with `flavours` (best first; none empties it).
    fn write(&mut self, flavours: &[Flavour]) -> Result<(), String>;
    /// Does the clipboard still hold what [`Self::write`] last put there (nothing copied since)?
    fn holds_ours(&mut self) -> bool;
    /// The first of `mimes` the clipboard holds, `None` when it holds none of them; `image/*` is any
    /// bitmap (returned as PNG, BMP…). Err: what it holds can't be known, or couldn't be read (another
    /// app has it open). Not every host can tell: on X11 an owner that doesn't answer in time reads as
    /// `None`.
    fn read(&mut self, mimes: &[&'static str]) -> Result<Option<Flavour>, String>;
    /// Does the clipboard hold one of `mimes`? Cheap enough to ask a few times a second.
    fn has(&mut self, mimes: &[&'static str]) -> bool;
    /// [`Self::read`], except that a bitmap the host converts to PNG (Windows' device-independent
    /// bitmap, the image Linux gives) comes back as the work that converts it
    /// ([`ClipboardRead::Later`]), for a paste that runs it off the UI thread. By default every
    /// flavour is read at once.
    fn read_deferred(&mut self, mimes: &[&'static str]) -> Result<Option<ClipboardRead>, String> {
        self.read(mimes).map(|f| f.map(ClipboardRead::Now))
    }
    /// A number that is another one each time any app replaces or empties what the clipboard holds,
    /// where the system keeps one. It needs no access to the clipboard, which another app may have open.
    fn stamp(&mut self) -> Option<u64> {
        None
    }
}

/// What [`SystemClipboard::read_deferred`] read.
pub enum ClipboardRead {
    /// The flavour.
    Now(Flavour),
    /// The work that makes the flavour from the bytes read (a bitmap decoded and encoded as PNG).
    Later(MakeFlavour),
}

/// Makes a flavour from bytes read off the clipboard, on any thread; `None` when it can't be made.
pub type MakeFlavour = Box<dyn FnOnce() -> Option<Flavour> + Send>;

impl ClipboardRead {
    /// The flavour, made at once when it is work.
    pub fn flavour(self) -> Option<Flavour> {
        match self {
            Self::Now(f) => Some(f),
            Self::Later(make) => make(),
        }
    }
}

/// Makes a second system-clipboard handle, to check off the UI thread whether Paste has something
/// to take ([`Services::clipboard_probe`](crate::Services::clipboard_probe)). It is called on that
/// thread and the handle lives and dies there, so the handle needn't be `Send`.
pub type ClipboardProbeFactory = Box<dyn FnOnce() -> Box<dyn SystemClipboard> + Send>;

/// The Copy or Cut whose formats go to the system clipboard ([`LocalvectorApp::publish_clipboard`]).
#[derive(Default)]
pub(crate) struct Publishing {
    /// The number of the latest Copy or Cut, raised by one when a copy through egui drops the
    /// formats not written yet. Only the formats of the Copy or Cut with this number are made and
    /// written.
    latest: Arc<AtomicU64>,
    /// The latest one's formats wait to be written.
    pending: bool,
    /// The last copy that the system clipboard and the internal one shared.
    shared: Option<Shared>,
    /// The system clipboard's number when the Type tool last copied, before that copy reached it.
    type_copied_at: Option<u64>,
    /// What the status bar says once the paste under way has run ([`LocalvectorApp::without_the_clipboard`]).
    pub(crate) note: Option<&'static str>,
}

/// A copy of the app's, or of another app's that a paste loaded, as it came to the internal clipboard.
struct Shared {
    /// The internal clipboard then. What replaces it without a word to the system clipboard (an
    /// artboard's Copy, `clipboard.import*`) is another copy, which this says nothing about.
    clipboard: Clipboard,
    /// The system clipboard's number then ([`SystemClipboard::stamp`]).
    stamp: Option<u64>,
    /// The system clipboard held it, in a format that Paste reads back everywhere.
    held: bool,
    /// It was cut, and not pasted yet: unless the Cut was undone, the art is no longer in the document.
    cut: bool,
}

/// Why nothing is pasted when the system clipboard holds nothing Paste can take (it is empty, or holds
/// files that are no art) and the internal one is empty or older than that.
pub(crate) const NOTHING: &str = "the clipboard has nothing that can be pasted";

/// Why nothing is pasted when the system clipboard couldn't be read and the internal one is empty, or
/// something else is known to have been copied since.
pub(crate) const UNREADABLE: &str = "the clipboard couldn't be read";

/// What the status bar says of a paste that took the internal clipboard because the system's couldn't be
/// read, when something else may have been copied since, or was and the art pasted is a cut.
pub(crate) const EARLIER_COPY: &str = "The clipboard couldn't be read, so an earlier copy was pasted";

/// What the status bar says of a paste that took the art cut last, not pasted until then, because the
/// system clipboard holds nothing Paste can take.
pub(crate) const EARLIER_CUT: &str = "Nothing on the clipboard can be pasted, so the art cut earlier was pasted";

/// What a Paste does without the system clipboard: it takes the internal one, with what the status bar
/// then says, or pastes nothing, for the reason given.
pub(crate) type Fallback = Result<Option<&'static str>, &'static str>;

/// `why` as the status bar says it of a Paste that pasted nothing.
pub(crate) fn not_pasted(why: impl std::fmt::Display) -> String {
    format!("Couldn't paste from the clipboard: {why}")
}

impl Publishing {
    /// Whether the latest Copy or Cut still has formats waiting to be written to the system clipboard.
    pub(crate) fn is_pending(&self) -> bool {
        self.pending
    }

    /// The number of the latest Copy or Cut: it changes with each Copy or Cut, and with each copy
    /// through egui that drops the formats not written yet.
    pub(crate) fn latest(&self) -> u64 {
        self.latest.load(Ordering::SeqCst)
    }
}

/// Does a flavour of type `mime` load with `clipboard.importImage` ([`import_command`])?
pub(crate) fn imports_as_image(mime: &str) -> bool {
    ![TEXT, SVG, PDF, AI, EPS, EMF].contains(&mime)
}

/// The command (and its params) that loads `f` into the internal clipboard, centred on `center`.
pub(crate) fn import_command(f: &Flavour, center: Option<[f64; 2]>) -> (&'static str, Value) {
    let b64 = || localvector_format::base64_encode(&f.data);
    match f.mime {
        TEXT => {
            let text = String::from_utf8_lossy(&f.data);
            if looks_like_svg(&text) {
                ("clipboard.importSvg", json!({ "svg": text, "center": center }))
            } else {
                ("clipboard.importText", json!({ "text": text, "center": center }))
            }
        }
        SVG => ("clipboard.importSvg", json!({ "dataBase64": b64(), "center": center })),
        PDF => ("clipboard.importPdf", json!({ "dataBase64": b64(), "center": center })),
        AI => ("clipboard.importPdf", json!({ "dataBase64": b64(), "editingData": true, "center": center })),
        EPS => ("clipboard.importEps", json!({ "dataBase64": b64(), "center": center })),
        EMF => ("clipboard.importEmf", json!({ "dataBase64": b64(), "center": center })),
        mime => ("clipboard.importImage", json!({ "dataBase64": b64(), "mime": mime, "center": center })),
    }
}

impl LocalvectorApp {
    /// After Copy, or Cut (`cut`): offer the copied objects to other apps. With the system clipboard
    /// service, the background worker makes the formats from a copy of the clipboard
    /// ([`background::run`]) and they are written when they are ready. While the worker has a
    /// save, an export, a print or a recovery copy to finish, they are made and written at once
    /// instead. A later Copy or Cut, or a copy through egui
    /// ([`Self::drop_formats_after_egui_copy`]), drops the formats not written yet. While the
    /// latest Copy or Cut's formats wait to be written, Paste takes the internal clipboard, and
    /// while a text field or type has the keyboard the app waits for them
    /// ([`Self::write_formats_before_text_input`]). Once they are written, the status bar shows
    /// the first of the PNG's and PDF's warnings.
    pub(crate) fn publish_clipboard(&mut self, cut: bool) {
        if self.services.system_clipboard.is_none() {
            if self.session.prefs.copy_as_svg {
                self.clipboard_out = self.session.clipboard_svg();
                self.clipboard_published = self.clipboard_out.clone();
            }
            return;
        }
        // Until its formats are written, the system clipboard has not seen this copy.
        let stamp = self.clipboard_stamp();
        self.clipboard_publishing.shared = Some(Shared { clipboard: self.session.clipboard.clone(), stamp, held: false, cut });
        let (clip, svg, pdf) = (self.session.clipboard.clone(), self.session.prefs.copy_as_svg, self.session.prefs.copy_as_pdf);
        let latest = self.clipboard_publishing.latest.clone();
        let n = latest.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        self.clipboard_publishing.pending = true;
        let (tx, made) = channel();
        let work = move |_: Writer| {
            // These formats are not made when a later Copy or Cut, or a copy through egui, dropped them.
            if latest.load(Ordering::SeqCst) == n {
                // The receiver is gone only when the job was dropped unapplied.
                let _ = tx.send(clip.flavours_with_warnings(svg, pdf));
            }
            Ok(Value::Null)
        };
        let then = move |app: &mut LocalvectorApp, r: Result<Value, String>| {
            let publishing = &mut app.clipboard_publishing;
            if publishing.latest.load(Ordering::SeqCst) != n {
                return Ok(Value::Null);
            }
            publishing.pending = false;
            let formats = r.and_then(|_| made.try_recv().map_err(|e| e.to_string()));
            let mut held = false;
            let written = formats.and_then(|(f, warnings)| {
                app.services.system_clipboard.as_mut().map_or(Ok(()), |cb| cb.write(&f))?;
                held = f.iter().any(|f| [TEXT, PNG].contains(&f.mime));
                Ok(warnings)
            });
            // Also when the write failed, which can leave the clipboard empty: no later copy did it.
            let stamp = app.clipboard_stamp();
            if let Some(shared) = app.clipboard_publishing.shared.as_mut() {
                (shared.stamp, shared.held) = (stamp, held);
            }
            match written {
                Err(e) => app.ui.status = format!("Couldn't copy to the system clipboard: {e}"),
                // Show the first of the PNG's and PDF's warnings (an image that couldn't be decoded,
                // type in the fallback font).
                Ok(warnings) => {
                    if let Some(first) = warnings.into_iter().next() {
                        app.ui.status = first;
                    }
                }
            }
            Ok(Value::Null)
        };
        // Only the formats of other copies (jobs without a label) may be ahead of these on the worker.
        let free = self.background.jobs.iter().all(|j| j.label.is_empty());
        // No label: the status bar doesn't show the job, and only a failure or a warning changes
        // the status.
        if let Err(e) = background::run(self, free, String::new(), None, work, then) {
            self.ui.status = e;
        }
    }

    /// End of a frame: when something copied text or a picture through egui this frame (a text
    /// field, the Type tool), the formats of an earlier Copy or Cut that are not written yet are
    /// dropped, and the system clipboard keeps that copy.
    pub(crate) fn drop_formats_after_egui_copy(&mut self, ctx: &egui::Context) {
        let copied = ctx.output(|o| o.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(_) | egui::OutputCommand::CopyImage(_))));
        let publishing = &mut self.clipboard_publishing;
        if copied && publishing.pending {
            publishing.latest.fetch_add(1, Ordering::SeqCst);
            publishing.pending = false;
        }
    }

    /// Start of a frame, before the background results that arrived are applied: while a text
    /// field or type has the keyboard (egui's or the Type tool's), the formats a Copy or Cut is
    /// making are written first ([`Self::written_clipboard_text`]). A paste whose text the host read
    /// before that pastes their text instead, or nothing when they have none. A paste chord the
    /// host found nothing for pastes their text, also when they were written since it looked, while
    /// the system clipboard still holds them. On the canvas the app does not wait for them: Paste
    /// takes the internal clipboard ([`Self::adopt_system_clipboard`]).
    pub(crate) fn write_formats_before_text_input(&mut self, ctx: &egui::Context) {
        if !(ctx.egui_wants_keyboard_input() || self.session.tool_wants_text()) {
            return;
        }
        // A paste chord that came as its key: the clipboard held nothing egui reads when it was pressed.
        let textless = ctx.input(|i| crate::shortcuts::textless_paste(&i.events).is_some());
        // Formats that waited when this host iteration began still own a paste event read while
        // they were pending, even if the worker wrote them during this iteration's tick.
        let waited = ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("clipboard.pending-at-tick"))).unwrap_or(false);
        ctx.data_mut(|d| d.remove::<bool>(egui::Id::unique("clipboard.pending-at-tick")));
        if !(self.clipboard_publishing.pending || waited) {
            // The formats the clipboard holds now were written after the host looked for the chord.
            if textless
                && self.services.system_clipboard.as_mut().is_some_and(|cb| cb.holds_ours())
                && let Some(text) = self.system_clipboard_text()
            {
                ctx.input_mut(|i| crate::shortcuts::give_text(&mut i.events, &text));
            }
            return;
        }
        let text = self.written_clipboard_text();
        ctx.input_mut(|i| {
            i.events.retain_mut(|e| match (e, &text) {
                (egui::Event::Paste(t), Some(text)) => {
                    t.clone_from(text);
                    true
                }
                (egui::Event::Paste(_), None) => false,
                _ => true,
            });
            if textless && let Some(text) = text {
                crate::shortcuts::give_text(&mut i.events, &text);
            }
        });
    }

    /// Paste `f`, which the host read from the system clipboard itself (a web page's paste carries
    /// pictures and files, egui's Paste event text only), as the paste chord `held` pastes:
    /// unless a field or the Type tool has the keyboard, as with the paste keys.
    pub fn paste_from_host(&mut self, ctx: &egui::Context, f: Flavour, held: egui::Modifiers) {
        if ctx.egui_wants_keyboard_input() || self.session.tool_wants_text() {
            return;
        }
        self.clipboard_in = Some(f);
        crate::menus::invoke(self, crate::shortcuts::paste_command(held), json!({}));
    }

    /// Before a paste: what another app put on the system clipboard replaces the internal
    /// clipboard (centred in the view). What we published ourselves keeps the lossless internal
    /// copy, and so does what we are still making the formats of. An error means nothing should be
    /// pasted: also when the system clipboard holds nothing Paste can take and the internal copy is
    /// older than that ([`Self::without_the_clipboard`]).
    pub(crate) fn adopt_system_clipboard(&mut self) -> Result<(), String> {
        self.adopt_system_clipboard_or_defer(false).map(drop)
    }

    /// [`Self::adopt_system_clipboard`]. With `defer`, a bitmap is not loaded here: the work that
    /// makes its flavour comes back (a bitmap the host converts to PNG is converted by it,
    /// [`SystemClipboard::read_deferred`]; text that names the picture is the flavour when the
    /// picture can't be made), and the internal clipboard is left as it is.
    pub(crate) fn adopt_system_clipboard_or_defer(&mut self, defer: bool) -> Result<Option<MakeFlavour>, String> {
        // A paste command may run before the next tick consumes an image signal: this is that
        // paste, so a queued `PasteImage` must not read the clipboard a second time.
        self.clipboard_image_request = None;
        self.clipboard_publishing.note = None;
        let pasted = self.clipboard_in.take();
        let center = self.view().map(|v| [v.center.x, v.center.y]);
        // Before the read: a copy made during it is a later one.
        let stamp = self.clipboard_stamp();
        let mut read_here = false;
        let (cmd, params) = match pasted {
            Some(f) if defer && imports_as_image(f.mime) => return Ok(Some(Box::new(move || Some(f)))),
            // A picture or file the host read from the paste.
            Some(f) if f.mime != TEXT => import_command(&f, center),
            _ if self.services.system_clipboard.is_some() => {
                if self.clipboard_publishing.pending || self.services.system_clipboard.as_mut().is_some_and(|cb| cb.holds_ours()) {
                    return Ok(None);
                }
                let read = self.read_for_paste(defer);
                let unreadable = read.is_err();
                match read.unwrap_or_default() {
                    Some(ClipboardRead::Later(make)) => return Ok(Some(make)),
                    Some(ClipboardRead::Now(f)) if defer && imports_as_image(f.mime) => return Ok(Some(Box::new(move || Some(f)))),
                    Some(ClipboardRead::Now(f)) => {
                        read_here = true;
                        import_command(&f, center)
                    }
                    None => {
                        self.clipboard_publishing.note = self.without_the_clipboard(unreadable).map_err(not_pasted)?;
                        return Ok(None);
                    }
                }
            }
            // Text only: SVG markup is art, other text is left alone.
            pasted => {
                let text =
                    pasted.map(|f| String::from_utf8_lossy(&f.data).into_owned()).or_else(|| self.services.clipboard_read.as_mut().and_then(|f| f()));
                let Some(text) = text.filter(|t| looks_like_svg(t)) else { return Ok(None) };
                if self.clipboard_published.as_deref() == Some(text.as_str()) {
                    return Ok(None);
                }
                self.clipboard_published = Some(text.clone());
                ("clipboard.importSvg", json!({ "svg": text, "center": center }))
            }
        };
        if let Err(e) = self.session.execute(cmd, &params) {
            self.clipboard_published = None;
            return Err(not_pasted(e));
        }
        if read_here {
            self.share_clipboard(stamp, true);
        }
        Ok(None)
    }

    /// What the system clipboard holds for a Paste, `None` when it is nothing Paste can take; with
    /// `defer`, as [`SystemClipboard::read_deferred`] reads it. A failure is logged here.
    fn read_for_paste(&mut self, defer: bool) -> Result<Option<ClipboardRead>, String> {
        let Some(cb) = self.services.system_clipboard.as_mut() else { return Ok(None) };
        let mut read = |mimes: &[&'static str]| {
            let held = if defer { cb.read_deferred(mimes) } else { cb.read(mimes).map(|f| f.map(ClipboardRead::Now)) };
            held.inspect_err(|e| log::warn!("the system clipboard couldn't be read for a paste: {e}"))
        };
        let f = match read(&PASTE_ORDER)? {
            Some(ClipboardRead::Now(f)) if f.mime == TEXT => f,
            other => return Ok(other),
        };
        let (blank, names) = {
            let text = String::from_utf8_lossy(&f.data);
            (text.trim().is_empty(), names_a_picture(&text))
        };
        // Blank text is what some hosts put beside a copied picture. It is not the paste.
        if blank {
            return read(&[BITMAP]);
        }
        if !names {
            return Ok(Some(ClipboardRead::Now(f)));
        }
        // Text that only names a picture (its address, or its image markup) goes with a browser's copied
        // picture: the picture, or the text when there is none or it can't be made.
        Ok(Some(match read(&[BITMAP]) {
            Ok(Some(ClipboardRead::Now(picture))) => ClipboardRead::Now(picture),
            Ok(Some(ClipboardRead::Later(make))) => ClipboardRead::Later(Box::new(move || make().or(Some(f)))),
            Ok(None) | Err(_) => ClipboardRead::Now(f),
        }))
    }

    /// What a Paste does when the system clipboard brought nothing: it holds nothing Paste can take, or it
    /// couldn't be read (`unreadable`), which says nothing of what it holds. The internal clipboard is
    /// pasted while it is the last copy known, and not once it is known to be older than what the system
    /// clipboard holds ([`Self::internal_copy_is_old`]). Two such copies are pasted all the same, and the
    /// status bar says so: art that was cut and not pasted yet, which could be lost, and any copy where the
    /// system clipboard couldn't be read and keeps no number, so that nothing tells whether it was replaced.
    pub(crate) fn without_the_clipboard(&mut self, unreadable: bool) -> Fallback {
        // Without a document, the paste says so itself.
        if self.session.clipboard.is_empty() && self.session.active().is_some() {
            return Err(if unreadable { UNREADABLE } else { NOTHING });
        }
        if !self.internal_copy_is_old() {
            return Ok(None);
        }
        let numbered = self.clipboard_stamp().is_some();
        let shared = self.clipboard_publishing.shared.as_ref();
        let cut = shared.is_some_and(|shared| shared.cut);
        // The numbers differ: something else was copied for certain.
        let replaced = numbered && shared.is_some_and(|shared| shared.stamp.is_some());
        match (unreadable, cut) {
            (true, false) if replaced => Err(UNREADABLE),
            (true, _) => Ok(Some(EARLIER_COPY)),
            (false, true) => Ok(Some(EARLIER_CUT)),
            (false, false) => Err(NOTHING),
        }
    }

    /// After command `id` ran: Copy and Cut go to the system clipboard ([`Self::publish_clipboard`]), and
    /// a Paste says in the status bar where its art came from when that may not be what the user expects.
    pub(crate) fn clipboard_command_ran(&mut self, id: &str) {
        if matches!(id, "edit.copy" | "edit.cut") {
            self.publish_clipboard(id == "edit.cut");
        } else if id.starts_with("edit.paste") {
            // The paste may have taken another clipboard than the cut's (one given before the cut).
            if let Some(shared) = self.clipboard_publishing.shared.as_mut().filter(|shared| shared.cut)
                && shared.clipboard == self.session.clipboard
            {
                shared.cut = false;
            }
            if let Some(note) = self.clipboard_publishing.note.take() {
                self.status(note);
            }
        }
    }

    /// The system clipboard's number now ([`SystemClipboard::stamp`]).
    pub(crate) fn clipboard_stamp(&mut self) -> Option<u64> {
        self.services.system_clipboard.as_mut().and_then(|cb| cb.stamp())
    }

    /// The internal clipboard is the copy of when the system clipboard had the number `stamp`;
    /// `held`: the system clipboard held it then.
    pub(crate) fn share_clipboard(&mut self, stamp: Option<u64>, held: bool) {
        self.clipboard_publishing.shared = Some(Shared { clipboard: self.session.clipboard.clone(), stamp, held, cut: false });
    }

    /// Whether the system clipboard was replaced or emptied after the copy on the internal one, so
    /// that pasting it would bring back what the user no longer has copied: a password manager
    /// clears the clipboard, files that are not art were copied. To be asked only when the system
    /// clipboard brought nothing for a Paste, which alone doesn't tell: the clipboard may not take
    /// the app's copies at all, and then the internal one is the last. Where the system keeps no
    /// number, a copy it is known to have held is old, unless it still holds it
    /// ([`SystemClipboard::holds_ours`]).
    fn internal_copy_is_old(&mut self) -> bool {
        let now = self.clipboard_stamp();
        let Some(shared) = &self.clipboard_publishing.shared else { return false };
        let replaced = match (shared.stamp, now) {
            (Some(then), Some(now)) => then != now,
            _ => shared.held,
        };
        replaced && shared.clipboard == self.session.clipboard
    }

    /// The Type tool copied text, which egui puts on the system clipboard at the end of the frame;
    /// `stamp`: the clipboard's number before that.
    pub(crate) fn type_copied(&mut self, stamp: Option<u64>) {
        self.share_clipboard(stamp, false);
        self.clipboard_publishing.type_copied_at = stamp;
    }

    /// The text a Paste into type takes when no Paste event brought it: the system clipboard's, or
    /// `own` (the Type tool's last copy) where the app can't read it, and while that copy has not
    /// reached it.
    pub(crate) fn text_for_type(&mut self, own: String) -> Option<String> {
        if self.services.system_clipboard.is_none() && self.services.clipboard_read.is_none() {
            return Some(own);
        }
        self.wait_for_formats();
        let copied_at = self.clipboard_publishing.type_copied_at;
        if copied_at.is_some() && copied_at == self.clipboard_stamp() {
            return Some(own);
        }
        self.system_clipboard_text().map(|t| t.replace("\r\n", "\n"))
    }

    /// Before a paste whose flavour was made off the UI thread ([`crate::placing::adopt_for_paste`]):
    /// `f` replaces the internal clipboard, centered on `center`, as
    /// [`Self::adopt_system_clipboard`] loads it. An error means nothing should be pasted.
    pub(crate) fn adopt_flavour(&mut self, f: &Flavour, center: Option<[f64; 2]>) -> Result<(), String> {
        let (cmd, params) = import_command(f, center);
        self.session.execute(cmd, &params).map(drop).map_err(|e| {
            self.clipboard_published = None;
            not_pasted(e)
        })
    }

    /// [`Self::adopt_flavour`] for a bitmap of type `mime` decoded off the UI thread: the image `read`
    /// replaces the internal clipboard, centered on `center`.
    pub(crate) fn adopt_image_read(&mut self, mime: &str, center: Option<[f64; 2]>, read: Result<ImageRead, String>) -> Result<(), String> {
        let params = json!({ "mime": mime, "center": center });
        read.and_then(|read| self.session.import_image_read(read, &params).map(drop).map_err(|e| e.to_string())).map_err(|e| {
            self.clipboard_published = None;
            not_pasted(e)
        })
    }

    /// The text on the system clipboard once the formats a Copy or Cut is making are written, for a
    /// paste into a text field or type.
    pub(crate) fn written_clipboard_text(&mut self) -> Option<String> {
        self.wait_for_formats();
        self.system_clipboard_text()
    }

    /// Wait until the formats a Copy or Cut is making are written. Only other copies' formats are ahead
    /// of them on the worker ([`Self::publish_clipboard`]).
    fn wait_for_formats(&mut self) {
        background::wait_until(self, |app| !app.clipboard_publishing.pending);
    }

    /// The text on the system clipboard, if any, for a paste: when it couldn't be read, the status bar
    /// says so.
    pub(crate) fn system_clipboard_text(&mut self) -> Option<String> {
        let text = self.read_clipboard_text();
        if text.is_err() {
            self.status(not_pasted(UNREADABLE));
        }
        text.ok().flatten()
    }

    /// The text on the system clipboard, if any. A failure is logged here.
    pub(crate) fn read_clipboard_text(&mut self) -> Result<Option<String>, String> {
        let Some(cb) = self.services.system_clipboard.as_mut() else {
            return Ok(self.services.clipboard_read.as_mut().and_then(|read| read()));
        };
        let held = cb.read(&[TEXT]).inspect_err(|e| log::warn!("the system clipboard's text couldn't be read: {e}"))?;
        Ok(held.map(|f| String::from_utf8_lossy(&f.data).into_owned()))
    }

    /// Does the system clipboard hold something Paste can take (with nothing copied in the app)?
    pub(crate) fn system_clipboard_pasteable(&mut self) -> bool {
        match self.services.system_clipboard.as_mut() {
            Some(cb) => cb.has(&PASTE_ORDER),
            None => self.services.clipboard_read.as_mut().and_then(|read| read()).is_some_and(|t| looks_like_svg(&t)),
        }
    }
}
