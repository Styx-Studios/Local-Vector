//! Where `localvector-cli mcp` sends its calls: a headless session, or a running app through its
//! authenticated control channel. The decision without `--connect` is the suite's
//! (`craft_mcp::remote::reach_app_with_variable`): only the token file that Local Vector wrote for the
//! default port is used, and without one nothing is dialed.

use std::path::Path;
use std::sync::Arc;

use craft_mcp::automation::RootFlags;
use craft_mcp::control_auth::{ChannelName, ClientTokenFlags, ConnectError};
use craft_mcp::remote::{Remote, Target, normalize_addr};
use localvector_engine::file_access::AutomationRoots;

use crate::Fail;

/// The control channel's name in the suite's scheme, the same as the desktop app's: it names the
/// token folder (`.localvector`, `localvector`) and the variable (`LOCALVECTOR_CONTROL_TOKEN`).
const CHANNEL: &str = "localvector";

/// [`CHANNEL`] as the suite's [`ChannelName`].
pub fn channel_name() -> Result<ChannelName, String> {
    ChannelName::new(CHANNEL)
}

/// Where the calls go.
#[derive(Debug)]
pub enum Chosen {
    /// A running app, connected and authenticated.
    App(Remote),
    /// A headless session; `why` when it was not asked for.
    Headless { why: Option<String> },
    /// A headless session confined to the automation roots.
    Confined(Arc<AutomationRoots>),
}

/// Decide from `mcp`'s arguments, the app reached through `reach` (the suite's
/// `reach_app_with_variable`; tests make the same decision over a temporary folder and a free port).
pub fn choose(
    args: &[String],
    reach: impl FnOnce(&ChannelName, Option<&str>, ClientTokenFlags) -> Result<Target, ConnectError>,
) -> Result<Chosen, Fail> {
    let (tokens, args) = ClientTokenFlags::take(args.to_vec()).map_err(Fail::usage)?;
    // The automation roots are the suite's (`craft_mcp::automation`), so one MCP client
    // configuration reads the same flags in every Craft app.
    let (root_flags, rest) = RootFlags::take(&args).map_err(Fail::usage)?;
    let address = |given: &str| normalize_addr(given).map_err(Fail::usage);
    let mut connect: Option<String> = None;
    let mut headless = false;
    let mut it = rest.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            // A bare port means loopback (`--connect 7979`); a host that isn't loopback is refused.
            "--connect" => connect = Some(address(&it.next().ok_or_else(|| Fail::usage("--connect needs an address"))?)?),
            other if other.starts_with("--connect=") => connect = Some(address(other.trim_start_matches("--connect="))?),
            "--headless" => headless = true,
            other => return Err(crate::unknown_option("mcp", other)),
        }
    }
    if headless && connect.is_some() {
        return Err(Fail::usage("use either --connect or --headless"));
    }
    let read: Vec<&Path> = root_flags.read.iter().map(Path::new).collect();
    let write: Vec<&Path> = root_flags.write.iter().map(Path::new).collect();
    let roots = AutomationRoots::new(&read, &write)?;
    if roots.is_some() && connect.is_some() {
        return Err(Fail::usage(
            "--automation-read-root and --automation-write-root confine the headless server; a running app enforces its own roots: start it with `localvector --control <port> --automation-read-root <dir> --automation-write-root <dir>`",
        ));
    }
    if headless || roots.is_some() {
        tokens.refuse_if_chosen("a headless session has no control channel").map_err(Fail::usage)?;
        return Ok(roots.map_or(Chosen::Headless { why: None }, Chosen::Confined));
    }
    // A chosen token goes only to the port given with it: `reach` refuses it without one.
    let misplaced = connect.is_none() && tokens.chosen();
    match reach(&channel_name()?, connect.as_deref(), tokens) {
        Ok(Target::App(app)) => Ok(Chosen::App(app)),
        Ok(Target::Headless { why }) => Ok(Chosen::Headless { why: Some(why) }),
        Err(e) => {
            let hint = if e.nobody_listening() { " (start the app with `localvector --control <port>`)" } else { "" };
            // Without `--connect`, the error names the address and the ways out itself.
            let why = connect.map_or_else(|| e.to_string(), |addr| format!("cannot connect to {addr}: {e}{hint}"));
            Err(if misplaced { Fail::usage(why) } else { why.into() })
        }
    }
}

#[cfg(test)]
#[path = "mcp_target_tests.rs"]
mod tests;
