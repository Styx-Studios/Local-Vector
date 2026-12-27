//! Where MCP tool calls end up: a control-channel method call.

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

/// A running Local Vector app, reached through its loopback control port: the suite's bridge
/// ([`craft_mcp::remote::Remote`]: the token first on every connection, reconnecting, never
/// replaying a call, bounded replies). A call stops waiting when it is cancelled ([`cancel`]): the
/// app has no way to stop what it runs, so the next call goes out once the app has answered.
pub struct Remote(craft_mcp::remote::Remote);

impl Remote {
    /// Bridge calls to `app` (`craft_mcp::remote::reach_app_with_variable` connects to one).
    pub fn new(app: craft_mcp::remote::Remote) -> Self {
        Self(app)
    }

    /// A fake app at `addr`, whose channel asks for no token.
    #[cfg(test)]
    pub(crate) fn connect(addr: &str) -> std::io::Result<Self> {
        Ok(Self::new(craft_mcp::remote::Remote::connect(addr)?))
    }

    pub fn addr(&self) -> &str {
        self.0.addr()
    }
}

impl Backend for Remote {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        // Never true when the call isn't a cancellable one.
        self.0.call_cancellable(method, params, cancel::is_cancelled).map_err(|e| e.to_string())
    }

    fn has_ui(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        format!("remote {}", self.addr())
    }
}
