//! The owner's side of the access settings, for `azproxy access` and for AzWorkspace. The settings of a site are on its servers; this
//! computer keeps no copy, because they hold the keys of the site. A change reads the newest file of the servers, makes the next one, signs
//! it with the control key and gives it to each of them. A server that misses it takes it from a peer of the network.
//!
//! What this computer keeps is a note that a site has settings (`access/HOST.txt`: the mode, nothing secret; [`super::known`]). Before a version of
//! such a site goes to a server that has no settings for it, the settings go there ([`before_push`]): a site is never open for the time in between.

use azdrive_cli::tools::exit::{self, Failure};
use azul_crypto::{sig::SigningKeys, Rng};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{
    access::{self, Access, Mode, Settings},
    idp, mail, mail_tls,
    people::{self, People},
    token::Ring,
};
use crate::{limits::Limits, records::{ForServer, Refusal}, store::Store};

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

/// The file that follows `held` (or the first one of `site`) with `change`, for `servers`.
///
/// # Errors
///
/// The refusal of the settings or of the rotation; `access-none` for a rotation of a site without settings.
pub fn next(site: &str, servers: &[ForServer], held: Option<&Access>, change: &Change, now: u64, rng: &mut dyn Rng) -> Result<Access, Failure> {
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
    let sealed = Ring::new(held).and_then(|ring| super::token::invitation(&ring, member, days * 86_400, now)).map_err(|why| Failure::new(exit::FAILED, "access-invite", why))?;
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
        found.push((Part::Mail, of(mail::probe(server, &|| mail_tls(&server.host)).map_err(|fault| fault.to_string()))));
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
    let own = crate::serverlist::here(proxy)?;
    servers.retain(|server| server.id != own.id);
    servers.push(own);
    let text = access::sign(&next(site, &servers, held.as_ref(), change, now, rng)?, keys, now, rng).map_err(refused)?;
    access::accept(proxy, &text, access::From::Owner(&Limits::default()), now)
}

#[cfg(feature = "install")]
pub(crate) use remote::{hand_one, id_of, run_command};
#[cfg(feature = "install")]
pub use remote::{before_push, change, check_on, give, leaves, read, sign_in_first, strangers_on, Asks, Given, Holding, Read, Report, Trust};

#[cfg(feature = "install")]
mod remote {
    use std::{
        io::Write,
        net::{IpAddr, SocketAddr},
    };

    use azdrive_cli::tools::{
        exit::{self, Failure},
        perm,
    };
    use azlin_sdt::{access::Access as Rule, text::hex};
    use azul_crypto::{hash::blake3_256, Rng};
    use azworkspace_core::{
        ssh::{Output, SshTransport, Target},
        stalwart_plan::sh_quote,
    };
    use zeroize::Zeroizing;

    use super::{next, read_check_line, refused, Change, Found, Part};
    use crate::{
        home::{split_login, Home},
        machines::{networks_of, networks_shown},
        outcome::{self, Answer, Answers, Cause, End, Reason},
        records::fingerprint,
        serverlist::for_servers,
        remote::{script_failure, trust_host, Remote, SCRIPT_SECONDS},
        visitor::{
            access::{self, Access, Mode},
            command::RAW_HEADER,
            known::{self, Known, Server},
            stranger::Asked,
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
        /// The fingerprints that the file names and that no server of this computer has: another computer of the owner put them there.
        pub unknown: Vec<String>,
    }

    /// What a change did.
    #[derive(Debug)]
    pub struct Report {
        pub access: Access,
        /// Which servers took it: a row for each that was named, and for each that the file names besides. At least one has it, or may have it.
        /// One that does not takes it from a peer of its network.
        pub answers: Answers<()>,
        /// The fingerprints of servers that had the settings before and get none any more: they said that they do not have the site, or the owner
        /// took them out of this computer. They know the keys and the passwords until the owner signs everybody out and changes the passwords.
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
        azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&known::file(home, site))).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))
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

    /// Notes on this computer that a site has settings, so that a deploy from here knows it. Only settings that say so make it a site for
    /// everybody again: servers that have none may have lost them.
    fn note(home: &Home, site: &str, held: Option<&Access>) -> Result<(), Failure> {
        match held.map(|held| held.settings.mode) {
            None => Ok(()),
            Some(Mode::Anonymous) => known::note(home, site, &Known::Out),
            Some(mode) => known::note(home, site, &Known::Closed(mode)),
        }
    }

    fn note_if_newer(home: &Home, site: &str, access: &Access) -> Result<(), Failure> {
        let family = access.family();
        if access.serial > known::newest(home, site, &family)? { known::note_newest(home, site, &family, access.serial) } else { Ok(()) }
    }

    /// The servers of this computer that the file names and that are not among `asked`: the site is there too, whatever network was named.
    fn others(home: &Home, held: Option<&Access>, asked: &[String]) -> Vec<String> {
        let Some(held) = held else { return Vec::new() };
        // `names` is sorted.
        home.names().into_iter().filter(|name| !asked.contains(name)).filter(|name| id_of(home, name).is_ok_and(|id| held.names(&id))).collect()
    }

    /// Reads the settings of `site` on each of `servers`, and on the servers that the file of one of them names besides.
    ///
    /// # Errors
    ///
    /// A usage failure for a name that is no host; the failure of the last server when none of them answered.
    pub fn read(ssh: &dyn SshTransport, home: &Home, servers: &[String], site: &str, trust: Trust, now: u64) -> Result<Read, Failure> {
        let (read, last) = ask_all(ssh, home, servers, site, trust, now)?;
        match last {
            Some(failure) if read.servers.split().done.is_empty() => Err(failure),
            Some(_) | None => Ok(read),
        }
    }

    /// [`read`], with the last failure beside what was read: also when no server answered.
    fn ask_all(ssh: &dyn SshTransport, home: &Home, servers: &[String], site: &str, trust: Trust, now: u64) -> Result<(Read, Option<Failure>), Failure> {
        if !crate::store::valid_site_name(site) {
            return Err(Failure::usage(format!("{site:?} is not a host name")));
        }
        let (mut newest, mut old, mut last): (Option<Access>, Vec<String>, Option<Failure>) = (None, Vec::new(), None);
        let (mut names, mut rows): (Vec<String>, Vec<Answer<Holding>>) = (Vec::new(), Vec::new());
        let mut next = servers.to_vec();
        // Each answer may bring a newer file, and that one another server.
        while !next.is_empty() {
            for name in next {
                rows.push(match on_server(ssh, home, &name, site, trust, now) {
                    Ok((holding, held)) => {
                        if let Some(held) = held.filter(|held| newest.as_ref().is_none_or(|best| held.replaces(best))) {
                            newest = Some(held);
                        }
                        Answer::Done(holding)
                    }
                    Err(failure) => {
                        if failure.code == "access-old" {
                            old.push(name.clone());
                        }
                        let row = outcome::failed(&failure);
                        last = Some(failure);
                        row
                    }
                });
                names.push(name);
            }
            next = others(home, newest.as_ref(), &names);
        }
        let mut rows = rows.into_iter();
        let answers = Answers::ask(&names, |_| rows.next().unwrap_or_else(|| Answer::NotAsked(Reason::new(Cause::NotForIt, "it was not asked"))));
        let asked = names.iter().map(|name| id_of(home, name)).collect::<Result<Vec<_>, _>>()?;
        let removed = known::removed(home)?;
        let unknown: Vec<String> = newest.iter().flat_map(|held| &held.servers).map(|server| &server.id).filter(|id| !asked.contains(id) && !removed.contains(id)).cloned().collect();
        // That a site is closed is known from one server; that it is open, only when no other can say something newer.
        if newest.as_ref().is_some_and(|held| held.settings.mode != Mode::Anonymous) || (answers.all_done().is_some() && unknown.is_empty()) {
            note(home, site, newest.as_ref())?;
        }
        // A site that this computer gives new settings from scratch has a note that nobody needs to read.
        if let Some(held) = newest.as_ref().filter(|_| trust != Trust::Nothing) {
            note_if_newer(home, site, held)?;
        }
        Ok((Read { held: newest, servers: answers, old, unknown }, last))
    }

    /// The servers that did not say what they hold, each with why. A program from before the sign-in holds nothing, and is no such server.
    fn silent(read: &Read) -> Vec<String> {
        read.servers.rows().iter().filter(|(name, _)| !read.old.contains(name)).filter_map(|(name, holding)| Some(format!("{name} ({})", holding.trouble()?))).collect()
    }

    /// The words of a command line that name where `servers` are.
    fn place_of(home: &Home, servers: &[String]) -> String {
        match servers {
            [one] if networks_shown(home, one).is_empty() => format!("--proxy {one}"),
            _ => servers.first().and_then(|name| networks_shown(home, name).into_iter().next()).map_or_else(|| "--network NAME".to_string(), |network| format!("--network {network}")),
        }
    }

    /// Whether what was read is the newest that this computer has seen of these settings, or nobody can have the newer ones any more.
    ///
    /// # Errors
    ///
    /// `access-behind` (75) with the servers that did not say what they hold; the failures of the note.
    fn is_newest(home: &Home, site: &str, read: &Read, servers: &[String]) -> Result<(), Failure> {
        let Some(held) = &read.held else { return Ok(()) };
        if held.serial >= known::newest(home, site, &held.family())? {
            return Ok(());
        }
        let strangers = read.unknown.iter().map(|id| format!("{} (this computer does not know it)", id.get(..12).unwrap_or(id)));
        let gone = known::unheard(home)?.into_iter().map(|server| format!("{} (taken out of this computer without an answer)", server.name));
        let silent: Vec<String> = silent(read).into_iter().chain(strangers).chain(gone).collect();
        if silent.is_empty() { Ok(()) } else { Err(known::behind(site, &silent, &place_of(home, servers))) }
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

    /// Changes the settings of `site` on `servers`, the members of a network or the one server that has it, and on every other server that the
    /// file names: the people and the keys of a site are the same wherever it is. The ones that do not have the site are passed by; when none
    /// has it yet, all of them get the settings before its first version.
    ///
    /// # Errors
    ///
    /// The failures of [`read`] and of [`next`]. A site that has no settings on the servers that answered is not given first ones while a
    /// server does not answer (`access-unsure`): that one may hold some, and with them the keys of everybody who is signed in. Other settings are not
    /// made from ones that are older than what this computer has seen while a server is silent (`access-behind`). `access-not-given`
    /// when it is known of every server that it did not take them.
    #[allow(clippy::too_many_arguments)]
    pub fn change(ssh: &dyn SshTransport, home: &Home, servers: &[String], site: &str, change: &Change, trust: Trust, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Report, Failure> {
        let _alone = alone(home, site)?;
        let read = read(ssh, home, servers, site, trust, now)?;
        if let Some(name) = read.old.first() {
            return Err(too_old(name));
        }
        let silent = silent(&read);
        if read.held.is_none() && trust != Trust::Nothing && !silent.is_empty() {
            return Err(Failure { exit: exit::TRY_LATER, ..known::unsure(site, &silent, &[], &place_of(home, servers)) });
        }
        match change {
            // These never take the place of newer settings that a silent server holds ([`Access::serial`]).
            Change::SignOutAll | Change::Rotate => {}
            // The owner begins with new settings, so there are no older ones that these have to follow.
            Change::Settings(_) if trust == Trust::Nothing => {}
            Change::Settings(_) => is_newest(home, site, &read, servers)?,
        }
        // Whoever begins again does not wait for a server that gives no answer.
        let nobody = (trust == Trust::Nothing || read.servers.all_done().is_some()) && read.servers.split().done.iter().all(|(_, holding)| !holding.site);
        let mut names = Vec::new();
        let mut ids = Vec::new();
        // The rows of the servers that are not told: one that is silent and not in the file may have the site all the same.
        let mut not_told: Vec<(String, Answer<()>)> = Vec::new();
        for (name, holding) in read.servers.rows() {
            let id = id_of(home, name)?;
            let row: Answer<()> = match holding {
                Answer::Done(holding) | Answer::Partly { did: holding, .. } => {
                    if holding.site || nobody {
                        names.push(name.clone());
                        ids.push(id);
                    }
                    continue;
                }
                Answer::Refused(reason) => Answer::Refused(reason.clone()),
                Answer::Failed(reason) => Answer::Failed(reason.clone()),
                Answer::NoAnswer { sent, reason } => Answer::NoAnswer { sent: *sent, reason: reason.clone() },
                Answer::NotKnown(reason) => Answer::NotKnown(reason.clone()),
                Answer::NotAsked(reason) => Answer::NotAsked(reason.clone()),
            };
            // One that does not answer stays in the file when it was in it, so that it can take the new one from a peer.
            if read.held.as_ref().is_some_and(|held| held.names(&id)) {
                names.push(name.clone());
                ids.push(id);
            } else if trust != Trust::Nothing {
                not_told.push((name.clone(), row));
            }
        }
        // A server that another computer of the owner put there: it stays in the file, and takes the new one from the others.
        let unknown: Vec<String> = read.unknown.iter().take(access::MAX_SERVERS.saturating_sub(ids.len())).cloned().collect();
        ids.extend(unknown.iter().cloned());
        not_told.extend(unknown.iter().map(|id| {
            let label = id.get(..12).unwrap_or(id).to_string();
            (label, Answer::NotKnown(Reason::new(Cause::Stranger, "the settings name this server and this computer does not know it: it takes the new ones from the others")))
        }));
        let before = read.held.as_ref().map(|held| held.servers.as_slice()).unwrap_or_default();
        let access = next(site, &for_servers(home, &ids, before)?, read.held.as_ref(), change, now, rng)?;
        let left = before.iter().map(|server| &server.id).filter(|id| !ids.contains(id)).cloned().collect();
        let text = access::sign(&access, &home.control_keys(false)?.keys, now, rng).map_err(refused)?;
        // Noted before the first server is told: a command that is cut off may have changed one.
        let family = access.family();
        let before = if trust == Trust::Nothing { None } else { Some(known::newest(home, site, &family)?) };
        match before {
            Some(_) => note_if_newer(home, site, &access)?,
            None => known::begin_newest(home, site, &family, access.serial)?,
        }
        let answers = match outcome::somebody(hand_out(ssh, home, &names, &text, rng, err), "access-not-given", "the settings") {
            Ok(answers) => answers,
            Err(failure) => {
                // It is known of every server that it has them not.
                known::note_newest(home, site, &family, before.unwrap_or(0))?;
                return Err(failure);
            }
        };
        let mut told = answers.rows().iter().map(|(_, answer)| answer.clone()).chain(not_told.iter().map(|(_, answer)| answer.clone()));
        let labels: Vec<&str> = names.iter().map(String::as_str).chain(not_told.iter().map(|(name, _)| name.as_str())).collect();
        let answers = Answers::ask(&labels, |_| told.next().unwrap_or_else(|| Answer::NotAsked(Reason::new(Cause::NotForIt, "it was not asked"))));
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
        /// No server that answered has settings of the site, or this computer knows that it is closed and they only have that it is open to
        /// everybody; the ones that did not answer, each with why.
        NoSettings { silent: Vec<String> },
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
    /// Settings that this computer cannot read, `access-behind` when a silent server may have newer ones, and `access-not-given` when the new server did not say that it took them: the site must not go there then.
    #[allow(clippy::too_many_arguments)]
    pub fn give(ssh: &dyn SshTransport, home: &Home, from: &[String], new: &str, site: &str, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Given, Failure> {
        let _alone = alone(home, site)?;
        let (read, last) = ask_all(ssh, home, from, site, Trust::Own, now)?;
        let silent = silent(&read);
        let Some(held) = read.held.clone() else {
            return match last {
                // It has some that this computer cannot read.
                Some(failure) if failure.code.starts_with("access-") && failure.code != "access-old" => Err(failure),
                Some(_) | None => Ok(Given::NoSettings { silent }),
            };
        };
        // A server that was off when the site was closed has it open still, and the one that knows better is silent.
        if held.settings.mode == Mode::Anonymous && !silent.is_empty() && matches!(known::of(home, site)?, Some(Known::Closed(_))) {
            return Ok(Given::NoSettings { silent });
        }
        // The new server would let in who was taken off since, until the one that knows is back.
        is_newest(home, site, &read, from)?;
        let before: Vec<String> = read.servers.rows().iter().map(|(name, _)| name).filter(|name| *name != new).cloned().collect();
        let id = id_of(home, new)?;
        let mut ids: Vec<String> = held.servers.iter().map(|server| server.id.clone()).collect();
        if !ids.contains(&id) {
            ids.push(id);
        }
        let access = held.for_servers(for_servers(home, &ids, &held.servers)?, now);
        let text = access::sign(&access, &home.control_keys(false)?.keys, now, rng).map_err(refused)?;
        outcome::one(hand_one(ssh, home, new, &text, rng, err))
            .map_err(|failure| Failure::new(exit::REFUSED, "access-not-given", format!("{site} asks its visitors to sign in, and {new} did not say that it took the settings, so the site does not go there: {}", failure.message)))?;
        note(home, site, Some(&access))?;
        note_if_newer(home, site, &access)?;
        Ok(Given::Has { serial: access.serial, others: hand_out(ssh, home, &before, &text, rng, err) })
    }

    /// Before a version of `site` goes to the server `name`: a site that asks its visitors to sign in is on no server before its settings are.
    /// This computer knows such a site by its note ([`known`]). Without one (another computer of the owner made the settings) every other server
    /// of this computer is asked, the first time that the site goes to `name`.
    ///
    /// # Errors
    ///
    /// The failure of `name` when it does not answer: nothing goes there. `access-missing` when settings are known and `name` cannot get them, and
    /// `access-unsure` when nobody who answered has the site and one that may have it with settings is silent, or was taken out of this computer
    /// without a word: the site would be open to everybody.
    pub fn before_push(ssh: &dyn SshTransport, home: &Home, name: &str, site: &str, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<(), Failure> {
        let known = known::of(home, site)?;
        let mut members: Vec<String> = Vec::new();
        for network in networks_of(home, name)? {
            for member in home.network(&network)?.members {
                if member != name && !members.contains(&member) {
                    members.push(member);
                }
            }
        }
        let outside: Vec<String> = home.names().into_iter().filter(|other| other != name && !members.contains(other)).collect();
        let gone = known::unheard(home)?;
        let closed = match &known {
            Some(Known::Closed(mode)) => Some(*mode),
            // Nobody but `name` can know more.
            Some(Known::Out) | None if members.is_empty() && outside.is_empty() && gone.is_empty() => return Ok(()),
            Some(Known::Out | Known::Waits(_)) | None => None,
        };
        let mut old = false;
        match on_server(ssh, home, name, site, Trust::Own, now) {
            Ok((holding, _)) if holding.serial > 0 => return Ok(()),
            // It is there, and nobody knows of settings: every visitor sees it already.
            Ok((holding, _)) if holding.site && closed.is_none() => return Ok(()),
            Ok(_) => {}
            Err(failure) if failure.code == "access-old" => old = true,
            // It holds some that this computer cannot read (an earlier control key signed them, or they are damaged): the site is not open there.
            Err(failure) if failure.code.starts_with("access-") => return Ok(()),
            // It says nothing, so nothing goes there, and no other server has to say something about the site.
            Err(failure) => return Err(failure),
        }
        // A server of a network is not changed alone.
        let place = networks_of(home, name)?.into_iter().next().filter(|_| !members.is_empty()).map_or_else(|| format!("--proxy {name}"), |network| format!("--network {network}"));
        let missing = |mode: Mode| {
            Failure::new(
                exit::REFUSED,
                "access-missing",
                format!("{site} asks its visitors to sign in (mode {}), and {name} has no settings for it: it would be open to everybody. Set them first: azproxy access set --site {site} {place} < FILE. For a site that everybody may see, set {{\"mode\":\"anonymous\"}}", mode.word()),
            )
        };
        if let Some(mode) = closed {
            if old {
                return Err(too_old(name));
            }
            return if members.is_empty() { Err(missing(mode)) } else { settings_first(ssh, home, &members, name, site, &place, now, rng, err, &missing(mode)) };
        }
        let mut open = false;
        let mut silent: Vec<(Server, String)> = Vec::new();
        for other in members.iter().chain(&outside) {
            match on_server(ssh, home, other, site, Trust::Own, now) {
                Ok((_, Some(held))) => match held.settings.mode {
                    Mode::Anonymous if !members.contains(other) => open = true,
                    _ if old => return Err(too_old(name)),
                    mode if members.contains(other) => return settings_first(ssh, home, &members, name, site, &place, now, rng, err, &missing(mode)),
                    // On a server of no network of `name`: its people and its keys go to another one only by a word of the owner.
                    mode => return Err(missing(mode)),
                },
                Ok((holding, None)) => open |= holding.site,
                // An older program has no settings to give.
                Err(failure) if failure.code == "access-old" => {}
                // It has some that this computer cannot read: they are not passed over.
                Err(failure) if failure.code.starts_with("access-") => return Err(failure),
                Err(failure) => silent.push((Server { id: id_of(home, other)?, name: other.clone() }, failure.message)),
            }
        }
        if open || (silent.is_empty() && gone.is_empty() && !matches!(known, Some(Known::Waits(_)))) {
            return Ok(());
        }
        // Who may have the site with settings that nobody else knows. A site that went out from here before is somewhere, and no server that
        // answered has it. One that this computer does not know can be on a server of the network.
        let waits = |id: &str| match &known {
            Some(Known::Waits(servers)) => servers.iter().any(|server| server.id == id),
            Some(Known::Closed(_) | Known::Out) | None => false,
        };
        let went_out = known == Some(Known::Out);
        let (mute, idle): (Vec<_>, Vec<_>) = silent.into_iter().partition(|(server, _)| went_out || members.contains(&server.name) || waits(&server.id));
        let (mut lost, before): (Vec<Server>, Vec<Server>) = gone.into_iter().partition(|server| went_out || waits(&server.id));
        if let Some(Known::Waits(servers)) = &known {
            // One whose record is not here any more is asked by nobody.
            let here = home.names().iter().map(|name| id_of(home, name)).collect::<Result<Vec<_>, _>>()?;
            lost.extend(servers.iter().filter(|server| !here.contains(&server.id) && !lost.contains(server)).cloned().collect::<Vec<_>>());
        }
        if mute.is_empty() && lost.is_empty() {
            let who: Vec<&str> = idle.iter().map(|(server, _)| server).chain(&before).map(|server| server.name.as_str()).collect();
            if !who.is_empty() {
                // drop: a reader that went away ends no command that is under way
                let _ = writeln!(err, "azproxy: this computer has never put {site} on a server, and {} did not say whether it is there with settings that ask its visitors to sign in. On {name} everybody sees it", who.join(", "));
            }
            return Ok(());
        }
        known::note(home, site, &Known::Waits(mute.iter().map(|(server, _)| server).chain(&lost).cloned().collect()))?;
        let mute: Vec<String> = mute.iter().map(|(server, why)| format!("{} ({why})", server.name)).collect();
        Err(known::unsure(site, &mute, &lost, &place))
    }

    /// [`give`] for a deploy: the site has settings on one of `others`, so it goes to `name` only when they are there.
    #[allow(clippy::too_many_arguments)]
    fn settings_first(ssh: &dyn SshTransport, home: &Home, others: &[String], name: &str, site: &str, place: &str, now: u64, rng: &mut dyn Rng, err: &mut dyn Write, missing: &Failure) -> Result<(), Failure> {
        match give(ssh, home, others, name, site, now, rng, err)? {
            // The servers that had them lost them.
            Given::NoSettings { silent } if silent.is_empty() => Err(missing.clone()),
            Given::NoSettings { silent } => Err(known::unsure(site, &silent, &[], place)),
            Given::Has { others, .. } => {
                // A deploy asks the servers of a network one by one, so one of them may be a server that has the settings and not the site yet.
                outcome::say_troubles(&others, err);
                Ok(())
            }
        }
    }

    /// The server `name` is taken out of this computer: what it knows of its sites that nobody else may know is noted first ([`known::leaves`]).
    /// With [`Asks::Nothing`] the owner said that it is not asked, as for a machine that is gone.
    ///
    /// # Errors
    ///
    /// The failures of [`known::leaves`], and of the record.
    pub fn leaves(ssh: &dyn SshTransport, home: &Home, name: &str, asks: Asks) -> Result<(), Failure> {
        let gone = Server { id: id_of(home, name)?, name: name.to_string() };
        let said = match asks {
            Asks::Nothing => None,
            Asks::Sites => crate::sitelist::listing_of(ssh, home, &[name.to_string()], None).proxies.into_iter().next().and_then(|one| one.sites.ok()),
        };
        let closed: Option<Vec<(String, Option<Mode>)>> = said.map(|rows| {
            let settings = rows.into_iter().filter_map(|row| Some((row.host, Mode::from_word(&row.services.access?.note))));
            settings.filter(|(_, mode)| *mode != Some(Mode::Anonymous)).collect()
        });
        known::leaves(home, &gone, closed.as_deref())
    }

    /// Whether a server that is taken out is asked for its sites.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Asks {
        Sites,
        Nothing,
    }

    /// Before a version that closes paths (`access` of its `azproxy.json`) goes to the server `name`: a site without a sign-in gets the one that the
    /// version asks for, when that one needs no more than its name, and every other version waits for `azproxy access set`. A server keeps the paths
    /// closed by itself in any case; without this nobody would get in. `hosts` are the ones of the version: a sign-in at one of them is enough.
    ///
    /// # Errors
    ///
    /// `access-missing` when the owner has to make the sign-in first, `access-other` when the site has another one than the version asks for, and the
    /// failures of [`read`] and [`change`].
    #[allow(clippy::too_many_arguments)]
    pub fn sign_in_first(ssh: &dyn SshTransport, home: &Home, name: &str, site: &str, hosts: &[String], rule: &Rule, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<(), Failure> {
        let network = networks_of(home, name)?.into_iter().next();
        let (servers, place) = match &network {
            Some(network) => (home.network(network)?.members, format!("--network {network}")),
            None => (vec![name.to_string()], format!("--proxy {name}")),
        };
        let mut own = None;
        for host in std::iter::once(site).chain(hosts.iter().map(String::as_str).filter(|host| *host != site)) {
            let held = read(ssh, home, &servers, host, Trust::Own, now)?.held.map(|held| held.settings.mode);
            if held == Some(rule.mode) {
                return Ok(());
            }
            if host == site {
                own = held;
            }
        }
        let paths = rule.require.join(", ");
        let word = rule.mode.word();
        let make = format!("azproxy access set --site {site} {place} < FILE");
        match (own, rule.mode) {
            (Some(other), _) => Err(Failure::new(
                exit::REFUSED,
                "access-other",
                format!("this version lets a visitor in at {paths} only with the sign-in {word}, and {site} has the one of {}: nobody would get in. Say the same in both: access in azproxy.json, or {make}", other.word()),
            )),
            (None, Mode::Passkeys) => {
                let settings = serde_json::json!({ "mode": word, "require": rule.require });
                let report = change(ssh, home, &servers, site, &Change::Settings(settings), Trust::Own, now, rng, err)?;
                outcome::say_troubles(&report.answers, err);
                // drop: a reader that went away ends no command that is under way
                let _ = if report.answers.end() == End::Done {
                    writeln!(err, "{site} has a sign-in with passkeys now, as this version asks for at {paths}. Nobody has an account yet: azproxy access invite --site {site} {place}")
                } else {
                    writeln!(err, "{site} has no sign-in on the servers above, and nobody gets {paths} there: {make}")
                };
                Ok(())
            }
            (None, Mode::Idp | Mode::Team | Mode::Keys | Mode::Users | Mode::Anonymous) => {
                Err(Failure::new(exit::REFUSED, "access-missing", format!("this version lets a visitor in at {paths} only with the sign-in {word}, and {site} has none yet. Make it first: {make}")))
            }
        }
    }

    /// Asks each of `servers` what a visitor of `site` gets who has not signed in ([`super::super::stranger`]).
    ///
    /// # Errors
    ///
    /// A usage failure for a name that is no host.
    pub fn strangers_on(ssh: &dyn SshTransport, home: &Home, servers: &[String], site: &str) -> Result<Answers<Vec<Asked>>, Failure> {
        if !crate::store::valid_site_name(site) {
            return Err(Failure::usage(format!("{site:?} is not a host name")));
        }
        let ask = |name: &str| -> Result<Output, Failure> {
            let record = home.record(name)?;
            let bind: IpAddr = record.bind.parse().map_err(|_| Failure::config("record", format!("the record of {name} has no IP address: {}", record.bind)))?;
            run_on(ssh, home, name, site, &format!("visitor --at {}", sh_quote(&SocketAddr::new(bind, record.port).to_string())))
        };
        Ok(Answers::ask(servers, |name| match ask(name) {
            Ok(output) => match output.stdout.lines().map(Asked::read).collect::<Option<Vec<_>>>().filter(|asked| !asked.is_empty()) {
                Some(asked) => Answer::Done(asked),
                None => Answer::NotKnown(Reason::new(Cause::Net(outcome::Net::Unreadable), format!("{name} says something that this program does not read"))),
            },
            Err(failure) => outcome::failed(&failure),
        }))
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
