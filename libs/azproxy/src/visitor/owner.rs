//! The owner's side of the access settings, for `azproxy access` and for AzWorkspace. The settings of a site are on its servers; this
//! computer keeps no copy, because they hold the keys of the site. A change reads the newest file of the servers, makes the next one, signs
//! it with the control key and gives it to each of them. A server that misses it takes it from a peer of the network.
//!
//! What this computer keeps is a note that a site has settings (`access/HOST.txt`: the mode, nothing secret). Before a version of such a site
//! goes to a server that has no settings for it, the settings go there ([`before_push`]): a site is never open for the time in between.

use azdrive_cli::tools::exit::{self, Failure};
use azul_crypto::{sig::SigningKeys, Rng};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{
    access::{self, Access, Mode, Settings},
    front, idp, mail, mail_tls,
    people::{self, People},
    token::Ring,
};
use crate::{control, limits::Limits, records::Refusal, store::Store};

/// The days an invitation is good for when none are named, and the most.
pub const INVITE_DAYS: u64 = 7;
pub const MOST_INVITE_DAYS: u64 = 30;

/// What is changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Other settings, in the form of [`Settings::from_json`]. A secret that is left out stays.
    Settings(Value),
    /// A new key for the tokens. Nobody is signed out.
    Rotate,
    /// Everybody is signed out, and the old keys are gone.
    SignOutAll,
}

fn refused(refusal: Refusal) -> Failure {
    Failure::new(exit::REFUSED, refusal.code, refusal.text)
}

/// The file that follows `held` (or the first one of `site`) with `change`, for the servers with the fingerprints `servers`.
///
/// # Errors
///
/// The refusal of the settings or of the rotation; `access-none` for a rotation of a site without settings.
pub fn next(site: &str, servers: &[String], held: Option<&Access>, change: &Change, now: u64, rng: &mut dyn Rng) -> Result<Access, Failure> {
    let made = match (change, held) {
        (Change::Settings(value), Some(held)) => Settings::from_json(value, Some(&held.settings)).map(|settings| held.with_settings(settings, now)),
        (Change::Settings(value), None) => Settings::from_json(value, None).and_then(|settings| Access::first(site, servers.to_vec(), settings, now, rng)),
        (Change::Rotate, Some(held)) => held.rotated(now, rng),
        (Change::SignOutAll, Some(held)) => held.signed_out(now, rng),
        (_, None) => return Err(Failure::new(exit::REFUSED, "access-none", format!("{site} has no access settings yet: every visitor sees it"))),
    };
    made.map(|access| Access { servers: servers.to_vec(), ..access }).map_err(refused)
}

/// The settings of a site for a screen: no secret is in it. `held` is `None` for a site that every visitor sees.
#[must_use]
pub fn shown(site: &str, held: Option<&Access>, now: u64) -> Value {
    match held {
        None => json!({"site": site, "serial": 0, "settings": Settings::default().to_json(false)}),
        Some(held) => json!({
            "site": site,
            "serial": held.serial,
            "changed": held.issued,
            "signed_out_at": (held.signed_out > 0).then_some(held.signed_out),
            "keys": held.keys.len(),
            "key_from": held.keys.last().map(|key| key.from).filter(|from| *from > now),
            "settings": held.settings.to_json(false),
        }),
    }
}

/// The address of an invitation: a person opens it and adds a passkey.
///
/// # Errors
///
/// `access-invite` for a mode without invitations, a person who is not in the team, or days out of range.
pub fn invite(held: &Access, member: Option<&str>, days: u64, now: u64) -> Result<Zeroizing<String>, Failure> {
    let refuse = |words: String| Failure::new(exit::REFUSED, "access-invite", words);
    if !(1..=MOST_INVITE_DAYS).contains(&days) {
        return Err(refuse(format!("an invitation is good for 1 to {MOST_INVITE_DAYS} days")));
    }
    if held.settings.mode == Mode::Team && held.settings.idp.is_some() {
        return Err(refuse("the people of this team sign in with the identity provider and need no invitation".to_string()));
    }
    let member = match (held.settings.mode, member) {
        (Mode::Team, Some(name)) => Some(held.settings.team.iter().find(|person| person.id == name || person.email == name.to_ascii_lowercase()).ok_or_else(|| refuse(format!("{name} is not in the team")))?.id.as_str()),
        (Mode::Team, None) => return Err(refuse("say who is invited: a person of the team".to_string())),
        (Mode::Passkeys, None) => None,
        (Mode::Passkeys, Some(_)) => return Err(refuse("the mode passkeys has no list of people: invite without a name".to_string())),
        (mode, _) => return Err(refuse(format!("the mode {} has no invitations", mode.word()))),
    };
    let sealed = Ring::new(held).and_then(|ring| front::invitation(&ring, member, days * 86_400, now)).map_err(|why| Failure::new(exit::FAILED, "access-invite", why))?;
    Ok(Zeroizing::new(format!("https://{}/_azl/auth/sign-in?invite={sealed}", held.site)))
}

/// Looks from this server at what the settings name: the user table, the identity provider, the mail server. One entry for each that the
/// settings have: its name, and `Ok` or what is wrong.
#[must_use]
pub fn check(site: &Store, held: &Access, now: u64) -> Vec<(Part, Found)> {
    let of = |found: Result<(), String>| found.map_or_else(Found::Fails, |()| Found::Works);
    let mut found = Vec::new();
    let settings = &held.settings;
    if let Some(table) = &settings.users {
        found.push((Part::Users, of(People::new(table.clone(), people::of_relay(site.clone())).probe(now))));
    }
    if let Some(provider) = &settings.idp {
        found.push((Part::Idp, of(idp::transport(provider, now).and_then(|out| idp::Provider::probe(provider, &*out, now)))));
    }
    if let Some(server) = &settings.mail {
        found.push((Part::Mail, of(mail::probe(server, &|| mail_tls(&server.host)))));
    }
    found
}

/// A part of the settings that a server can try out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The table of the users in the database of the site.
    Users,
    /// The identity provider.
    Idp,
    /// The mail server that sends the sign-in links.
    Mail,
}

impl Part {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Part::Users => "users",
            Part::Idp => "idp",
            Part::Mail => "mail",
        }
    }

    /// `None` for a word that this program does not know.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Part> {
        [Part::Users, Part::Idp, Part::Mail].into_iter().find(|part| part.word() == word)
    }
}

/// What a server found when it tried a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Works,
    /// It does not work, for this reason.
    Fails(String),
}

/// The line of `access check --quiet` about one part, for the owner's computer: `works users`, or `fails users WHY`.
#[must_use]
pub fn check_line(part: Part, found: &Found) -> String {
    match found {
        Found::Works => format!("works {}", part.word()),
        Found::Fails(why) => format!("fails {} {}", part.word(), why.replace(['\r', '\n'], " ")),
    }
}

/// Reads a line of [`check_line`]; `None` for a line that this program does not know.
#[must_use]
pub fn read_check_line(line: &str) -> Option<(Part, Found)> {
    let mut words = line.splitn(3, ' ');
    match (words.next()?, Part::of_word(words.next()?)?, words.next()) {
        ("works", part, None) => Some((part, Found::Works)),
        ("fails", part, Some(why)) => Some((part, Found::Fails(why.to_string()))),
        (_, _, _) => None,
    }
}

/// Makes the next file of the site on this computer's own proxy, for `--root`.
///
/// # Errors
///
/// As [`next`] and [`access::accept`].
pub fn change_here(proxy: &Store, site: &str, change: &Change, keys: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<access::Taken, Failure> {
    let held = access::held(&proxy.site(site)?, now)?;
    // The proxy on this computer, and the other servers that the file was for.
    let mut servers = held.as_ref().map(|held| held.servers.clone()).unwrap_or_default();
    let own = control::proxy_fingerprint(proxy)?;
    if !servers.contains(&own) {
        servers.push(own);
    }
    let text = access::sign(&next(site, &servers, held.as_ref(), change, now, rng)?, keys, now, rng).map_err(refused)?;
    access::accept(proxy, &text, access::From::Owner(&Limits::default()), now)
}

#[cfg(feature = "install")]
pub(crate) use remote::{hand_one, id_of, run_command};
#[cfg(feature = "install")]
pub use remote::{before_push, change, check_on, give, read, Given, Holding, Read, Report, Trust};

#[cfg(feature = "install")]
mod remote {
    use std::{io::Write, path::PathBuf};

    use azdrive_cli::tools::{
        exit::{self, Failure},
        perm,
    };
    use azlin_sdt::text::hex;
    use azul_crypto::{hash::blake3_256, Rng};
    use azworkspace_core::{
        ssh::{Output, SshTransport, Target},
        stalwart_plan::sh_quote,
    };
    use zeroize::Zeroizing;

    use super::{next, read_check_line, refused, Change, Found, Part};
    use crate::{
        home::{split_login, Home},
        machines::networks_of,
        outcome::{self, Answer, Answers, Cause, Reason},
        records::fingerprint,
        remote::{script_failure, trust_host, Remote, SCRIPT_SECONDS},
        visitor::{
            access::{self, Access, Mode},
            command::RAW_HEADER,
        },
    };

    /// Whose signature is taken on what the servers hold.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum Trust {
        /// The control key of this computer.
        #[default]
        Own,
        /// Also what an earlier control key signed, when the server says that it took it from the owner of then: after a change of the key.
        Earlier,
        /// Nothing: the settings cannot be read any more, and a change begins with new keys. The people get new ids.
        Nothing,
    }

    /// What one server has of a site.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Holding {
        /// Whether the server has the site.
        pub site: bool,
        /// The serial of its settings, 0 for none.
        pub serial: u64,
        /// A short digest of them, without the signature: two servers with the same serial may hold two changes that were made at the same moment.
        pub digest: String,
    }

    /// What the servers of a site hold.
    #[derive(Debug)]
    pub struct Read {
        /// The newest file, checked.
        pub held: Option<Access>,
        /// What each server holds.
        pub servers: Answers<Holding>,
        /// The servers whose program is from before the sign-in: a site would be open there.
        pub old: Vec<String>,
    }

    /// What a change did.
    #[derive(Debug)]
    pub struct Report {
        pub access: Access,
        /// Which servers took it. At least one has it, or may have it. One that does not takes it from a peer of its network.
        pub answers: Answers<()>,
        /// The fingerprints of servers that had the settings before and get none any more. They know the keys and the passwords until the
        /// owner signs everybody out and changes the passwords.
        pub left: Vec<String>,
    }

    /// Runs `azproxy access WORDS --site SITE` on the server `name`.
    fn run_on(ssh: &dyn SshTransport, home: &Home, name: &str, site: &str, words: &str) -> Result<Output, Failure> {
        run_command(ssh, home, name, "access", site, words).map_err(|failure| if failure.code == "command-old" { too_old(name) } else { failure })
    }

    /// Runs `azproxy COMMAND WORDS --site SITE` on the server `name`. The words are the ones of this program and of no person.
    ///
    /// # Errors
    ///
    /// `command-old` for a server whose program has no such command, and the failures of ssh and of the command.
    pub(crate) fn run_command(ssh: &dyn SshTransport, home: &Home, name: &str, command: &str, site: &str, words: &str) -> Result<Output, Failure> {
        let record = home.record(name)?;
        let instance = record.server()?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        trust_host(ssh, home, host, record.ssh_port, None, &mut |_| false)?;
        let script = format!(
            "set -eu\n{}ROOT={}\nBIN={}\nif [ ! -x \"$BIN\" ] || [ ! -d \"$ROOT\" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi\n$AS \"$BIN\" {command} {words} --site {} --root \"$ROOT\" </dev/null\n",
            instance.privilege(),
            instance.root_word(),
            instance.binary(),
            sh_quote(site),
        );
        let output = remote.run(&script, SCRIPT_SECONDS)?;
        // A program from before the command ends like this.
        if output.code == exit::USAGE && output.stderr.contains(&format!("there is no command {command:?}")) {
            return Err(Failure::new(exit::REFUSED, "command-old", format!("{name} does not know azproxy {command}: bring its program up to date first (azproxy update {name})")));
        }
        if output.code == 0 {
            Ok(output)
        } else {
            Err(script_failure(&output, command))
        }
    }

    fn too_old(name: &str) -> Failure {
        Failure::new(exit::REFUSED, "access-old", format!("{name} does not know sign-in settings: bring its program up to date first (azproxy update {name})"))
    }

    /// One change of the settings of `site` from this computer at a time: a deploy asks for them in a thread for each server, and two that make
    /// the next file from the same one would leave a server out of it.
    fn alone(home: &Home, site: &str) -> Result<std::fs::File, Failure> {
        perm::make_private_dir(&home.dir().join("access"))?;
        azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&note_file(home, site))).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))
    }

    /// The fingerprint of the server `name`.
    pub(crate) fn id_of(home: &Home, name: &str) -> Result<String, Failure> {
        Ok(fingerprint(&home.record(name)?.bridge_public))
    }

    /// What the server `name` holds, and its file when it has one.
    fn on_server(ssh: &dyn SshTransport, home: &Home, name: &str, site: &str, trust: Trust, now: u64) -> Result<(Holding, Option<Access>), Failure> {
        let answer = Zeroizing::new(run_on(ssh, home, name, site, "raw")?.stdout);
        let (first, text) = answer.split_once('\n').unwrap_or((&answer, ""));
        // `azproxy-access-raw 1 no-site`, `none`, `held` or `damaged`: the server has checked what it gives out, by the keys that it trusts or trusted.
        let word = first.strip_prefix(RAW_HEADER).map(str::trim).ok_or_else(|| too_old(name))?;
        let none = |has| (Holding { site: has, serial: 0, digest: String::new() }, None);
        match word {
            "no-site" => return Ok(none(false)),
            "none" => return Ok(none(true)),
            _ if trust == Trust::Nothing => return Ok(none(true)),
            "held" => {}
            _ => return Err(Failure::new(exit::REFUSED, "access-damaged", format!("the settings on {name} cannot be read: begin again with --replace (the people of the site get new ids)"))),
        }
        let owner = home.control_keys(false)?.keys.verify_keys();
        let held = match access::open(&owner, text, now) {
            Err(refusal) if refusal.code == "access-signature" && trust == Trust::Earlier => {
                let body = text.rfind("\nsig ").map_or(text, |at| &text[..=at]);
                Access::parse_body(body).map_err(refused)?
            }
            Err(refusal) if refusal.code == "access-signature" => return Err(Failure::new(exit::REFUSED, "access-foreign", format!("the settings on {name} were signed with another control key: take them over with --adopt when it was yours"))),
            other => other.map_err(refused)?,
        };
        if held.site != site {
            return Err(Failure::new(exit::REFUSED, "access-site", format!("{name} answered with the settings of {}", held.site)));
        }
        Ok((Holding { site: true, serial: held.serial, digest: hex(&blake3_256(held.body().as_bytes())[..6]) }, Some(held)))
    }

    fn note_file(home: &Home, site: &str) -> PathBuf {
        home.dir().join("access").join(format!("{site}.txt"))
    }

    /// Notes on this computer that a site has settings, so that a deploy from here knows it. Only settings that say so make it a site for
    /// everybody again: servers that have none may have lost them.
    fn note(home: &Home, site: &str, held: Option<&Access>) -> Result<(), Failure> {
        let file = note_file(home, site);
        match held.map(|held| held.settings.mode) {
            None => Ok(()),
            Some(Mode::Anonymous) => match std::fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&file.display().to_string(), &error)),
                _ => Ok(()),
            },
            Some(mode) => {
                perm::make_private_dir(&home.dir().join("access"))?;
                perm::write_file(&file, format!("{}\n", mode.word()).as_bytes(), 0o600, true)
            }
        }
    }

    /// Reads the settings of `site` on each of `servers`.
    ///
    /// # Errors
    ///
    /// A usage failure for a name that is no host; the failure of the last server when none of them answered.
    pub fn read(ssh: &dyn SshTransport, home: &Home, servers: &[String], site: &str, trust: Trust, now: u64) -> Result<Read, Failure> {
        if !crate::store::valid_site_name(site) {
            return Err(Failure::usage(format!("{site:?} is not a host name")));
        }
        let (mut newest, mut old, mut last): (Option<Access>, Vec<String>, Option<Failure>) = (None, Vec::new(), None);
        let answers = Answers::ask(servers, |name| match on_server(ssh, home, name, site, trust, now) {
            Ok((holding, held)) => {
                if let Some(held) = held.filter(|held| newest.as_ref().is_none_or(|best| held.replaces(best))) {
                    newest = Some(held);
                }
                Answer::Done(holding)
            }
            Err(failure) => {
                if failure.code == "access-old" {
                    old.push(name.to_string());
                }
                let row = outcome::failed(&failure);
                last = Some(failure);
                row
            }
        });
        if answers.all_done().is_some() {
            note(home, site, newest.as_ref())?;
        }
        match last {
            Some(failure) if answers.split().done.is_empty() => Err(failure),
            _ => Ok(Read { held: newest, servers: answers, old }),
        }
    }

    /// Gives the signed `text` to the server `name`.
    pub(crate) fn hand_one(ssh: &dyn SshTransport, home: &Home, name: &str, text: &str, rng: &mut dyn Rng, err: &mut dyn Write) -> Answer<()> {
        let mut said = Vec::new();
        let given = crate::issue::deliver(ssh, home, name, text, false, rng, &mut said, err).map(|_| ()).map_err(|failure| {
            // The sentence of a server that refuses is in the lines that it said.
            let said = String::from_utf8_lossy(&said).trim().replace('\n', "; ");
            if said.is_empty() { failure } else { Failure { message: said, ..failure } }
        });
        outcome::of(given)
    }

    /// Gives the signed `text` to `names`, one after the other.
    fn hand_out(ssh: &dyn SshTransport, home: &Home, names: &[String], text: &str, rng: &mut dyn Rng, err: &mut dyn Write) -> Answers<()> {
        Answers::ask(names, |name| hand_one(ssh, home, name, text, rng, err))
    }

    /// Changes the settings of `site` on `servers`: the members of a network, or the one server that has it. The ones that do not have the site
    /// are passed by; when none has it yet, all of them get the settings before its first version.
    ///
    /// # Errors
    ///
    /// The failures of [`read`] and of [`next`]. A site that has no settings on the servers that answered is not given first ones while a
    /// server does not answer (`access-unsure`): that one may hold some, and with them the keys of everybody who is signed in. `access-not-given`
    /// when it is known of every server that it did not take them.
    #[allow(clippy::too_many_arguments)]
    pub fn change(ssh: &dyn SshTransport, home: &Home, servers: &[String], site: &str, change: &Change, trust: Trust, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Report, Failure> {
        let _alone = alone(home, site)?;
        let read = read(ssh, home, servers, site, trust, now)?;
        if let Some(name) = read.old.first() {
            return Err(too_old(name));
        }
        if read.held.is_none() && trust != Trust::Nothing {
            if let Some((name, why)) = read.servers.rows().iter().find_map(|(name, holding)| Some((name, holding.trouble()?))) {
                return Err(Failure::new(exit::TRY_LATER, "access-unsure", format!("{name} did not say whether it holds settings of {site}: {why}")));
            }
        }
        // Whoever begins again does not wait for a server that says nothing.
        let nobody = (trust == Trust::Nothing || read.servers.all_done().is_some()) && read.servers.split().done.iter().all(|(_, holding)| !holding.site);
        let mut names = Vec::new();
        let mut ids = Vec::new();
        for (name, holding) in read.servers.rows() {
            let id = id_of(home, name)?;
            let wanted = match holding {
                Answer::Done(holding) | Answer::Partly { did: holding, .. } => holding.site || nobody,
                // One that does not answer stays in the file when it was in it, so that it can take the new one from a peer.
                Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => read.held.as_ref().is_some_and(|held| held.servers.contains(&id)),
            };
            if wanted {
                names.push(name.clone());
                ids.push(id);
            }
        }
        let access = next(site, &ids, read.held.as_ref(), change, now, rng)?;
        let left = read.held.as_ref().map(|held| held.servers.iter().filter(|id| !ids.contains(id)).cloned().collect()).unwrap_or_default();
        let text = access::sign(&access, &home.control_keys(false)?.keys, now, rng).map_err(refused)?;
        let answers = outcome::somebody(hand_out(ssh, home, &names, &text, rng, err), "access-not-given", "the settings")?;
        // Settings that open the site to everybody are noted only when it is known that a server has them: a note too many holds a deploy back,
        // and one too few puts a closed site into the open.
        if access.settings.mode != Mode::Anonymous || !answers.split().done.is_empty() {
            note(home, site, Some(&access))?;
        }
        Ok(Report { access, answers, left })
    }

    /// What came of [`give`].
    #[must_use]
    #[derive(Debug)]
    pub enum Given {
        /// The site has no settings.
        NoSettings,
        /// The new server has them, with this serial.
        Has {
            serial: u64,
            /// Whether the servers that had them before know that the new one is one of them. One that does not hears it from a peer.
            others: Answers<()>,
        },
    }

    /// Gives the settings of `site`, which the servers `from` have, to the server `new` as well: before the site goes there. The new server
    /// gets them first, and the others learn that it is one of them.
    ///
    /// # Errors
    ///
    /// The failures of [`read`], and `access-not-given` when the new server did not say that it took them: the site must not go there then.
    #[allow(clippy::too_many_arguments)]
    pub fn give(ssh: &dyn SshTransport, home: &Home, from: &[String], new: &str, site: &str, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Given, Failure> {
        let _alone = alone(home, site)?;
        let held = match read(ssh, home, from, site, Trust::Own, now) {
            Ok(read) => read.held,
            // A server whose program does not know settings has none to give.
            Err(failure) if failure.code == "access-old" => None,
            Err(failure) => return Err(failure),
        };
        let Some(held) = held else { return Ok(Given::NoSettings) };
        let id = id_of(home, new)?;
        let mut servers = held.servers.clone();
        if !servers.contains(&id) {
            servers.push(id);
        }
        let access = held.for_servers(servers, now);
        let text = access::sign(&access, &home.control_keys(false)?.keys, now, rng).map_err(refused)?;
        outcome::one(hand_one(ssh, home, new, &text, rng, err))
            .map_err(|failure| Failure::new(exit::REFUSED, "access-not-given", format!("{site} asks its visitors to sign in, and {new} did not say that it took the settings, so the site does not go there: {}", failure.message)))?;
        note(home, site, Some(&access))?;
        Ok(Given::Has { serial: access.serial, others: hand_out(ssh, home, from, &text, rng, err) })
    }

    /// Before a version of `site` goes to the server `name`: a site that asks its visitors to sign in is on no server before its settings are.
    /// This computer knows such a site by its note. Without one (another computer of the owner made the settings) the other servers of the
    /// networks of `name` are asked, the first time that the site goes there: one after the other, until one says that it has the site.
    ///
    /// # Errors
    ///
    /// `access-missing` when this computer knows of settings and no server has them any more, and `access-unsure` when it knows of none, nobody
    /// who answered has the site and a server is silent that may have it with settings: the site would be open to everybody.
    pub fn before_push(ssh: &dyn SshTransport, home: &Home, name: &str, site: &str, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<(), Failure> {
        let mode = std::fs::read_to_string(note_file(home, site)).ok();
        let mut others: Vec<String> = Vec::new();
        for network in networks_of(home, name) {
            for member in home.network(&network)?.members {
                if member != name && !others.contains(&member) {
                    others.push(member);
                }
            }
        }
        if mode.is_none() && others.is_empty() {
            return Ok(());
        }
        let mut old = false;
        match on_server(ssh, home, name, site, Trust::Own, now) {
            Ok((holding, _)) if holding.serial > 0 => return Ok(()),
            Err(failure) if failure.code == "access-old" => old = true,
            // It is there, and nobody knows of settings: every visitor sees it already.
            Ok((holding, _)) if holding.site && mode.is_none() => return Ok(()),
            // It holds some that this computer cannot read (an earlier control key signed them, or they are damaged): the site is not open there.
            Err(failure) if failure.code.starts_with("access-") => return Ok(()),
            _ => {}
        }
        if old && mode.is_some() {
            return Err(too_old(name));
        }
        // A server of a network is not changed alone.
        let place = networks_of(home, name).into_iter().next().filter(|_| !others.is_empty()).map_or_else(|| format!("--proxy {name}"), |network| format!("--network {network}"));
        let missing = Failure::new(
            exit::REFUSED,
            "access-missing",
            format!(
                "{site} asks its visitors to sign in{}, and {name} has no settings for it: it would be open to everybody. Set them first: azproxy access set --site {site} {place} < FILE. For a site that everybody may see, set {{\"mode\":\"anonymous\"}}",
                mode.as_deref().map_or_else(String::new, |mode| format!(" (mode {})", mode.trim()))
            ),
        );
        if mode.is_none() {
            let mut silent = Vec::new();
            for other in &others {
                match on_server(ssh, home, other, site, Trust::Own, now) {
                    Ok((holding, _)) if holding.serial > 0 && old => return Err(too_old(name)),
                    Ok((holding, _)) if holding.serial > 0 => return settings_first(ssh, home, &others, name, site, now, rng, err, &missing),
                    Ok((holding, _)) if holding.site => return Ok(()),
                    // An older program has no settings to give.
                    Ok(_) => {}
                    Err(failure) if failure.code == "access-old" => {}
                    // It has some that this computer cannot read: they are not passed over.
                    Err(failure) if failure.code.starts_with("access-") => return Err(failure),
                    Err(_) => silent.push(other.as_str()),
                }
            }
            if silent.is_empty() {
                return Ok(());
            }
            let mut gone = Vec::new();
            for network in networks_of(home, name) {
                let members = home.network(&network)?.members;
                gone.extend(silent.iter().filter(|other| members.iter().any(|member| member == *other)).map(|other| format!("azproxy network remove {network} {other}")));
            }
            let (silent, gone) = (silent.join(", "), gone.join("; "));
            return Err(Failure::new(exit::REFUSED, "access-unsure", format!("{silent} did not answer and may have {site} with settings that ask its visitors to sign in: on {name} it would be open to everybody. Try again when {silent} answers. A server that is gone for good leaves the network: {gone}. For a site that everybody may see: azproxy access set --site {site} {place} --replace, with {{\"mode\":\"anonymous\"}} on its standard input")));
        }
        if others.is_empty() {
            return Err(missing);
        }
        settings_first(ssh, home, &others, name, site, now, rng, err, &missing)
    }

    /// [`give`] for a deploy: the site has settings on one of `others`, so it goes to `name` only when they are there.
    #[allow(clippy::too_many_arguments)]
    fn settings_first(ssh: &dyn SshTransport, home: &Home, others: &[String], name: &str, site: &str, now: u64, rng: &mut dyn Rng, err: &mut dyn Write, missing: &Failure) -> Result<(), Failure> {
        match give(ssh, home, others, name, site, now, rng, err)? {
            // Between two questions the server that had them went silent, or lost them.
            Given::NoSettings => Err(missing.clone()),
            Given::Has { others, .. } => {
                // A deploy asks the servers of a network one by one, so one of them may be a server that has the settings and not the site yet.
                outcome::say_troubles(&others, err);
                Ok(())
            }
        }
    }


    /// Lets each of `servers` look at what the settings of `site` name ([`super::check`]). A row is done when the server looked at all of it,
    /// whatever it found.
    ///
    /// # Errors
    ///
    /// A usage failure for a name that is no host.
    pub fn check_on(ssh: &dyn SshTransport, home: &Home, servers: &[String], site: &str) -> Result<Answers<Vec<(Part, Found)>>, Failure> {
        if !crate::store::valid_site_name(site) {
            return Err(Failure::usage(format!("{site:?} is not a host name")));
        }
        Ok(Answers::ask(servers, |name| match run_on(ssh, home, name, site, "check --quiet") {
            Ok(output) => match output.stdout.lines().map(read_check_line).collect::<Option<Vec<_>>>() {
                Some(found) => Answer::Done(found),
                None => Answer::NotKnown(Reason::new(Cause::Net(outcome::Net::Unreadable), format!("{name} says something that this program does not read"))),
            },
            Err(failure) => outcome::failed(&failure),
        }))
    }
}

#[cfg(test)]
#[path = "owner_test.rs"]
mod tests;
