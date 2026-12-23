//! Where MCP tool calls end up: a control-channel method call.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

use localvector_engine::cancel;
use serde_json::Value;

/// Something that answers control-channel methods (`engine.execute`, `document.inspect`,
/// `ui.pointer`, `ui.render`, `app.export`, …). See `localvector_ui_egui::control` for the list.
pub trait Backend {
    /// Call one method. `Ok` carries the `result`, `Err` the error message.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String>;
    /// True when a real UI is attached (`ui.*` methods like `ui.key` / `ui.inspect` work).
    fn has_ui(&self) -> bool;
    /// Short human description ("headless", "remote 127.0.0.1:7979").
    fn describe(&self) -> String;
}

/// How often a call waiting for the app looks whether it was cancelled.
const POLL: Duration = Duration::from_millis(100);

/// A running Local Vector app, reached through its loopback control port.
///
/// The connection is the suite's bridge ([`craft_mcp::remote::Remote`]: the token first on every
/// connection, reconnecting, never replaying a call, bounded replies), which waits for each reply.
/// It lives on a thread of its own, so a call can stop waiting when it is cancelled
/// ([`cancel`]): the app has no way to stop what it runs, and the next call follows once
/// the app has answered, as it would on a connection of its own (the app runs one at a time).
pub struct Remote {
    addr: String,
    calls: Sender<Call>,
}

/// One call on its way to the bridge's thread.
struct Call {
    method: String,
    params: Value,
    /// [`QUEUED`], then either [`SENT`] or [`GIVEN_UP`].
    state: Arc<AtomicU8>,
    reply: Sender<Result<Value, String>>,
}

/// The bridge hasn't come to the call: it is still busy with an earlier one.
const QUEUED: u8 = 0;
/// The bridge took the call: it went to the app, or is about to.
const SENT: u8 = 1;
/// The caller stopped waiting while the call was queued: it is never sent.
const GIVEN_UP: u8 = 2;

/// Move a call on from [`QUEUED`]; false when the other side was first.
fn leave_queue(state: &AtomicU8, to: u8) -> bool {
    state.compare_exchange(QUEUED, to, Ordering::SeqCst, Ordering::SeqCst).is_ok()
}

impl Remote {
    /// Bridge calls to `app` (`craft_mcp::remote::reach_app_with_variable` connects to one). The
    /// connection closes when this is dropped, after the call under way.
    pub fn new(mut app: craft_mcp::remote::Remote) -> std::io::Result<Self> {
        let addr = app.addr().to_string();
        let (calls, queue) = channel::<Call>();
        std::thread::Builder::new().name("control-bridge".into()).spawn(move || {
            for Call { method, params, state, reply } in queue {
                if leave_queue(&state, SENT) {
                    // The caller may have stopped waiting meanwhile: nobody is left to tell.
                    let _ = reply.send(app.call(&method, params));
                }
            }
        })?;
        Ok(Self { addr, calls })
    }

    /// A fake app at `addr`, whose channel asks for no token.
    #[cfg(test)]
    pub(crate) fn connect(addr: &str) -> std::io::Result<Self> {
        Self::new(craft_mcp::remote::Remote::connect(addr)?)
    }

    pub fn addr(&self) -> &str {
        &self.addr
    }
}

impl Backend for Remote {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let (reply, answer) = channel();
        let state = Arc::new(AtomicU8::new(QUEUED));
        let call = Call { method: method.to_string(), params, state: Arc::clone(&state), reply };
        self.calls.send(call).map_err(|_| format!("the bridge to the app at {} has ended; `{method}`: nothing was sent", self.addr))?;
        loop {
            match answer.recv_timeout(POLL) {
                Ok(result) => return result,
                // Always false when the call isn't a cancellable one.
                Err(RecvTimeoutError::Timeout) if cancel::is_cancelled() => {
                    if leave_queue(&state, GIVEN_UP) {
                        return Err(format!("the app at {}: `{method}` cancelled while it waited for an earlier call: nothing was sent", self.addr));
                    }
                    return Err(format!(
                        "the app at {}: `{method}` failed: cancelled; the app may still finish what it was asked, which can't be stopped from here; operation may have completed; inspect state before retrying",
                        self.addr
                    ));
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!(
                        "the bridge to the app at {} ended during `{method}`; operation may have completed; inspect state before retrying",
                        self.addr
                    ));
                }
            }
        }
    }

    fn has_ui(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        format!("remote {}", self.addr)
    }
}
