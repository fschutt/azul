//! `git-credential-azlin`: git's credential helper for the accounts of the Azlin apps.
//!
//! ```text
//! git config --global credential.https://github.com.helper azlin
//! git config --global credential.https://github.com.useHttpPath true
//! ```
//!
//! git runs `git-credential-azlin get|store|erase` and talks on stdin and stdout; the logic is
//! `azul_forge::credential` (tested there). This file only reads the standard input, opens the
//! account index and the shared keyring, and prints the answer. A secret goes to stdout and
//! nowhere else; stderr gets one fixed sentence when the helper cannot answer, and the exit code
//! stays 0 so the next helper or git's prompt takes over.
//!
//! The keyring is the OS keyring through libazul (the `os-keyring` feature), asked quietly: a
//! background helper never raises a prompt of its own. Without a keyring the helper answers
//! nothing; it never keeps a token in a file.

use std::io::{Read, Write};
use std::path::PathBuf;

use azul_forge::accounts::{GrantStore, IndexFile};
use azul_forge::credential::{parse_request, Action, Helper, Silence, MAX_BYTES};
use azul_storage_azul::azul_keyring::AppKeyrings;

fn main() {
    let action = std::env::args().nth(1).as_deref().and_then(Action::from_arg);
    let Some(action) = action else {
        // `capability` and other words of newer git versions: nothing to say.
        return;
    };
    // Reads at most one byte more than the cap, so an endless input is refused, not buffered.
    let mut input = String::new();
    let limit = u64::try_from(MAX_BYTES).unwrap_or(u64::MAX).saturating_add(1);
    if std::io::stdin().take(limit).read_to_string(&mut input).is_err() {
        say(&Silence::BadRequest);
        return;
    }
    let Ok(request) = parse_request(&input) else {
        say(&Silence::BadRequest);
        return;
    };
    let Some(path) = index_path() else {
        say(&Silence::NoAccount);
        return;
    };
    let index = IndexFile::at(path);
    // git runs this helper for one credential request the person made (a fetch, a push): the gate is open
    // from the start, and the keyring never shows a prompt.
    let grants = GrantStore::new(AppKeyrings::opened_for("a git credential request").background());
    let helper = Helper {
        index: &index,
        grants: &grants,
        // The OAuth refresh needs a client id; the helper renews nothing by itself yet.
        refresher: None,
    };
    match action {
        Action::Get => {
            let reply = helper.get(&request, now_ms());
            let text = reply.render();
            if text.is_empty() {
                if let azul_forge::credential::Reply::Silent(why) = &reply {
                    say(why);
                }
            } else {
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(text.as_bytes());
                let _ = out.flush();
            }
        }
        // The accounts are the source of truth; what git stores is not kept.
        Action::Store => {}
        Action::Erase => helper.erase(&request),
    }
}

/// One fixed sentence on stderr.
fn say(why: &Silence) {
    eprintln!("{}", why.sentence());
}

/// UTC milliseconds now.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Where the account index is: beside the shared config (`$AZLIN_CONFIG`'s folder, else
/// `~/.azlin`), in `forge/accounts.json`. `None` when the shared config is switched off.
fn index_path() -> Option<PathBuf> {
    let var = std::env::var("AZLIN_CONFIG").ok();
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    azul_forge::accounts::index_path(var.as_deref(), home.as_deref())
}
