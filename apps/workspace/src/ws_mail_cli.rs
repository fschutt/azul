//! `AzWorkspace mail-check` and `AzWorkspace mail-update`: what the page of a mail server does ("Test mail", "Update"), as a command
//! without a window. The work is the same code (`azworkspace_core::{mail_check, upgrade_run}`).
//!
//! The command reads nothing of the keyring: the SSH key and the password of a mailbox come from files the caller names, so nobody has
//! to show who he is. The key of the server is compared with the file of known hosts; a new one is taken only with the fingerprint the
//! caller gives.

use std::path::{Path, PathBuf};

use azworkspace_core::{
    limits::Limits,
    mail_check::{Account, Checked, Found, MailCheck, Names},
    ssh::{check_host_key, pin, HostTrust, SshTransport, Target},
    stalwart_approved::Approved,
    stalwart_plan::{Secret, Spec},
    stalwart_ssh::{Event, Reach},
    upgrade_run::{dir_of, Finish, UpStep, Upgrade},
    words::Words,
};

use crate::{
    usage::OwnCommand,
    ws_look::say,
    ws_upgrade::{newest_for, Plan},
};

/// The two commands, for the usage.
pub(crate) static COMMANDS: [OwnCommand; 2] = [
    OwnCommand { verb: "mail-check", help: "Tries the mail of a server: sign-in, sending, receiving, certificate, signature, ports" },
    OwnCommand { verb: "mail-update", help: "Updates the mail server, tries the mail before and after, and goes back by itself when it got worse" },
];

/// What follows either command.
pub(crate) static OPTIONS: &str = "USER@HOST --domain NAME --key FILE [--port 22] [--fingerprint SHA256:...] [--known-hosts FILE] [--mailbox ADDRESS=PASSWORD-FILE]... [--continue | --back]";

/// Which command it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Check,
    Update(Plan),
}

/// The exit codes.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The mail works, or the update is done.
    Good,
    /// Something of the mail does not work, or the update was taken back.
    Bad,
    /// The words of the command are wrong.
    Usage,
    /// It was not tried: no connection, another server, no file.
    NotTried,
}

impl End {
    pub(crate) const fn code(self) -> i32 {
        match self {
            End::Good => 0,
            End::Bad => 1,
            End::Usage => 2,
            End::NotTried => 3,
        }
    }
}

/// What the command was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) verb: Verb,
    user: String,
    host: String,
    port: u16,
    domain: String,
    key: PathBuf,
    fingerprint: Option<String>,
    known_hosts: Option<PathBuf>,
    /// An address and the file with its password.
    mailboxes: Vec<(String, PathBuf)>,
}

/// Whether `word` is one of the two commands.
pub(crate) fn is_ours(word: &str) -> bool {
    COMMANDS.iter().any(|command| command.verb == word)
}

/// The words after the name of the program.
pub(crate) fn parse(argv: &[String]) -> Result<Asked, String> {
    let mut words = argv.iter();
    let mut verb = match words.next().map(String::as_str) {
        Some("mail-check") => Verb::Check,
        Some("mail-update") => Verb::Update(Plan::Upgrade),
        Some(other) => return Err(format!("{other}: no such command")),
        None => return Err("a command is missing".to_string()),
    };
    let place = words.next().ok_or("USER@HOST is missing")?;
    let (user, host) = place.split_once('@').filter(|(user, host)| !user.is_empty() && !host.is_empty() && !place.starts_with('-')).ok_or_else(|| format!("{place}: expected USER@HOST"))?;
    let (mut port, mut domain, mut key, mut fingerprint, mut known_hosts, mut mailboxes) = (22, None, None, None, None, Vec::new());
    while let Some(flag) = words.next() {
        let mut value = || words.next().ok_or_else(|| format!("{flag}: a value is missing"));
        match flag.as_str() {
            "--port" => port = value()?.parse().map_err(|_| "--port: expected a number up to 65535".to_string())?,
            "--domain" => domain = Some(value()?.clone()),
            "--key" => key = Some(PathBuf::from(value()?)),
            "--fingerprint" => fingerprint = Some(value()?.clone()),
            "--known-hosts" => known_hosts = Some(PathBuf::from(value()?)),
            "--mailbox" => {
                let (address, file) = value()?.split_once('=').ok_or("--mailbox: expected ADDRESS=PASSWORD-FILE")?;
                mailboxes.push((address.to_ascii_lowercase(), PathBuf::from(file)));
            }
            "--continue" if verb == Verb::Update(Plan::Upgrade) => verb = Verb::Update(Plan::Resume),
            "--back" if verb == Verb::Update(Plan::Upgrade) => verb = Verb::Update(Plan::Back),
            other => return Err(format!("{other}: unknown here")),
        }
    }
    let (domain, key) = (domain.ok_or("--domain is missing")?, key.ok_or("--key is missing")?);
    Ok(Asked { verb, user: user.to_string(), host: host.to_string(), port, domain, key, fingerprint, known_hosts, mailboxes })
}

/// What the work goes through: the real things, or those of a test.
pub(crate) struct With<'a> {
    pub(crate) ssh: &'a dyn SshTransport,
    pub(crate) reach: &'a dyn Reach,
    pub(crate) names: &'a dyn Names,
    pub(crate) approved: &'a Approved,
    pub(crate) home: &'a Path,
}

/// Each line as it is known.
pub(crate) type Tell<'a> = &'a mut dyn FnMut(&str);

/// Does what was asked.
pub(crate) fn run(asked: &Asked, with: &With<'_>, tell: Tell<'_>) -> End {
    match work(asked, with, tell) {
        Ok(end) => end,
        Err(why) => {
            tell(&say(&why));
            End::NotTried
        }
    }
}

/// The server is the one the caller means.
fn known(asked: &Asked, with: &With<'_>, known_hosts: &Path, tell: Tell<'_>) -> Result<bool, Words> {
    match check_host_key(with.ssh, known_hosts, &asked.host, asked.port)? {
        HostTrust::Pinned { .. } => Ok(true),
        HostTrust::New(key) if asked.fingerprint.as_deref() == Some(key.fingerprint.as_str()) => pin(known_hosts, &key).map(|()| true),
        HostTrust::New(key) => {
            tell(&say(&Words::new("azworkspace-hostkey-ask").arg("host", &asked.host)));
            tell(&format!("--fingerprint {}", key.fingerprint));
            Ok(false)
        }
        HostTrust::Changed { .. } => Err(Words::new("azworkspace-hostkey-changed").arg("host", &asked.host)),
    }
}

fn work(asked: &Asked, with: &With<'_>, tell: Tell<'_>) -> Result<End, Words> {
    let limits = Limits::default();
    let mut accounts = Vec::new();
    for (address, file) in &asked.mailboxes {
        match std::fs::read_to_string(file) {
            Ok(text) => accounts.push(Account { address: address.clone(), password: Secret::new(text.trim_end_matches(['\n', '\r'])) }),
            Err(why) => {
                tell(&format!("{}: {why}", file.display()));
                return Ok(End::NotTried);
            }
        }
    }
    let known_hosts = asked.known_hosts.clone().unwrap_or_else(|| with.home.join(".ssh").join("known_hosts"));
    if !known(asked, with, &known_hosts, tell)? {
        return Ok(End::NotTried);
    }
    let target = Target { host: asked.host.clone(), port: asked.port, user: asked.user.clone(), key_path: asked.key.clone(), known_hosts };
    let spec = Spec::approved(&asked.domain, with.approved, &limits)?;
    let check = MailCheck { ssh: with.ssh, target: &target, reach: with.reach, names: with.names, domain: &spec.domain, mail_host: &spec.mail_host, accounts: &accounts, mailboxes: accounts.len(), limits: &limits };
    let plan = match asked.verb {
        Verb::Check => {
            let checked = check.run()?;
            tell_checked(&checked, tell);
            return Ok(if checked.works() { End::Good } else { End::Bad });
        }
        Verb::Update(plan) => plan,
    };
    let up = Upgrade::new(with.ssh, &target, with.reach, &limits).with_mail(check);
    let mut on_step = |step: UpStep, event: &Event| match event {
        Event::Started => tell(&say(&step.words())),
        Event::Done(_) => {}
        Event::Failed(why) => tell(&say(why)),
    };
    let finish = match plan {
        Plan::Upgrade => {
            let pre = up.preflight()?;
            if pre.marker.is_some() {
                return Err(Words::new("azworkspace-upgrade-unfinished"));
            }
            let Some(to) = newest_for(&with.approved.release, &pre) else { return Err(Words::new("azworkspace-upgrade-row-no-newest")) };
            if dir_of(&to) == pre.current {
                tell(&say(&Words::new("azworkspace-upgrade-same").arg("version", &to.stalwart)));
                return Ok(End::Good);
            }
            up.run(&Spec::of(&asked.domain, to, with.approved, &limits)?, &mut on_step)?
        }
        Plan::Resume => up.resume(&spec, &mut on_step)?,
        Plan::Back => up.go_back(&spec, &mut on_step)?,
    };
    tell_finish(&finish, tell);
    Ok(match (&finish, plan) {
        (Finish::Upgraded { .. }, _) | (Finish::RolledBack { .. }, Plan::Back) => End::Good,
        (Finish::RolledBack { .. } | Finish::RollbackFailed { .. } | Finish::Undecided { .. }, _) => End::Bad,
    })
}

fn tell_checked(checked: &Checked, tell: Tell<'_>) {
    for line in &checked.lines {
        let mark = match line.found {
            Found::Good => "ok",
            Found::Bad => "BAD",
            Found::NotTested => "-",
        };
        tell(&format!("{mark:<4}{}", say(&line.words)));
    }
}

fn tell_finish(finish: &Finish, tell: Tell<'_>) {
    for words in finish.lines().iter().chain(finish.differences()) {
        tell(&say(words));
    }
    match finish {
        Finish::RolledBack { why, .. } | Finish::Undecided { why, .. } => tell(&say(why)),
        Finish::RollbackFailed { why, rollback, .. } => {
            tell(&say(why));
            tell(&say(rollback));
        }
        Finish::Upgraded { .. } => {}
    }
    let Some(mail) = finish.mail() else { return };
    if let Some(silent) = mail.silent {
        tell(&say(&Words::new("azworkspace-mailcheck-silent").arg("minutes", silent.as_secs().div_ceil(60))));
    }
    if let Some(left) = &mail.left {
        tell(&say(left));
    }
    if let Some(checked) = mail.after.as_ref().or(mail.before.as_ref()) {
        tell_checked(checked, tell);
    }
}

#[cfg(test)]
#[path = "ws_mail_cli_test.rs"]
mod ws_mail_cli_test;
