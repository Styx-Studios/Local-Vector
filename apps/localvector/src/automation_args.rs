//! Parse the control port and automation roots before starting any desktop services. A malformed
//! flag must not silently remove a root and leave the control channel unconfined, or leave the app
//! running without the control channel that was asked for.

use std::ffi::OsString;
use std::path::PathBuf;

use craft_mcp::control_auth::{TOKEN_FILE_FLAG, TOKEN_FLAG, Token, option_name, take_token_flag};

/// The arguments, split at the first `--`: what follows it is files, whatever their names.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CommandLine {
    /// Options, their values and files.
    pub args: Vec<String>,
    /// The files after `--`.
    pub files: Vec<String>,
    /// An argument was not Unicode, and is here with replacement characters: a name the file system took
    /// and this app's text can't hold. It names no file to hand to another launch; opening it says so.
    pub renamed: bool,
}

impl CommandLine {
    /// The program's arguments, without its name. Never panics, as `std::env::args` does with a name that
    /// is not Unicode, which "Open with" may pass.
    pub fn new(args: impl IntoIterator<Item = OsString>) -> Self {
        let mut renamed = false;
        let mut args = args.into_iter().map(|a| {
            a.into_string().unwrap_or_else(|a| {
                renamed = true;
                a.to_string_lossy().into_owned()
            })
        });
        let options = args.by_ref().take_while(|a| a != "--").collect();
        let files = args.collect();
        Self { args: options, files, renamed }
    }
}

pub struct AutomationArgs {
    pub read_roots: Vec<PathBuf>,
    pub write_roots: Vec<PathBuf>,
    read_given: bool,
    write_given: bool,
}

impl AutomationArgs {
    /// The roots the environment gives (`LOCALVECTOR_AUTOMATION_READ_ROOT` / `_WRITE_ROOT`), until
    /// the command line gives its own.
    pub fn new(read_root: Option<PathBuf>, write_root: Option<PathBuf>) -> Self {
        Self { read_roots: read_root.into_iter().collect(), write_roots: write_root.into_iter().collect(), read_given: false, write_given: false }
    }

    /// Returns whether this argument is a root flag. Each flag may be given more than once (#3546),
    /// in either spelling: the first replaces the environment's root of its kind, the others add
    /// folders.
    pub fn consume(&mut self, arg: &str, args: &mut impl Iterator<Item = String>) -> Result<bool, String> {
        let (flag, inline) = arg.split_once('=').map_or((arg, None), |(flag, value)| (flag, Some(value)));
        let (roots, given) = match flag {
            "--automation-read-root" => (&mut self.read_roots, &mut self.read_given),
            "--automation-write-root" => (&mut self.write_roots, &mut self.write_given),
            _ => return Ok(false),
        };
        let value = match inline {
            Some(value) => value.to_owned(),
            None => {
                let value = args.next().ok_or_else(|| format!("{flag} needs a folder"))?;
                if value.starts_with('-') {
                    return Err(format!("{flag} needs a folder; use {flag}=<dir> for a folder starting with '-'"));
                }
                value
            }
        };
        if value.is_empty() {
            return Err(format!("{flag} needs a non-empty folder"));
        }
        if !std::mem::replace(given, true) {
            roots.clear();
        }
        roots.push(value.into());
        Ok(true)
    }
}

/// `--control <port>` or `--control=<port>`, given at most once.
#[derive(Default)]
pub struct ControlArg {
    pub port: Option<u16>,
}

impl ControlArg {
    /// Returns whether this argument is `--control`. The next argument is its port whatever it
    /// is, so `--control --automation-read-root` reports the flag rather than reading it as a root.
    pub fn consume(&mut self, arg: &str, args: &mut impl Iterator<Item = String>) -> Result<bool, String> {
        let value = match arg.strip_prefix("--control") {
            Some("") => args.next(),
            Some(rest) => match rest.strip_prefix('=') {
                Some(value) => Some(value.to_owned()),
                None => return Ok(false),
            },
            None => return Ok(false),
        };
        if self.port.is_some() {
            return Err("--control given twice".into());
        }
        self.port = Some(port("--control", value.as_deref())?);
        Ok(true)
    }
}

/// `LOCALVECTOR_CONTROL_PORT`, for when `--control` isn't given: unset or empty is no control
/// channel, anything else must be a port.
pub fn env_control_port(value: Option<OsString>) -> Result<Option<u16>, String> {
    match value {
        Some(v) if !v.is_empty() => port("LOCALVECTOR_CONTROL_PORT", Some(&v.to_string_lossy())).map(Some),
        _ => Ok(None),
    }
}

/// `--control-token`, taken out of `args`, and the other arguments. When it is wrong (no value, too
/// short, given twice) the arguments come back whole, so that `--help` and `--version` among them
/// still win; [`control_channel`] then reports it, never repeating the value.
pub fn split_token(args: Vec<String>) -> (Result<Option<Token>, String>, Vec<String>) {
    match take_token_flag(args.clone()) {
        Ok((token, rest)) => (Ok(token), rest),
        Err(e) => (Err(e), args),
    }
}

/// Whether a program started the app, or somebody at a terminal, who reads standard error: `args`, the whole
/// command line, have `--control` or `--control-token`, whatever comes with them, or the run is one without
/// preferences (`LOCALVECTOR_NO_PREFS`).
pub fn started_by_a_program(args: &[String], no_prefs: bool) -> bool {
    no_prefs || args.iter().any(|a| matches!(option_name(a), "--control" | TOKEN_FLAG))
}

/// The name of `arg` when it is an option (`--…`) nobody took, rather than a file to open: one that
/// exists under that name is a file. It stops the app ([`unknown_option_error`]): a mistyped
/// `--automation-read-root` would leave the control channel unconfined.
pub fn unknown_option(arg: &str) -> Option<&str> {
    (arg.starts_with("--") && !std::path::Path::new(arg).exists()).then(|| option_name(arg))
}

/// Why the app doesn't start with the option `name` ([`unknown_option`]).
pub fn unknown_option_error(name: &str) -> String {
    if name == TOKEN_FILE_FLAG {
        format!("{name} is an option of `localvector-cli mcp`: the app takes --control-token or LOCALVECTOR_CONTROL_TOKEN")
    } else {
        format!("unknown option `{name}`")
    }
}

/// The control channel to open, if any: its port (`--control`'s, else `LOCALVECTOR_CONTROL_PORT`'s, in
/// `env`) and the token chosen for it. A token without a port is an error, not ignored.
pub fn control_channel(
    port: Option<u16>,
    env: Option<OsString>,
    token: Result<Option<Token>, String>,
) -> Result<Option<(u16, Option<Token>)>, String> {
    let token = token?;
    let port = match port {
        Some(port) => Some(port),
        None => env_control_port(env)?,
    };
    match port {
        Some(port) => Ok(Some((port, token))),
        None if token.is_some() => Err("--control-token is the control channel's token: start the app with --control <port>".into()),
        None => Ok(None),
    }
}

/// A port from 1 to 65535 (the server would listen on 0's random port without saying which). The
/// error doesn't repeat `value`, which may be a token in the wrong place.
fn port(name: &str, value: Option<&str>) -> Result<u16, String> {
    value.and_then(|v| v.parse().ok()).filter(|&p| p != 0).ok_or_else(|| format!("{name} needs a port number from 1 to 65535"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_override_environment_and_add_up() {
        let mut roots = AutomationArgs::new(Some("environment".into()), Some("environment out".into()));
        let mut args = ["a folder".to_owned(), "drawing.svg".to_owned()].into_iter();
        assert!(roots.consume("--automation-read-root", &mut args).unwrap());
        assert!(roots.consume("--automation-write-root=out", &mut args).unwrap());
        assert!(!roots.consume("--in-window-menus", &mut args).unwrap());
        assert_eq!(roots.read_roots, [PathBuf::from("a folder")]);
        assert_eq!(roots.write_roots, [PathBuf::from("out")]);
        assert_eq!(args.next().as_deref(), Some("drawing.svg"));
        // #3546: a flag given again adds a folder, in either spelling.
        assert!(roots.consume("--automation-read-root=other", &mut args).unwrap());
        assert!(roots.consume("--automation-write-root", &mut ["out2".to_owned()].into_iter()).unwrap());
        assert_eq!(roots.read_roots, [PathBuf::from("a folder"), PathBuf::from("other")]);
        assert_eq!(roots.write_roots, [PathBuf::from("out"), PathBuf::from("out2")]);
        // A kind the command line leaves alone keeps the environment's root.
        let mut roots = AutomationArgs::new(Some("environment".into()), Some("environment out".into()));
        assert!(roots.consume("--automation-read-root=a", &mut std::iter::empty()).unwrap());
        assert_eq!(roots.write_roots, [PathBuf::from("environment out")]);
    }

    #[test]
    fn invalid_operands_preserve_environment_roots() {
        for flag in ["--automation-read-root", "--automation-write-root"] {
            for operand in [None, Some(""), Some("--version"), Some("--control"), Some("-folder")] {
                let mut roots = AutomationArgs::new(Some("read".into()), Some("write".into()));
                let mut args = operand.map(str::to_owned).into_iter();
                assert!(roots.consume(flag, &mut args).is_err(), "{flag} {operand:?}");
                assert_eq!(roots.read_roots, [PathBuf::from("read")]);
                assert_eq!(roots.write_roots, [PathBuf::from("write")]);
            }
            let mut roots = AutomationArgs::new(None, None);
            assert!(roots.consume(&format!("{flag}="), &mut std::iter::empty()).is_err());
            // A bad second folder is an error too, and keeps the first.
            assert!(roots.consume(&format!("{flag}=first"), &mut std::iter::empty()).unwrap());
            assert!(roots.consume(flag, &mut std::iter::empty()).is_err());
            assert_eq!([roots.read_roots.len(), roots.write_roots.len()].iter().sum::<usize>(), 1);
        }
    }

    #[test]
    fn explicit_dash_folder_and_relative_dash_folder_are_valid() {
        let mut roots = AutomationArgs::new(None, None);
        assert!(roots.consume("--automation-read-root=-folder", &mut std::iter::empty()).unwrap());
        assert!(roots.consume("--automation-write-root", &mut ["./-folder".to_owned()].into_iter()).unwrap());
        assert_eq!(roots.read_roots, [PathBuf::from("-folder")]);
        assert_eq!(roots.write_roots, [PathBuf::from("./-folder")]);
    }

    fn control(args: &[&str]) -> Result<Option<u16>, String> {
        let mut control = ControlArg::default();
        let mut args = args.iter().map(|a| a.to_string());
        while let Some(a) = args.next() {
            assert!(control.consume(&a, &mut args)?, "{a}");
        }
        Ok(control.port)
    }

    /// The error never repeats what stood in the port's place: it may be a token.
    #[test]
    fn control_needs_a_port_from_1_to_65535() {
        let need = "--control needs a port number from 1 to 65535";
        assert_eq!(control(&["--control"]), Err(need.into()));
        assert_eq!(control(&["--control", "--automation-read-root"]), Err(need.into()));
        for bad in ["abc", "0", "70000", "-1", ""] {
            assert_eq!(control(&["--control", bad]), Err(need.into()));
            assert_eq!(control(&[&format!("--control={bad}")]), Err(need.into()));
        }
        assert_eq!(control(&["--control", "7979"]), Ok(Some(7979)));
        assert_eq!(control(&["--control=65535"]), Ok(Some(65535)));
        assert_eq!(control(&["--control", "7979", "--control=7980"]), Err("--control given twice".into()));
    }

    /// A wrong port, and a token without a port or a value, are a program's too.
    #[test]
    fn what_says_that_a_program_started_the_app() {
        let token = format!("{TOKEN_FLAG}={CHOSEN}");
        for args in [
            &["--control", "7979"][..],
            &["a.svg", "--control=7979"],
            &["--control"],
            &["--control=no"],
            &["--what", "--control", "0"],
            &[TOKEN_FLAG, CHOSEN],
            &["a.svg", &token],
            &[TOKEN_FLAG],
        ] {
            assert!(started_by_a_program(&strings(args), false), "{args:?}");
        }
        for args in [&["a.svg"][..], &[], &["--controls"], &[TOKEN_FILE_FLAG, "a file"], &["--what"]] {
            assert!(!started_by_a_program(&strings(args), false), "{args:?}");
            assert!(started_by_a_program(&strings(args), true), "{args:?} without preferences");
        }
    }

    #[test]
    fn other_arguments_are_not_control() {
        let mut control = ControlArg::default();
        let mut args = ["7979".to_owned()].into_iter();
        for other in ["--controls", "--control-port", "drawing.svg", "--in-window-menus"] {
            assert!(!control.consume(other, &mut args).unwrap(), "{other}");
        }
        assert_eq!(args.next().as_deref(), Some("7979"));
        assert_eq!(control.port, None);
    }

    #[test]
    fn control_port_variable_is_a_port_or_unset() {
        assert_eq!(env_control_port(None), Ok(None));
        assert_eq!(env_control_port(Some("".into())), Ok(None));
        assert_eq!(env_control_port(Some("7979".into())), Ok(Some(7979)));
        let need = "LOCALVECTOR_CONTROL_PORT needs a port number from 1 to 65535";
        assert_eq!(env_control_port(Some("abc".into())), Err(need.into()));
        assert_eq!(env_control_port(Some("0".into())), Err(need.into()));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            assert_eq!(env_control_port(Some(OsString::from_vec(vec![0x39, 0xff]))), Err(need.into()));
        }
    }

    #[test]
    fn what_follows_two_dashes_is_files() {
        let line = |args: &[&str]| CommandLine::new(args.iter().map(OsString::from));
        let split = line(&["--new-instance", "a.svg", "--", "--help", "--", "b.svg"]);
        assert_eq!(split.args, ["--new-instance", "a.svg"]);
        assert_eq!(split.files, ["--help", "--", "b.svg"]);
        assert!(!split.renamed);
        assert_eq!(line(&["a.svg"]).args, ["a.svg"]);
        // An option before it has no value: its own error, not a folder named `--`.
        let split = line(&["--automation-read-root", "--", "a.svg"]);
        let mut args = split.args.into_iter();
        let flag = args.next().unwrap();
        assert!(AutomationArgs::new(None, None).consume(&flag, &mut args).unwrap_err().contains("needs a folder"));
    }

    /// "Open with" hands over whatever name the file system took.
    #[test]
    fn a_name_that_is_not_unicode_is_kept_and_marked() {
        #[cfg(windows)]
        let name = {
            use std::os::windows::ffi::OsStringExt as _;
            OsString::from_wide(&[0x61, 0xD800, 0x2E, 0x73])
        };
        #[cfg(not(windows))]
        let name = {
            use std::os::unix::ffi::OsStringExt as _;
            OsString::from_vec(vec![0x61, 0xFF, 0x2E, 0x73])
        };
        for args in [vec![name.clone()], vec!["--".into(), name]] {
            let line = CommandLine::new(args);
            assert!(line.renamed, "{line:?}");
            assert_eq!(line.args.len() + line.files.len(), 1);
            assert!(line.args.iter().chain(&line.files).all(|f| f.starts_with('a') && f.contains('\u{FFFD}')), "{line:?}");
        }
    }

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_owned()).collect()
    }

    const CHOSEN: &str = "a-token-the-user-chose-0123456789";

    #[test]
    fn the_token_leaves_the_arguments_and_needs_a_port() {
        let (token, rest) = split_token(strings(&["--control", "7979", "--control-token", CHOSEN, "drawing.svg"]));
        assert_eq!(rest, ["--control", "7979", "drawing.svg"], "the token is never taken for a file");
        let channel = control_channel(Some(7979), None, token).unwrap();
        assert_eq!(channel, Some((7979, Some(Token::parse(CHOSEN).unwrap()))));
        // The port may come from the environment; `--control` wins over it.
        let (token, _) = split_token(strings(&[&format!("--control-token={CHOSEN}")]));
        assert_eq!(control_channel(None, Some("7980".into()), token.clone()).unwrap().map(|(port, _)| port), Some(7980));
        assert_eq!(control_channel(Some(7979), Some("abc".into()), token.clone()).unwrap().map(|(port, _)| port), Some(7979));
        let e = control_channel(None, None, token).unwrap_err();
        assert!(e.contains("--control <port>") && !e.contains(CHOSEN), "{e}");
        assert_eq!(control_channel(None, None, Ok(None)), Ok(None));
    }

    #[test]
    fn an_unknown_option_is_named_without_its_value() {
        assert_eq!(unknown_option(&format!("--control-tokn={CHOSEN}")), Some("--control-tokn"));
        assert_eq!(unknown_option("--what"), Some("--what"));
        for file in ["drawing.svg", "-drawing=1.svg", "a=b.svg"] {
            assert_eq!(unknown_option(file), None);
        }
        assert!(!control(&["--control", &format!("--control-token={CHOSEN}")]).unwrap_err().contains(CHOSEN));
    }

    #[test]
    fn a_wrong_token_is_reported_after_the_other_arguments_are_read() {
        for bad in [&["--control-token", "short", "--help"][..], &["--control-token", "--help"], &["--help", "--control-token"]] {
            let (token, rest) = split_token(strings(bad));
            assert!(rest.iter().any(|a| a == "--help"), "{rest:?}");
            let e = control_channel(Some(7979), None, token).unwrap_err();
            assert!(e.contains("--control-token") && !e.contains("short"), "{e}");
        }
    }
}
