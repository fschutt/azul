//! The owner's side of the control plane: asking for what a record says, signing it, and getting it to the proxy.
//!
//! `azproxy site remove HOST` and `azproxy set NAME=VALUE...` make records for one proxy and sign them with the control
//! key of the owner ([`crate::keychain`]). The bundle that comes out goes one of three ways: into a file (`--out`, to
//! hand over by any means, a link included), into a proxy that runs on this computer (`--root`), or over ssh into a proxy
//! this computer installed (`--proxy`). The proxy checks every record itself ([`crate::control`]); nothing here decides
//! what is allowed.
//!
//! The counter of a record, `seq`, is the time now in seconds, or one more than the last one issued for the same counter,
//! whichever is more. The last ones are kept in `issued/<proxy>.txt` in the folder of azproxy on this computer, written
//! before the bundle leaves, so that a cut-off run never gives the same number to two records. A computer that lost the
//! file starts at the time, which is above every number it gave before.

use std::path::Path;

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azul_crypto::{sig::SigningKeys, Rng};

use crate::{
    control::Seen,
    limits::Limits,
    records::{self, Body, Record, MAX_RECORDS, MAX_SETTINGS, MAX_VALID_SECONDS},
};

/// The most days a record may be valid for: 366.
pub const MAX_VALID_DAYS: u64 = MAX_VALID_SECONDS / 86_400;

/// The settings of the words `NAME=VALUE`, checked the way the flag `--limit` is, as the numbers a record holds. A record
/// holds the settings of the proxy whole: a setting that is not in it is at its built-in value.
///
/// # Errors
///
/// A usage failure (64) for no word, too many, a word with no `=`, a name that is none or is there twice, a value that
/// is no number or is outside its range, and settings that do not agree with each other.
pub fn settings_of(words: &[&str]) -> Result<Vec<(String, u64)>, Failure> {
    if words.is_empty() {
        return Err(Failure::usage("set: give at least one NAME=VALUE. The names are in: azproxy help limits"));
    }
    if words.len() > MAX_SETTINGS {
        return Err(Failure::usage(format!("set: at most {MAX_SETTINGS} settings in one record")));
    }
    let mut limits = Limits::default();
    let mut settings: Vec<(String, u64)> = Vec::with_capacity(words.len());
    for word in words {
        let (name, value) = word.split_once('=').ok_or_else(|| Failure::usage(format!("set: {word:?}: write NAME=VALUE")))?;
        if settings.iter().any(|(seen, _)| seen == name) {
            return Err(Failure::usage(format!("set: {name} is given twice")));
        }
        limits.set(name, value).map_err(|failure| Failure::usage(format!("set: {}", failure.message.replace("--limit ", ""))))?;
        let number = limits.value_of(name).ok_or_else(|| Failure::usage(format!("set: {name} is no setting. The names are in: azproxy help limits")))?;
        settings.push((name.to_string(), number));
    }
    limits.check().map_err(|failure| Failure::usage(format!("set: {}", failure.message)))?;
    Ok(settings)
}

/// Signs `bodies` as records for the proxy with the fingerprint `proxy`, and gives the text of the bundle. The records have no end
/// of their own: a proxy takes them for its setting `record-days` after `now`.
///
/// # Errors
///
/// As [`issue_valid`].
pub fn issue(keys: &SigningKeys, proxy: &str, issued_file: &Path, bodies: Vec<Body>, now: u64, rng: &mut dyn Rng) -> Result<String, Failure> {
    issue_valid(keys, proxy, issued_file, bodies, now, None, rng)
}

/// Signs `bodies` as records for the proxy with the fingerprint `proxy`, and gives the text of the bundle. With `valid_days` each
/// record names its own end, that many days after `now` (from 1 to 366); a proxy of an older version refuses such a record as
/// malformed.
///
/// The counters in `issued_file` are written before the text is given back, and a lock next to the file (`.lock`) lets one command at a
/// time read, raise and write them.
///
/// # Errors
///
/// A usage failure (64) for no body or more than a bundle takes, a config failure (78) for a counter file that is
/// damaged, (1) when the signature role refuses, (74) for the disk. A usage failure also for `valid_days` that is not from 1 to 366.
pub fn issue_valid(keys: &SigningKeys, proxy: &str, issued_file: &Path, bodies: Vec<Body>, now: u64, valid_days: Option<u64>, rng: &mut dyn Rng) -> Result<String, Failure> {
    let until = match valid_days {
        None => None,
        Some(days) if (1..=MAX_VALID_DAYS).contains(&days) => Some(now.saturating_add(days * 86_400)),
        Some(_) => return Err(Failure::usage(format!("--valid-days is a number of days from 1 to {MAX_VALID_DAYS}"))),
    };
    if bodies.is_empty() || bodies.len() > MAX_RECORDS {
        return Err(Failure::usage(format!("a bundle holds from 1 to {MAX_RECORDS} records")));
    }
    if let Some(folder) = issued_file.parent() {
        perm::make_private_dir(folder)?;
    }
    // Two commands that sign for one proxy at the same moment (a terminal and a script) must not give one number to two records:
    // the counters are read, raised and written back by one command at a time.
    let lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(issued_file)).map_err(|error| Failure::new(exit::IO, "io", error.detail))?;
    let mut seen = Seen::load_file(issued_file)?;
    let mut entries = Vec::with_capacity(bodies.len());
    for body in bodies {
        let mut record = Record { proxy: proxy.to_string(), seq: 0, issued: now, until, body };
        let counter = record.counter();
        record.seq = now.max(seen.get(&counter).saturating_add(1));
        let entry = records::sign(keys, &record, now, rng).map_err(|refusal| Failure::new(exit::FAILED, refusal.code, refusal.text))?;
        seen.set(&counter, record.seq);
        entries.push(entry);
    }
    seen.save_file(issued_file)?;
    drop(lock);
    Ok(records::bundle_text(&entries))
}

/// The bundle `added` after the records of the bundle `existing`, which a file holds already: a link that serves the file then
/// carries what a proxy that was offline missed. When there are more records than a bundle takes (or more bytes), the oldest
/// go. Gives the text and how many records it holds.
///
/// # Errors
///
/// A refusal (2) when `existing` is no bundle, or holds a record that is not for the proxy `proxy` (a file of records is
/// for one proxy).
pub fn merge(existing: &str, added: &str, proxy: &str) -> Result<(String, usize), Failure> {
    let refuse = |code: &'static str, why: String| Failure::new(exit::REFUSED, code, why);
    let mut entries = records::parse_bundle(existing).map_err(|refusal| refuse("out-not-a-bundle", format!("the file is there and is no bundle of records ({refusal}): give another name, or move it away")))?;
    for entry in &entries {
        match Record::from_line(&entry.line) {
            Ok(record) if record.proxy == proxy => {}
            _ => return Err(refuse("out-other-proxy", "the file holds a record that is not for this proxy (a file of records is for one proxy): give another name, or move it away".to_string())),
        }
    }
    entries.extend(records::parse_bundle(added).map_err(|refusal| refuse("out-not-a-bundle", refusal.to_string()))?);
    while entries.len() > MAX_RECORDS || records::bundle_text(&entries).len() > records::MAX_BUNDLE_BYTES {
        if entries.len() <= 1 {
            return Err(refuse("out-too-big", format!("one record is over the {} bytes of a bundle", records::MAX_BUNDLE_BYTES)));
        }
        entries.remove(0);
    }
    Ok((records::bundle_text(&entries), entries.len()))
}

/// What the proxy said about a bundle that was sent to it.
#[cfg(feature = "install")]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Delivered {
    /// The lines `apply` printed on the server, one for each record, and the count.
    pub lines: Vec<String>,
    /// Whether the proxy was restarted to read new settings.
    pub restarted: bool,
}

#[cfg(feature = "install")]
pub use remote_issue::deliver;

#[cfg(feature = "install")]
pub(crate) mod remote_issue {
    use std::io::Write;

    use azdrive_cli::tools::exit::{self, Failure};
    use azul_crypto::Rng;
    use azworkspace_core::{
        ssh::{SshTransport, Target},
        stalwart_plan::{sh_quote, values},
    };

    use super::Delivered;
    use crate::{
        control::RESTART_HINT,
        home::{split_login, Home},
        random::hex_token,
        remote::{link_guard, pick, trust_host, Remote, FILE_FUNCTIONS, SCRIPT_SECONDS},
        unit::Instance,
    };

    /// The script that puts the bundle in a file of the proxy and hands it to `apply` as the user the proxy runs as. The
    /// bundle travels inside the script (so nothing is in an argument list and no file is made on this computer), after a
    /// line that is not in it. With `restart` the service is restarted when `apply` says that settings changed.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a bundle that is too big for a script, or the random source failing.
    pub fn apply_script(bundle: &str, instance: &Instance, restart: bool, rng: &mut dyn Rng) -> Result<String, Failure> {
        let service = instance.service();
        if bundle.len() > crate::records::MAX_BUNDLE_BYTES {
            return Err(Failure::usage(format!("a bundle is at most {} bytes", crate::records::MAX_BUNDLE_BYTES)));
        }
        let mut word = format!("AZPROXY_END_{}", hex_token(rng, 8)?.to_ascii_uppercase());
        while bundle.contains(&word) {
            word = format!("AZPROXY_END_{}", hex_token(rng, 8)?.to_ascii_uppercase());
        }
        let restart = if restart {
            format!("if printf '%s' \"$OUT\" | grep -qF {}; then {} restart {service}; echo 'AZ-RESTARTED=yes'; fi\n", sh_quote(RESTART_HINT), instance.systemctl())
        } else {
            String::new()
        };
        Ok(format!(
            "set -eu\n{privilege}\
             ROOT={root}\nBIN={binary}\n\
             if [ ! -x \"$BIN\" ] || [ ! -d \"$ROOT\" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi\n\
             {guard}{FILE_FUNCTIONS}\
             TMP=$(mktemp -d)\ntrap 'rm -rf \"$TMP\"' EXIT\nchmod 0700 \"$TMP\"\n\
             cat > \"$TMP/records.txt\" <<'{word}'\n{bundle}{newline}{word}\n\
             az_dir \"$ROOT/control\"\n\
             az_put 0600 \"$ROOT/control/incoming.txt\" < \"$TMP/records.txt\"\n\
             RC=0\n\
             OUT=$($AS \"$BIN\" apply \"$ROOT/control/incoming.txt\" --root \"$ROOT\" </dev/null 2>&1) || RC=$?\n\
             az_rm \"$ROOT/control/incoming.txt\"\n\
             echo \"AZ-RC=$RC\"\n\
             printf '%s\\n' \"$OUT\" | while IFS= read -r LINE; do echo \"AZ-LINE=$LINE\"; done\n\
             {restart}\
             echo 'AZ-STATE=changed'\n",
            root = instance.root_word(),
            newline = if bundle.ends_with('\n') { "" } else { "\n" },
            privilege = instance.privilege(),
            binary = instance.binary(),
            guard = link_guard("\"$ROOT\" \"$ROOT/control\""),
        ))
    }

    /// Sends `bundle` to the proxy `name` of this computer and says what the proxy did with each record.
    ///
    /// # Errors
    ///
    /// A failure for an unknown proxy (2), a connection that does not work, a host key that is not the one that was
    /// confirmed (77), a proxy that is not installed, and (2) a bundle in which the proxy refused a record, with the
    /// proxy's sentence for each.
    #[allow(clippy::too_many_arguments)]
    pub fn deliver(ssh: &dyn SshTransport, home: &Home, name: &str, bundle: &str, restart: bool, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Delivered, Failure> {
        let record = home.record(name)?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        let say = |err: &mut dyn Write, line: String| {
            let _ = writeln!(err, "{line}");
        };
        say(err, format!("[1/2] checking the host key of {host}"));
        let mut never = |_: &azworkspace_core::ssh::HostKey| false;
        trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
        let script = apply_script(bundle, &record.server()?, restart, rng)?;
        say(err, format!("[2/2] the proxy {name} checks the records and applies them"));
        let output = remote.run_ok(&script, SCRIPT_SECONDS, "records")?;
        let code = pick(&output, "AZ-RC").and_then(|text| text.parse::<i32>().ok()).unwrap_or(1);
        let lines: Vec<String> = values(&output.stdout, "AZ-LINE", 400).into_iter().map(str::to_string).collect();
        for line in &lines {
            let _ = writeln!(out, "{name}: {line}");
        }
        let restarted = pick(&output, "AZ-RESTARTED").as_deref() == Some("yes");
        if restarted {
            let _ = writeln!(out, "{name}: the proxy was restarted and reads the new settings");
        }
        match code {
            // The proxy applies a record again with exit 0 (a bundle that is made again holds old records), but a record that this very
            // command signed and the proxy took for one it had applied did not change anything: the change did not happen.
            0 if lines.iter().any(|line| line.contains("(record-replayed)")) => Err(Failure::new(exit::REFUSED, "record-replayed", format!("the proxy {name} had applied a record with this number or a higher one already, so the change did not happen (the lines above name the record): run the command again"))),
            0 => Ok(Delivered { lines, restarted }),
            2 => Err(refusal_of(&lines)),
            other => Err(Failure::new(exit::FAILED, crate::outcome::HALF_APPLIED, format!("the proxy could not apply the records (status {other}): {}", lines.last().map_or("", String::as_str)))),
        }
    }

    /// Why a server took a bundle with status 2: the code and the sentence of each record that it refused, from the lines
    /// `refused: SENTENCE (CODE)`. A record of the bundle that passed its checks was applied.
    fn refusal_of(lines: &[String]) -> Failure {
        let refused = |line: &String| {
            let (sentence, code) = line.strip_prefix("refused: ")?.strip_suffix(')')?.rsplit_once(" (")?;
            code.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-').then(|| (code.to_string(), sentence.to_string()))
        };
        let refusals: Vec<(String, String)> = lines.iter().filter_map(refused).collect();
        match refusals.first() {
            Some((code, _)) => Failure::new(exit::REFUSED, code, refusals.iter().map(|(_, sentence)| sentence.as_str()).collect::<Vec<_>>().join("; ")),
            None if lines.is_empty() => Failure::new(exit::REFUSED, "refused", "it said no and gave no reason"),
            None => Failure::new(exit::REFUSED, "refused", lines.join("; ")),
        }
    }
}

#[cfg(test)]
#[path = "issue_test.rs"]
mod tests;
