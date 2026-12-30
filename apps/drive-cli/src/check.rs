//! `azdrive sync check`: looks at the link (and, with `--online`, whether the storage lets this server in)
//! and says whether the server is as the Workspace app wants it. The output is `KEY=value` lines
//! that end with `AZ-STATE=unchanged|needed|drift`.

use std::path::Path;

use crate::mail::{
    link::MailLink,
    storage::Opener,
    up::{read_link, Paths},
};

/// What the check found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Unchanged,
    /// The link is not there yet.
    Needed,
    /// A file is there and wrong, or the storage does not answer.
    Drift,
}

/// The result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    pub state: CheckState,
    pub info: Vec<String>,
    pub missing: Vec<String>,
    pub drift: Vec<String>,
}

impl CheckReport {
    /// The text on stdout.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = String::new();
        for line in &self.info {
            out.push_str(line);
            out.push('\n');
        }
        for code in &self.missing {
            out.push_str(&format!("AZ-MISSING={code}\n"));
        }
        match self.state {
            CheckState::Unchanged => out.push_str("AZ-STATE=unchanged\n"),
            CheckState::Needed => out.push_str("AZ-STATE=needed\n"),
            CheckState::Drift => {
                out.push_str("AZ-STATE=drift\n");
                for code in &self.drift {
                    out.push_str(&format!("AZ-DRIFT={code}\n"));
                }
            }
        }
        out
    }

    /// The exit code: 0 for `unchanged`, 2 otherwise.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        if self.state == CheckState::Unchanged {
            0
        } else {
            2
        }
    }
}

/// Looks at the link, and at the storage when `online` holds an opener. With `key` the storage is asked with the key of that file and not
/// with the one that the link names: a new key is tried before it takes the place of the old one.
#[must_use]
pub fn check(paths: &Paths, key: Option<&Path>, online: Option<&dyn Opener>) -> CheckReport {
    let mut info = Vec::new();
    let mut missing = Vec::new();
    let mut drift = Vec::new();
    match read_link(&paths.link) {
        Err(code) if code == "link-missing" => missing.push(code),
        Err(code) => drift.push(code),
        Ok(link) => {
            info.push(format!("STORAGE={}", link.cluster));
            info.push(format!("SPACE={}", link.space));
            if let Some(opener) = online {
                let link = MailLink { key: key.map_or(link.key, Path::to_path_buf), ..link };
                match opener.open(&link, &paths.state).and_then(|storage| storage.greet()) {
                    Ok(()) => info.push("SIGNED_IN=yes".to_string()),
                    Err(failure) => drift.push(failure.code.to_string()),
                }
            }
        }
    }
    let state = if !drift.is_empty() {
        CheckState::Drift
    } else if !missing.is_empty() {
        CheckState::Needed
    } else {
        CheckState::Unchanged
    };
    CheckReport {
        state,
        info,
        missing,
        drift,
    }
}
