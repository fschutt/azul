//! `azproxy accept FILE` and the copy that `azproxy deploy` makes to a server: put one file in front of a proxy by hand,
//! without a link.
//!
//! `accept` is the part that runs on the server, as the user the proxy runs as, for one site (`--site HOST`, or the only
//! site the proxy has; a host that is new makes a new site). It takes a file through the same
//! checks as a file that came from a link (`adopt.rs`): the signature, the pinned publisher, the digests, the kind, the
//! same site, a version that is not older than the live one (`refuse-older`). If all of that
//! holds, the version is decoded, `state/current` names it, and the running proxy switches within a second. A file
//! that does not hold is refused with the sentence that says why, and the live version keeps answering. With `--staged`
//! the site is set to the mode staged first, so the file is kept and nobody sees it until a rollout names it.
//!
//! The copy is the part on the owner's computer: it copies the file over ssh into a private folder, hands it to
//! `accept` as the user the proxy runs as, and prints what `accept` said. The same checks are made by the same code;
//! nothing in this file decides what is allowed. The file that `accept` reads is named after the private folder, so two
//! copies to one site at the same time read two files.
//!
//! A file that is put in place by hand does not change what the follower of a link has seen: its next look at the link is
//! as before. If the proxy follows a link too, the next look at the link sees a file that is older than the one that was put
//! there, and refuses it by `refuse-older`.

use std::{io::Write, path::Path};

use azdrive_cli::tools::exit::{self, Failure};

use crate::{
    adopt::{staged_words, Adopter, Already, Outcome},
    app_database::Holds,
    limits::Limits,
    site::Live,
    status::{Seen, State, Status},
    store::Store,
};

/// What `accept` decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Accepted {
    /// A new version is live: its number and the files in it.
    Live { version: u64, files: usize },
    /// The file is kept and is not live: the site is in the mode staged, or `holds` says what is missing.
    Staged { version: u64, files: usize, holds: Holds },
    /// The file is the live version again.
    Same { version: u64 },
}

/// How a file is put on a site.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Put {
    /// As the mode of the site says: on a new site it goes live.
    #[default]
    AsSet,
    /// The site is set to the mode staged first.
    Staged,
    /// The site lives somewhere already, or only its author looks at it ([`Already::Lives`]).
    Known,
}

/// Takes the file at `file` into the proxy of `store`.
///
/// # Errors
///
/// A failure (2) with the sentence that says why the file is refused, a config failure (78) for a key or a place
/// file that is damaged, and (74) for a disk that fails.
pub fn accept(store: &Store, limits: &Limits, now: u64, file: &Path, put: Put) -> Result<Accepted, Failure> {
    store.ensure()?;
    // A proxy that follows nothing has no place file; the publisher is then pinned by its first version.
    let publisher = match store.place() {
        Ok(place) => place.publisher,
        Err(failure) if failure.code == "not-connected" => None,
        Err(failure) => return Err(failure),
    };
    take_in(store, limits, now, file, publisher, put)
}

/// [`accept`] for a file that a peer sent ([`crate::peers::takes`]), which may take minutes. `publisher` is the one the site was pinned to when the
/// file was asked for. When the site was taken away meanwhile, or made again for somebody else, the file is refused and no folder is made:
/// a site with no pin takes the publisher of the first file it sees, and that would be whoever the peer lets speak. That the peer has the version live
/// does not say how its app keeps the database: only the release of the owner does ([`crate::released::Database`]).
///
/// # Errors
///
/// `site-gone` (2) for that case; otherwise as [`accept`].
pub fn accept_from_peer(store: &Store, limits: &Limits, now: u64, file: &Path, publisher: [u8; 32]) -> Result<Accepted, Failure> {
    if !store.root().is_dir() || crate::status::load_publisher(store)? != Some(publisher) {
        return Err(Failure::new(exit::REFUSED, "site-gone", "the site was taken away, or made again, while the file was on its way"));
    }
    take_in(store, limits, now, file, Some(publisher), Put::AsSet)
}

/// The number and the root of the version in a signed file; `None` for one that does not open.
pub(crate) fn version_in(file: &Path, limits: &Limits) -> Option<(u64, [u8; 32])> {
    let source = azlin_sdt::FileSource::open(file).ok()?;
    let options = azlin_sdt::sdtfile::OpenOptions { limits: limits.sdt.clone(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: None };
    azlin_sdt::sdtfile::open(&source, &options).ok().and_then(|file| Some((file.meta.generated.as_ref()?.version, file.build_id)))
}

fn take_in(store: &Store, limits: &Limits, now: u64, file: &Path, publisher: Option<[u8; 32]>, put: Put) -> Result<Accepted, Failure> {
    // The live version is known by its head, not by its files: a version whose files were damaged on the disk is what a pushed file
    // repairs, so the push must not stop at it. A head that cannot be read counts as none, and the floor stands in for it.
    let current = match store.current()? {
        Some(dir) => Live::read(&dir).ok(),
        None => None,
    };
    let size = std::fs::metadata(file).map_err(|error| Failure::io(&file.display().to_string(), &error))?.len();
    let already = match put {
        Put::Known => Already::Lives,
        Put::AsSet | Put::Staged => Already::NotKnown,
    };
    // [`Put::Staged`] sets the mode of the site when the file is taken, so a file that is refused leaves the site as it was.
    let adopter = Adopter { store, limits, publisher, what: "the pushed file", remember: false, stage: put == Put::Staged, now, already, key: None };
    let outcome = adopter.adopt(file, &Seen { size, etag: None, modified: None }, current.as_ref())?;
    finish(store, now, current.as_ref(), outcome)
}

/// What `accept` decided, from what the adopter said.
fn finish(store: &Store, now: u64, current: Option<&Live>, outcome: Outcome) -> Result<Accepted, Failure> {
    match outcome {
        Outcome::Switched(site) => {
            let status = Status { checked: now, state: State::Serving, version: site.version, root: Some(site.root), note: format!("version {} is live (put in place by push)", site.version) };
            let _ = status.save(store);
            Ok(Accepted::Live { version: site.version, files: site.files().len() })
        }
        Outcome::Staged(site) => {
            let (state, version, root) = current.map_or((State::Waiting, 0, None), |live| (State::Serving, live.version, Some(live.root)));
            let status = Status { checked: now, state, version, root, note: format!("{} (put in place by push)", staged_words(store, &site)) };
            let _ = status.save(store);
            Ok(Accepted::Staged { version: site.version, files: site.files().len(), holds: crate::app_database::holds(store, site.meta.as_deref()) })
        }
        Outcome::Unchanged => Ok(Accepted::Same { version: current.map_or(0, |live| live.version) }),
        Outcome::Refused(why) => Err(Failure::new(exit::REFUSED, "refused", why)),
        Outcome::Missing | Outcome::Busy | Outcome::Gone(..) => Err(Failure::new(exit::FAILED, "accept", "the file could not be read as a whole")),
    }
}

/// The sentence for what `accept` decided.
#[must_use]
pub fn describe(accepted: &Accepted) -> String {
    match accepted {
        Accepted::Live { version, files } => format!("accepted: version {version} is live ({files} files)"),
        Accepted::Staged { version, files, holds } => format!("accepted: version {version} is kept, not live ({files} files): {holds}"),
        Accepted::Same { version } => format!("accepted: version {version} is the live version already"),
    }
}

/// The command `accept` as the person types it on the server.
///
/// # Errors
///
/// As [`accept`], and (74) when the output cannot be written.
pub fn accept_report(store: &Store, limits: &Limits, now: u64, file: &Path, put: Put, out: &mut dyn Write) -> Result<(), Failure> {
    let accepted = accept(store, limits, now, file, put)?;
    if let (Accepted::Live { version, files }, Some(host)) = (&accepted, store.site_name()) {
        if let Some(waits) = crate::store::served::still_former(&store.proxy(), &host)? {
            let line = format!("accepted: version {version} is in place ({files} files), and visitors still get the site from the network before: {}", waits.words(&host));
            return writeln!(out, "{line}").map_err(|error| Failure::io("the output", &error));
        }
    }
    // "is live" is said once the running server answers with the version, not when it is named on the disk.
    let taken = match accepted {
        Accepted::Live { version, .. } => crate::serving::wait_for(store, version, std::time::Duration::from_secs(crate::serving::WAIT_SECONDS)),
        _ => crate::serving::Taken::Answers,
    };
    writeln!(out, "{}", describe_taken(&accepted, taken)).map_err(|error| Failure::io("the output", &error))
}

/// [`describe`], for a new version the running server did not answer with in time.
#[must_use]
pub fn describe_taken(accepted: &Accepted, taken: crate::serving::Taken) -> String {
    match (accepted, taken) {
        (Accepted::Live { version, files }, crate::serving::Taken::Prepares) => {
            format!("accepted: version {version} is in place ({files} files); the server makes its pages now and goes live with it when they are ready, in {} minutes at the latest", crate::shows::MOST_WAIT.as_secs() / 60)
        }
        (Accepted::Live { version, files }, crate::serving::Taken::NotYet) => {
            format!("accepted: version {version} is in place ({files} files); the running server did not answer with it within {} seconds, and takes it at its next look", crate::serving::WAIT_SECONDS)
        }
        (Accepted::Live { version, files }, crate::serving::Taken::NoServer) => {
            format!("accepted: version {version} is in place ({files} files); azproxy does not run for it here, and gives it to visitors when it starts")
        }
        (Accepted::Live { .. }, crate::serving::Taken::Answers) | (Accepted::Staged { .. } | Accepted::Same { .. }, _) => describe(accepted),
    }
}

#[cfg(feature = "install")]
pub use remote_push::push_remote;

#[cfg(feature = "install")]
pub(crate) mod remote_push {
    use std::{io::Write, path::Path};

    use azdrive_cli::tools::exit::{self, Failure};
    use azlin_sdt::sitemeta::SiteMeta;
    use azul_crypto::Rng;
    use azworkspace_core::{
        ssh::{SshTransport, Target},
        stalwart_plan::sh_quote,
    };

    use super::Put;
    use crate::{
        home::{split_login, Home},
        random::hex_token,
        remote::{pick, picked_site, site_fragment, trust_host, Remote, FILE_FUNCTIONS, SCRIPT_SECONDS},
        unit::Instance,
    };

    /// The script that makes the private folder the file is copied to.
    #[must_use]
    pub fn stage_script(stage: &str) -> String {
        format!("set -eu\numask 077\nmkdir -m 0700 {}\necho 'STAGE=ok'\n", sh_quote(stage))
    }

    /// The script that hands the copied file to `accept` as the user the proxy of the instance `instance` runs as, for the
    /// site `site` (or the only site the proxy has). `limits` are the `--limit` arguments, already checked by the caller.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a site that is no host name.
    pub fn accept_script(stage: &str, instance: &Instance, site: Option<&str>, limits: &[String], put: Put) -> Result<String, Failure> {
        let mut flags: String = limits.iter().map(|limit| format!(" --limit {}", sh_quote(limit))).collect();
        flags.push_str(match put {
            Put::AsSet => "",
            Put::Staged => " --staged",
            Put::Known => " --live-elsewhere",
        });
        // The file the server reads is named after the folder it was copied to, so two copies to one site read two files.
        let id: String = stage.chars().rev().take_while(char::is_ascii_alphanumeric).collect::<Vec<char>>().into_iter().rev().collect();
        let incoming = format!("push-{id}.sdt");
        let chosen = site_fragment(site)?;
        let config = instance.config_flag();
        Ok(format!(
            "set -eu\n{privilege}\
             STAGE={stage}\nROOT={root}\nBIN={binary}\n\
             trap '$SUDO rm -rf \"$STAGE\"' EXIT\n\
             if [ ! -x \"$BIN\" ] || [ ! -d \"$ROOT\" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi\n\
             {chosen}{FILE_FUNCTIONS}\
             az_dir \"$ROOM/sites\" \"$ROOM/sites/$SITE\" \"$ROOM/sites/$SITE/incoming\"\n\
             az_put 0600 \"$ROOM/sites/$SITE/incoming/{incoming}\" < \"$STAGE/push.sdt\"\n\
             az_stays\n\
             RC=0\n\
             OUT=$($AS \"$BIN\" accept \"$ROOM/sites/$SITE/incoming/{incoming}\"{config} --root \"$ROOT\" --site \"$SITE\"{flags} 2>&1) || RC=$?\n\
             az_rm \"$ROOM/sites/$SITE/incoming/{incoming}\"\n\
             echo \"AZ-RC=$RC\"\n\
             echo \"AZ-NOTE=$(printf '%s' \"$OUT\" | tail -n 1)\"\n\
             echo \"AZ-SITE=$SITE\"\n\
             echo 'AZ-STATE=changed'\n",
            stage = sh_quote(stage),
            root = instance.root_word(),
            privilege = instance.privilege(),
            binary = instance.binary(),
        ))
    }

    /// The size of the file to push, checked against the cap before anything is sent.
    ///
    /// # Errors
    ///
    /// A failure (2) for a file that is not a plain file or is over `cap`, with the setting that raises the cap.
    pub fn checked_size(file: &Path, cap: u64) -> Result<u64, Failure> {
        let meta = std::fs::symlink_metadata(file).map_err(|error| Failure::io(&file.display().to_string(), &error))?;
        if !meta.is_file() {
            return Err(Failure::new(exit::REFUSED, "push-not-a-file", format!("{} is not a plain file (a link or a folder is not followed)", file.display())));
        }
        if meta.len() > cap {
            return Err(Failure::new(exit::REFUSED, "push-too-big", format!("{} is {} bytes and the limit is {cap}: raise it with --limit container-bytes=VALUE", file.display(), meta.len())));
        }
        Ok(meta.len())
    }

    /// The hosts that a file names, in small letters.
    pub(super) fn hosts_of(meta: &SiteMeta) -> Vec<String> {
        meta.site.hosts.iter().map(|host| host.to_ascii_lowercase()).collect()
    }

    /// What a file says of its site.
    pub(super) fn meta_in(file: &Path, words_of_limits: &[String], cap: u64) -> Result<SiteMeta, Failure> {
        let words = file.display().to_string();
        let source = azlin_sdt::FileSource::open(file).map_err(|error| crate::packager::failure_of(&words, &error))?;
        // A file that is over a limit is one that this person raised, as for the server.
        let mut limits = crate::limits::Limits::default();
        limits.set_all(&words_of_limits.iter().map(String::as_str).collect::<Vec<_>>())?;
        let mut limits = limits.sdt;
        limits.container_bytes = limits.container_bytes.max(cap);
        let options = azlin_sdt::sdtfile::OpenOptions { limits, program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: None };
        let opened = azlin_sdt::sdtfile::open(&source, &options).map_err(|error| crate::packager::failure_of(&words, &error))?;
        Ok(opened.meta)
    }

    /// Pushes `file` to the proxy `name` of this computer. `limits` are the `--limit` arguments the person gave; they
    /// are checked by the caller and handed on to `accept`, and `cap` is the size they allow.
    ///
    /// # Errors
    ///
    /// A failure for an unknown proxy (2), a file over the cap (2), a connection that does not work, a host key that is
    /// not the one that was confirmed (77), a proxy that is not installed, and (2) a file the proxy refused, with its
    /// sentence.
    #[allow(clippy::too_many_arguments)]
    pub fn push_remote(ssh: &dyn SshTransport, home: &Home, name: &str, site: Option<&str>, file: &Path, limits: &[String], cap: u64, put: Put, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
        let record = home.record(name)?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        let say = |err: &mut dyn Write, line: String| {
            let _ = writeln!(err, "{line}");
        };
        let size = checked_size(file, cap)?;
        // A site that asks its visitors to sign in is never on a server before its settings are. The other hosts of the file show the same
        // pages, and the settings may be at one of them (`www.example.org` beside `example.org`): theirs go there first, too.
        let meta = meta_in(file, limits, cap)?;
        let mut hosts = hosts_of(&meta);
        if let Some(site) = site.filter(|site| !hosts.iter().any(|host| host == site)) {
            hosts.push(site.to_string());
        }
        for host in &hosts {
            crate::visitor::owner::before_push(ssh, home, name, host, crate::clock::now(), rng, err)?;
        }
        if let Some(rule) = &meta.access {
            let own = site.or_else(|| hosts.first().map(String::as_str)).ok_or_else(|| Failure::usage("push: say for which site: --site HOST"))?;
            crate::visitor::owner::sign_in_first(ssh, home, name, own, &hosts, rule, crate::clock::now(), rng, err)?;
        }
        say(err, format!("[1/3] checking the host key of {host}"));
        let mut never = |_: &azworkspace_core::ssh::HostKey| false;
        trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
        let stage = format!("/tmp/azlin-stage.azproxy-{}", hex_token(rng, 8)?);
        // Before anything is sent: a name that is no host is a failure here and leaves nothing on the server.
        let script = accept_script(&stage, &record.server()?, site, limits, put)?;
        remote.run_ok(&stage_script(&stage), SCRIPT_SECONDS, "making a private folder on the server")?;
        let mut staged = crate::remote::Stage::new(&remote, &stage);
        say(err, format!("[2/3] copying {} ({size} bytes) to {name}", file.display()));
        remote.copy(file, &format!("{stage}/push.sdt"))?;
        say(err, "[3/3] the proxy checks the file and switches to it".to_string());
        // Before the answer: it may be there although nobody hears it. Only the site that it goes to: the other hosts of the file are at no
        // server yet, and a deploy brings them one by one.
        for host in hosts.iter().filter(|host| site.is_none_or(|site| site == host.as_str())) {
            crate::visitor::known::went_out(home, host)?;
        }
        staged.is_taken();
        let output = remote.run_ok(&script, SCRIPT_SECONDS, "push")?;
        let code = pick(&output, "AZ-RC").and_then(|text| text.parse::<i32>().ok()).unwrap_or(1);
        let note = pick(&output, "AZ-NOTE").unwrap_or_default();
        let note = note.strip_prefix("azproxy: ").unwrap_or(&note).to_string();
        match code {
            0 => {
                let served = picked_site(&output, site);
                let _ = writeln!(out, "{name}{}: {note}", served.as_ref().map_or_else(String::new, |host| format!(" (site {host})")));
                let _ = writeln!(out, "Next: azproxy status --proxy {name}{}", served.as_ref().map_or_else(String::new, |host| format!(" --site {host}")));
                Ok(())
            }
            2 => Err(Failure::new(exit::REFUSED, super::refusal_code(&note), super::refused_words(&note, name, site))),
            other => Err(Failure::new(exit::FAILED, "push", format!("the proxy could not take the file (status {other}): {note}"))),
        }
    }
}

/// The code of a refusal of the proxy: `no-runner` for a file of kind wasix on a proxy without the app runner (a server of a network
/// may have none: `install --network` passes such a site by), `refused` for every other.
#[must_use]
pub fn refusal_code(note: &str) -> &'static str {
    if note.ends_with("(sdt-kind-wasix)") {
        NO_RUNNER
    } else {
        "refused"
    }
}

/// The code of a file of kind wasix that a proxy without the app runner refused.
pub static NO_RUNNER: &str = "no-runner";

/// The words of a file the proxy `name` refused. A file of another publisher than the one the site is pinned to names the command that
/// frees the site: the pin goes with the site.
#[must_use]
pub fn refused_words(note: &str, name: &str, site: Option<&str>) -> String {
    if note.contains("sdt-reject-signer") && note.contains("pinned to") {
        let host = site.unwrap_or("HOST");
        return format!("the proxy refused the file: {note}. The site keeps the publisher of its first file; to give it to this key, take the site off {name} with azproxy site remove {host} --proxy {name} --yes (its versions and its certificate go with it), then deploy again");
    }
    format!("the proxy refused the file: {note}")
}

#[cfg(test)]
#[path = "push_test.rs"]
mod tests;
