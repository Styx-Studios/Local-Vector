//! Why a subcommand stopped, and the exit code that says so.

/// An error for standard error. A command line the program doesn't take ends with 2, so that a script can
/// tell it from work that failed, which ends with 1.
#[derive(Debug)]
pub struct Fail {
    why: String,
    usage: bool,
}

impl Fail {
    /// The command line is wrong.
    pub fn usage(why: impl Into<String>) -> Self {
        Self { why: why.into(), usage: true }
    }

    pub fn exit_code(&self) -> u8 {
        if self.usage { 2 } else { 1 }
    }
}

impl From<String> for Fail {
    fn from(why: String) -> Self {
        Self { why, usage: false }
    }
}

impl From<&str> for Fail {
    fn from(why: &str) -> Self {
        why.to_owned().into()
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}
