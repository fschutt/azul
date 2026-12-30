//! The real seam of the pages: the machines of a Pages network through the library of azproxy (`azproxy::cli::run`), in this
//! process, as [`crate::ws_connect_real`] does it for "Connect". A call is the command a terminal types for the same
//! ([`azworkspace_core::pages_net`] makes its words), so the window and the command line never differ.
//!
//! The networks are azproxy's own: the lists of the proxy records of this computer, in its home. A network of the workspace is
//! made to match there (`network create | move | remove`); a member that azproxy has no record of (it was not installed from this
//! computer) is a machine that missed the call. What a call for a network did on each machine is a row for each of them
//! ([`azproxy::outcome::Heard`]), and never read from the text. The keys that sign (the owner key of a folder that is packed, the control
//! key of the records) are azproxy's, in the keyring of its own service; the owner key is made with the
//! first website of a network ([`AzproxyPages::keychain_to_pack`]), no other key here. Every call blocks: only a job makes it.

use std::{
    collections::BTreeSet,
    net::IpAddr,
    path::{Path, PathBuf},
};

use azproxy::{
    outcome::{Answer, Cause, Left, Sent},
    package::{
        project::{self, Look, NotBuilt, Says, SetupValues, ToBuild, Wanted},
        recognise::{Output, Project, Recognised},
        workflow::{self, NoWorkflow},
    },
    service_state::{ServiceState, Services, Word},
};
use azlin_sdt::workflow::Cannot;
use azworkspace_core::{
    connect::{NO_OWNER_KEY, OWN_PAIR},
    networks::{self, Learned, MemberChange, NetworkKind, NetworkSync},
    new_site::{DomainLook, MadePassword, MadeSite, MakePlan, MakeSecrets, MakeStep, OrderEnd, OrderWait, PasswordPlan, SiteBinding, SiteFiles},
    page_file::{PageFile, PushPlan, PushStep},
    pages_approve::ApprovePlan,
    pages_standing::{AskAgainPlan, StandingRead, StandingSite},
    pages_backend::{Delivery, PagesBackend, PagesError, PreviewLink, ProxySite, SiteReport, Synced},
    pages_net::{DeployPlan, DeploySource, FolderLook, FolderSetup, FolderSite, MemoryPlan, ModePlan, OutputFolder, PageTrouble, PinPlan, PreviewPlan, RolloutPlan, SitePages, SitePlan, Smaller, WorkflowFile, WorkflowPlan},
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
    words::Words,
};
use azproxy::{
    firstrun::{Do, For, Silence, Stage, Why},
    firstrun_order::{check_values, new_password, BadSetup, End},
};
use serde_json::Value;

use crate::ws_connect_real::{notes_of, said_of, AzproxyConnect, Ran, LATER};

/// The words for a `setup.json` that the setup of its site does not take.
fn bad_setup(bad: &BadSetup) -> Words {
    match bad {
        BadSetup::NoJson { .. } | BadSetup::NoNames => Words::new("azworkspace-newsite-setup-broken"),
        BadSetup::Password => Words::new("azworkspace-newsite-setup-password"),
        BadSetup::Database => Words::new("azworkspace-newsite-setup-value").arg("name", "database"),
        BadSetup::List(name) | BadSetup::Kind(name) | BadSetup::NotTaken { name, .. } => Words::new("azworkspace-newsite-setup-value").arg("name", name),
    }
}

/// The words for a website whose pages nobody made yet: what the person does next.
fn not_built_words(not: &NotBuilt) -> Words {
    match &not.by {
        ToBuild::One(build) => Words::new("azworkspace-pages-deploy-not-built-one").arg("build", build),
        ToBuild::Two { install, build } => Words::new("azworkspace-pages-deploy-not-built-two").arg("install", install).arg("build", build),
        ToBuild::Unsaid => Words::new("azworkspace-pages-deploy-not-built"),
    }
}

/// The words for a project that gets no workflow.
fn no_workflow(why: &Cannot) -> PagesError {
    let words = match why {
        Cannot::NoTool { program, .. } | Cannot::NoInstaller(program) => Words::new("azworkspace-pages-workflow-no-program").arg("program", *program),
        Cannot::NoCommand(framework) => Words::new("azworkspace-pages-workflow-no-command").arg("name", framework.name()),
        Cannot::NoList { file, .. } => Words::new("azworkspace-pages-workflow-no-list").arg("file", *file),
        Cannot::SeveralLocks(files) => Words::new("azworkspace-pages-workflow-locks").arg("files", files.join(", ")),
        Cannot::NoRepository => Words::new("azworkspace-pages-workflow-no-repository"),
        Cannot::NoBranch => Words::new("azworkspace-pages-workflow-no-branch"),
        Cannot::BranchNotRead => Words::new("azworkspace-pages-workflow-branch-not-read"),
        Cannot::Name(name) => Words::new("azworkspace-pages-workflow-name").arg("name", name),
        Cannot::IsThere(path) => Words::new("azworkspace-pages-workflow-there").arg("file", path.display().to_string()),
        Cannot::Disk { .. } => return PagesError::Failed(why.text()),
    };
    PagesError::Refused(words)
}

/// The most networks that are read.
const MAX_NETWORKS: usize = 64;

/// The status of a command of azproxy when a server did not answer, or it is not known what came of it.
const TRY_LATER: i32 = azproxy::outcome::End::NotKnown.code();

/// The status of a command of azproxy that was refused and changed nothing.
const REFUSED: i32 = 2;

/// The most sites of one network that are read.
const MAX_SITES: usize = 1000;

/// The most machines of one network that are read (azproxy holds at most 15).
const MAX_PROXIES: usize = 64;

/// The most versions of one site on one machine that are read.
const MAX_VERSIONS: usize = 256;

/// The most previews of one site on one machine that are read (azproxy holds at most 8).
const MAX_PREVIEWS: usize = 16;

/// azproxy in this process, for the pages.
pub(crate) struct AzproxyPages {
    azproxy: AzproxyConnect,
}

impl AzproxyPages {
    /// The pages through `azproxy`: its home, its ssh folder and the keyring of its keys, as [`AzproxyConnect`] has them.
    pub(crate) fn new(azproxy: AzproxyConnect) -> AzproxyPages {
        AzproxyPages { azproxy }
    }

    fn keychain(&self) -> Result<azproxy::keychain::Keychain, PagesError> {
        self.azproxy.keychain().map_err(PagesError::Refused)
    }

    /// The keychain with an owner key that is made now, in the keyring and never in a file.
    fn with_new_key(&self) -> Result<azproxy::keychain::Keychain, PagesError> {
        let keychain = self.keychain()?;
        let home = self.azproxy.home().ok_or_else(|| PagesError::Failed("azproxy has no home folder".to_string()))?;
        keychain.make_owner_key(&home).map_err(|failure| PagesError::Refused(Words::new("azworkspace-pages-backend-key-failed").arg("why", failure.message)))?;
        Ok(keychain)
    }

    /// The keychain of a call that packs a folder: it signs with the owner key. With the first website the key is made. Where websites
    /// are, or may be, their key is on another computer: a second one would not change them, and it would stand in the way of the right one.
    fn keychain_to_pack(&self) -> Result<azproxy::keychain::Keychain, PagesError> {
        let failed = |why: String| Words::new("azworkspace-pages-backend-key-failed").arg("why", why);
        match self.azproxy.keychain_with_key(&failed) {
            Ok(keychain) => Ok(keychain),
            Err(words) if words.key == NO_OWNER_KEY => match self.websites()? {
                Websites::NoneYet => self.with_new_key(),
                Websites::There | Websites::NotSaid => Err(PagesError::Refused(words)),
            },
            Err(words) => Err(PagesError::Refused(words)),
        }
    }

    /// Makes the folder `own` of a person ready to be the site at `host`. `sites` holds what this program made for the sites before.
    fn take_folder(&self, own: &Path, host: &str, sites: &Path) -> Result<(), PagesError> {
        if self.azproxy.holds_the_home(own) {
            return Err(PagesError::Failed(format!("{}: not the folder of a site", own.display())));
        }
        let limits = azproxy::limits::Limits::default().sdt;
        // several addresses are the choice of a person
        let hosts = project::hosts(own, &limits).map_err(|failure| PagesError::Failed(failure.message))?;
        if let ([first, _, ..], false) = (hosts.as_slice(), hosts.iter().any(|named| named == host)) {
            return Err(PagesError::Refused(Words::new("azworkspace-newsite-folder-other").arg("host", first)));
        }
        // a later try without the folder does not take this file for the one of its own app. An earlier try may have made the folder itself.
        let fetched = sites.join(host);
        if !is_same_folder(own, &fetched) {
            gone(&fetched.join("setup.json"))?;
        }
        std::fs::create_dir_all(sites).map_err(|error| PagesError::Failed(format!("{}: {error}", sites.display())))?;
        project::set_host(own, host, &limits).map_err(|failure| PagesError::Failed(failure.message))
    }

    /// The values of the setup of `plan`: what the form says, over what its folder says already. A value that the step of the site does not
    /// take is said here: it would be refused at the end, when the site has its version and its database.
    fn setup_of(plan: &MakePlan) -> Result<String, PagesError> {
        let folder = match &plan.files {
            SiteFiles::Fetched => return Ok(plan.setup_json()),
            SiteFiles::Folder(own) => Path::new(own),
        };
        let refused = |bad: &BadSetup| PagesError::Refused(bad_setup(bad));
        let values = match project::setup_text(folder).map_err(|failure| PagesError::Failed(failure.message))? {
            Some(own) => plan.setup_json_over(&own).ok_or_else(|| refused(&BadSetup::NoNames))?,
            None => plan.setup_json(),
        };
        let step = project::setup_step(folder, &azproxy::limits::Limits::default().sdt).map_err(|failure| PagesError::Failed(failure.message))?;
        if let Some(step) = step {
            check_values(values.as_bytes(), &step).map_err(|bad| refused(&bad))?;
        }
        Ok(values)
    }

    /// A strong password, made here.
    fn password(&self) -> Result<Secret, PagesError> {
        let text = new_password().map_err(|failure| PagesError::Failed(failure.message))?;
        Ok(Secret::new(&text))
    }

    /// Whether a server of any network has a website: the owner key is one for all of them.
    fn websites(&self) -> Result<Websites, PagesError> {
        let home = self.azproxy.home().ok_or_else(|| PagesError::Failed("azproxy has no home folder".to_string()))?;
        if !azproxy::networks::cannot_be_asked(&home).map_err(|failure| PagesError::Failed(failure.message))?.is_empty() {
            return Ok(Websites::NotSaid);
        }
        self.of_a_list(&SitePlan::list_all_json_args(), websites_of)
    }

    /// What `read` finds in the list of the sites of `network`.
    fn of_the_list<T>(&self, network: &str, read: impl Fn(&[u8]) -> Result<T, PagesError>) -> Result<T, PagesError> {
        self.of_a_list(&SitePlan::list_json_args(network), read)
    }

    fn of_a_list<T>(&self, args: &[String], read: impl Fn(&[u8]) -> Result<T, PagesError>) -> Result<T, PagesError> {
        let ran = self.azproxy.run(self.keychain()?, args, None);
        match read(&ran.out) {
            Ok(found) => Ok(found),
            Err(_) if ran.status == TRY_LATER => Err(PagesError::Unreachable),
            Err(_) if ran.status != 0 => Err(PagesError::Failed(ran.why)),
            Err(error) => Err(error),
        }
    }

    /// The members of the network `name`, as azproxy keeps them.
    fn members(&self, name: &str) -> Result<Vec<String>, PagesError> {
        let home = self.azproxy.home().ok_or_else(|| PagesError::Failed("azproxy has no home folder".to_string()))?;
        let network = home.network(name).map_err(|failure| PagesError::Failed(failure.message))?;
        Ok(network.members)
    }

    /// Runs a call for every machine of `network` and says which machines took it.
    fn for_network(&self, network: &str, args: &[String], keychain: azproxy::keychain::Keychain) -> Result<(Delivery, Ran), PagesError> {
        let members = self.members(network)?;
        let ran = self.azproxy.run(keychain, args, None);
        let delivery = delivery_of(&ran, &members)?;
        Ok((delivery, ran))
    }
}

/// Whether a server of `network` knows its last change, as azproxy notes it in its home.
pub(crate) fn sent_of(home: &azproxy::home::Home, network: &str) -> Result<networks::Sent, azproxy::Failure> {
    use azproxy::serverlist::Change;
    Ok(match azproxy::serverlist::last_change(home, network)? {
        Change::OnServers => networks::Sent::Yes,
        Change::HereOnly => networks::Sent::NotYet(networks::NotYet::Other),
    })
}

/// What azproxy said, for a sentence: the last line of what it wrote, or why it ended.
fn said(ran: &Ran) -> String {
    let text = String::from_utf8_lossy(&ran.out);
    let last = text.lines().rev().map(str::trim).find(|line| !line.is_empty() && !line.starts_with("Next: "));
    let why = last.filter(|_| ran.why.starts_with("exit ")).unwrap_or(&ran.why);
    why.chars().take(300).collect()
}

/// Whether both paths lead to one folder. A path that leads nowhere is not the same as any other.
fn is_same_folder(one: &Path, other: &Path) -> bool {
    match (one.canonicalize(), other.canonicalize()) {
        (Ok(one), Ok(other)) => one == other,
        (Ok(_) | Err(_), Err(_)) | (Err(_), Ok(_)) => false,
    }
}

/// Whether two texts of `setup.json` need the same files in the package: the language and the kind of the database decide.
pub(crate) fn same_parts(one: &str, other: &str) -> bool {
    let parts = |text: &str| serde_json::from_str::<Value>(text).ok().map(|value| (value.get("language").cloned(), value.get("database").cloned()));
    parts(one).is_some_and(|one| Some(one) == parts(other))
}

/// What `azproxy site setup --json` and `azproxy site password --json` answered: how the order ended, or the words of its failure.
pub(crate) fn order_end(ran: &Ran, host: &str, what: Do) -> Result<OrderEnd, PagesError> {
    let Some(end) = End::read(&String::from_utf8_lossy(&ran.out), host, what) else {
        // It ended before the order was given.
        return Err(if ran.status == TRY_LATER { PagesError::Unreachable } else { PagesError::Failed(said(ran)) });
    };
    let failed = |why: &str| PagesError::Refused(Words::new("azworkspace-newsite-setup-failed").arg("why", why));
    match end.stage {
        Stage::Done => Ok(OrderEnd::Done),
        Stage::WasThere => Ok(OrderEnd::WasThere),
        Stage::Runs => Ok(OrderEnd::Runs),
        Stage::Waits(For::Database) => Ok(OrderEnd::Waits(OrderWait::Database)),
        Stage::Waits(For::Order | For::Delivery | For::Version | For::Runner | For::OtherServer) => Ok(OrderEnd::Waits(OrderWait::Server)),
        Stage::Waits(For::Look) => Ok(OrderEnd::Waits(OrderWait::Answer)),
        Stage::NoAnswer(Silence::MaybeDone) => Ok(OrderEnd::NoAnswer),
        Stage::NoAnswer(Silence::NotSent) => Err(PagesError::Unreachable),
        Stage::NotKnown => Ok(OrderEnd::NotKnown),
        Stage::Refused(Why::Step | Why::Call | Why::Seal) => Err(failed(if end.said.is_empty() { azproxy::firstrun_order::sentence(what, end.stage) } else { &end.said })),
        Stage::Refused(Why::Foreign) => Err(PagesError::Refused(Words::new("azworkspace-newsite-setup-foreign"))),
        Stage::Refused(Why::TooOld) => Err(PagesError::Refused(Words::new("azworkspace-newsite-setup-too-old"))),
        Stage::Refused(Why::NoStep) => Err(PagesError::Refused(Words::new("azworkspace-newsite-setup-no-step"))),
    }
}

/// Takes a file away; one that is not there is as wanted.
fn gone(path: &Path) -> Result<(), PagesError> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(PagesError::Failed(format!("{}: {error}", path.display()))),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// The addresses of a server of a site, as far as this computer knows them.
pub(crate) enum ServerAt {
    Known(Vec<IpAddr>),
    NotKnown,
}

/// Where the domain of a site leads: `found` is what DNS says of it.
pub(crate) fn domain_look(found: &Result<Vec<IpAddr>, String>, servers: &[ServerAt]) -> DomainLook {
    let is_here = |address: &IpAddr| servers.iter().any(|server| matches!(server, ServerAt::Known(all) if all.contains(address)));
    match found {
        Err(_) => DomainLook::NotFound,
        Ok(found) if found.is_empty() => DomainLook::NotFound,
        Ok(found) if found.iter().any(is_here) => DomainLook::Here,
        // It may lead to the one whose address is not known.
        Ok(_) if servers.is_empty() || servers.iter().any(|server| matches!(server, ServerAt::NotKnown)) => DomainLook::NotLooked,
        Ok(found) => DomainLook::Elsewhere(found.iter().take(4).map(ToString::to_string).collect()),
    }
}

/// The same for a domain that leads here, with what the servers said of its certificate (`listing`: the JSON of `azproxy site list`). A server
/// that said nothing is no reason to say that there is none.
pub(crate) fn with_certificate(domain: DomainLook, listing: &[u8], servers: &[String], host: &str) -> DomainLook {
    let said: Vec<Option<(String, bool)>> = servers.iter().map(|server| said_of(listing, server, host)).collect();
    let is_missing = |said: &Option<(String, bool)>| said.as_ref().is_some_and(|(state, _)| state == "none" || state == OWN_PAIR);
    match domain {
        DomainLook::Here if !said.is_empty() && said.iter().all(is_missing) => DomainLook::NoCertificate,
        DomainLook::Here | DomainLook::NoCertificate | DomainLook::Elsewhere(_) | DomainLook::NotFound | DomainLook::NotLooked => domain,
    }
}

/// Which servers took the call that `ran` was, from the rows of its servers. One of `members` that has no row was not asked and missed it;
/// a row of a server that is not among them counts as well. A call that no machine took is [`PagesError::Unreachable`] when none was
/// reached; one that failed, before it reached a machine or beside what they all did, is [`PagesError::Failed`], with what azproxy said.
pub(crate) fn delivery_of(ran: &Ran, members: &[String]) -> Result<Delivery, PagesError> {
    let mut delivery = Delivery::default();
    let (mut silent, mut refused, mut failed) = (0usize, None, None);
    for (server, answer) in &ran.rows {
        match answer {
            Answer::Done(()) => delivery.done.push(server.clone()),
            Answer::Partly { left, .. } if left.iter().all(|part| matches!(part, Left::Undone(_))) => {
                failed = left.first().map(|part| part.reason().text.clone()).or(failed);
                delivery.missed.push(server.clone());
            }
            Answer::Partly { .. } | Answer::NotKnown(_) | Answer::NoAnswer { sent: Sent::Maybe, .. } => delivery.unsure.push(server.clone()),
            Answer::NoAnswer { sent: Sent::No, .. } => {
                silent += 1;
                delivery.missed.push(server.clone());
            }
            Answer::Refused(reason) | Answer::Failed(reason) | Answer::NotAsked(reason) => {
                match reason.why {
                    Cause::PinBudget => refused = Some("azworkspace-pages-backend-pin-budget"),
                    Cause::MemoryFull => refused = Some("azworkspace-pages-backend-memory-full"),
                    // a server of an older azproxy does not know the record
                    Cause::Unsupported => refused = Some("azworkspace-requests-old-server"),
                    Cause::TooOld => refused = Some("azworkspace-pages-backend-servers-old"),
                    // the file has a setting that only a newer azproxy reads
                    Cause::Unlisted(ref code) if code == "sdt-toml-version" => refused = Some("azworkspace-pages-backend-servers-old"),
                    Cause::AccessUnsure => refused = Some("azworkspace-pages-backend-access-unsure"),
                    Cause::AccessMissing => refused = Some("azworkspace-pages-backend-access-missing"),
                    // Every other cause has its sentence, and no words of its own in this window.
                    Cause::Net(_) | Cause::NeedsDatabase | Cause::NoSite | Cause::VersionMissing | Cause::NoServer | Cause::Preparing | Cause::NotYet | Cause::NotSeen | Cause::NotHeldBack | Cause::NotForIt | Cause::NoDatabase | Cause::DatabaseCheck | Cause::StatementsFail | Cause::StatementsUnasked | Cause::SecretsStay | Cause::LogBroken | Cause::HalfApplied | Cause::Busy | Cause::MailRefused | Cause::Stranger | Cause::SecretUnset(_) | Cause::AppStarts | Cause::AppDown | Cause::NotSetUp | Cause::Unlisted(_) => failed = Some(reason.text.clone()),
                }
                delivery.missed.push(server.clone());
            }
        }
    }
    if !ran.rows.is_empty() {
        let reached = delivery.done.len() + delivery.unsure.len();
        let asked = reached + delivery.missed.len();
        delivery.missed.extend(members.iter().filter(|member| !ran.rows.iter().any(|(server, _)| server == *member)).cloned());
        return match (reached, refused, failed) {
            (0, Some(key), _) => Err(PagesError::Refused(Words::new(key))),
            (0, None, Some(why)) => Err(PagesError::Failed(why)),
            (0, None, None) if silent == asked => Err(PagesError::Unreachable),
            // Every server did it, and the command failed at something else: it is not complete.
            (_, _, _) if delivery.complete() && ran.status != 0 => Err(PagesError::Failed(ran.why.clone())),
            (_, _, _) => Ok(delivery),
        };
    }
    // No row: the command asked nobody, or it is one that has only its status. It is 0 when every server did it.
    match ran.status {
        0 => Ok(Delivery { done: members.to_vec(), ..Delivery::default() }),
        LATER => Err(PagesError::Unreachable),
        _ => Err(PagesError::Failed(ran.why.clone())),
    }
}

/// Whether a call for the database did what it was for: every server took it but those that are off, and one at least did.
pub(crate) fn took_it(ran: &Ran) -> bool {
    let is_well = |answer: &Answer<()>| match answer {
        Answer::Done(()) | Answer::NoAnswer { .. } => true,
        Answer::Partly { .. } | Answer::Refused(_) | Answer::Failed(_) | Answer::NotKnown(_) | Answer::NotAsked(_) => false,
    };
    ran.status == 0 || ran.status == LATER && ran.rows.iter().any(|(_, answer)| matches!(answer, Answer::Done(()))) && ran.rows.iter().all(|(_, answer)| is_well(answer))
}

/// What the servers have at the address of a new site.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Free,
    /// A version that no visitor reaches: it waits for its database or for its setup.
    Begun,
    /// A site that visitors reach, or one of which its server does not say that it is not set up.
    Stands,
}

/// What the servers that answered have at the address, and the names of the others.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Looked {
    pub(crate) place: Place,
    pub(crate) silent: Vec<String>,
}

impl Looked {
    /// Whether a site may be begun at `host`. A server that is silent may have one there that the others do not know, so the person is asked,
    /// unless they went on `without` that server already.
    pub(crate) fn may_begin(&self, host: &str, without: &[String]) -> Result<(), PagesError> {
        let silent: Vec<String> = self.silent.iter().filter(|name| !without.contains(name)).cloned().collect();
        match self.place {
            Place::Free | Place::Begun if !silent.is_empty() => Err(PagesError::MayStand { host: host.to_string(), silent }),
            Place::Free | Place::Begun | Place::Stands => Ok(()),
        }
    }
}

/// The place of `host` in `azproxy site list --network NAME --json`.
pub(crate) fn place_of(json: &[u8], host: &str) -> Result<Looked, PagesError> {
    let value: Value = serde_json::from_slice(json).map_err(|error| PagesError::Failed(format!("the site list: {error}")))?;
    let proxies = value.get("proxies").and_then(Value::as_array).ok_or_else(|| PagesError::Failed("the site list names no proxies".to_string()))?;
    let silent: Vec<String> = proxies
        .iter()
        .filter(|proxy| proxy.get("reachable").and_then(Value::as_bool) != Some(true))
        .map(|proxy| proxy.get("name").and_then(Value::as_str).unwrap_or("?").to_string())
        .collect();
    if !proxies.is_empty() && silent.len() == proxies.len() {
        return Err(PagesError::Unreachable);
    }
    let rows = proxies.iter().filter_map(|proxy| proxy.get("sites")?.as_array()).flatten().filter(|site| site.get("host").and_then(Value::as_str) == Some(host));
    let mut place = Place::Free;
    for row in rows {
        let here = match azproxy::sitelist::SiteInfo::from_json(row) {
            // a row that cannot be read is no proof that nobody stands there
            None => Place::Stands,
            Some(info) if info.live.is_none() && info.staged.is_empty() => Place::Free,
            Some(info) if info.live.is_none() || info.services.app.as_ref().is_some_and(|app| app.word == Word::Unset) => Place::Begun,
            Some(_) => Place::Stands,
        };
        place = match (place, here) {
            (Place::Stands, _) | (_, Place::Stands) => Place::Stands,
            (Place::Begun, _) | (_, Place::Begun) => Place::Begun,
            (Place::Free, Place::Free) => Place::Free,
        };
    }
    Ok(Looked { place, silent })
}

/// Whether the servers serve websites already.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Websites {
    NoneYet,
    There,
    /// This computer has no login for one of the servers.
    NotSaid,
}

/// Whether a server names a website in `azproxy site list --json`. There is none yet only when every server says so.
pub(crate) fn websites_of(json: &[u8]) -> Result<Websites, PagesError> {
    if !sites_of_listing(json)?.is_empty() {
        return Ok(Websites::There);
    }
    let value: Value = serde_json::from_slice(json).map_err(|error| PagesError::Failed(format!("the site list: {error}")))?;
    let answered = |proxy: &Value| proxy.get("reachable").and_then(Value::as_bool) == Some(true);
    match value.get("proxies").and_then(Value::as_array) {
        Some(proxies) if !proxies.is_empty() && proxies.iter().all(answered) => Ok(Websites::NoneYet),
        Some(_) | None => Err(PagesError::Unreachable),
    }
}

/// The sites of `azproxy site list --network NAME --json`: one report for each site any machine holds, with a row for every
/// machine (one that holds nothing of the site answered and has nothing). Errors when the text is not such a listing.
pub(crate) fn sites_of_listing(json: &[u8]) -> Result<Vec<SiteReport>, PagesError> {
    let value: Value = serde_json::from_slice(json).map_err(|error| PagesError::Failed(format!("the site list: {error}")))?;
    let proxies = value.get("proxies").and_then(Value::as_array).ok_or_else(|| PagesError::Failed("the site list names no proxies".to_string()))?;
    let proxies = &proxies[..proxies.len().min(MAX_PROXIES)];
    if !proxies.is_empty() && proxies.iter().all(|proxy| proxy.get("reachable").and_then(Value::as_bool) != Some(true)) {
        return Err(PagesError::Unreachable);
    }
    let mut hosts: BTreeSet<String> = BTreeSet::new();
    for proxy in proxies {
        for site in proxy.get("sites").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default() {
            if hosts.len() >= MAX_SITES {
                break;
            }
            if let Some(host) = site.get("host").and_then(Value::as_str) {
                hosts.insert(host.to_string());
            }
        }
    }
    Ok(hosts.into_iter().map(|host| SiteReport { proxies: proxies.iter().map(|proxy| proxy_site(proxy, &host)).collect(), host }).collect())
}

/// Who stands on the sites of `azproxy site list --network NAME --json`, and the machines that did not answer.
pub(crate) fn standing_of_listing(json: &[u8]) -> Result<StandingRead, PagesError> {
    let value: Value = serde_json::from_slice(json).map_err(|error| PagesError::Failed(format!("the site list: {error}")))?;
    let proxies = value.get("proxies").and_then(Value::as_array).ok_or_else(|| PagesError::Failed("the site list names no proxies".to_string()))?;
    let mut read = StandingRead::default();
    for proxy in proxies.iter().take(MAX_PROXIES) {
        let name = proxy.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        if proxy.get("reachable").and_then(Value::as_bool) != Some(true) {
            read.silent.push(name);
            continue;
        }
        let sites = proxy.get("sites").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        for site in sites.iter().take(MAX_SITES) {
            match azproxy::sitelist::SiteInfo::from_json(site) {
                Some(info) => read.sites.push(StandingSite { proxy: name.clone(), follows: info.follows.is_some(), host: info.host, live: info.live.map(|live| (live.version, live.root)), approval: info.approval, publisher: info.publisher }),
                // a row that cannot be read is no proof that nobody stands there
                None => read.silent.push(name.clone()),
            }
        }
    }
    read.silent.dedup();
    if read.sites.is_empty() && !read.silent.is_empty() && read.silent.len() >= proxies.len() {
        return Err(PagesError::Unreachable);
    }
    Ok(read)
}

/// What one machine of the listing holds of `host`.
fn proxy_site(proxy: &Value, host: &str) -> ProxySite {
    let name = proxy.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
    let reachable = proxy.get("reachable").and_then(Value::as_bool) == Some(true);
    let mut row = ProxySite { proxy: name, reachable, ..ProxySite::default() };
    if !reachable {
        return row;
    }
    let sites = proxy.get("sites").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let Some(info) = sites.iter().find(|site| site.get("host").and_then(Value::as_str) == Some(host)).and_then(azproxy::sitelist::SiteInfo::from_json) else {
        return row;
    };
    row.live = info.live.as_ref().map(|one| one.version);
    row.staged = info.staged.iter().take(MAX_VERSIONS).map(|one| one.version).collect();
    row.older = info.older.iter().take(MAX_VERSIONS).map(|one| one.version).collect();
    // a share of nobody is a version that waits, and a share of everybody is over once the server has that version live
    let runs = |(version, percent): &(u64, u8)| *percent > 0 && (*percent < 100 || row.live != Some(*version));
    row.rollout = info.rollout.as_ref().and_then(|rollout| Some((rollout.new_version?, rollout.percent))).filter(runs);
    row.previews = info.previews.ends.iter().take(MAX_PREVIEWS).copied().collect();
    row.bytes = info.bytes;
    row.changed = info.changed;
    row.pinned = info.pinned;
    row.paused = info.paused.is_some();
    row.memory_index_bytes = info.memory_index_bytes;
    row.memory_body_bytes = info.memory_body_bytes;
    row.app_cache_bytes = info.app_cache_bytes;
    row.troubles = troubles_of(&info.services);
    row
}

/// What does not work at a site on one server, as that server says it.
fn troubles_of(services: &Services) -> Vec<PageTrouble> {
    let failed = |state: &Option<ServiceState>| state.as_ref().filter(|state| matches!(state.word, Word::Failed | Word::NoSecret)).map(ServiceState::said);
    let mut troubles = Vec::new();
    troubles.extend(failed(&services.app).map(|note| PageTrouble::App { note }));
    troubles.extend(failed(&services.relay).map(|note| PageTrouble::Database { note }));
    troubles.extend(failed(&services.access).map(|note| PageTrouble::SignIn { note }));
    troubles.extend(failed(&services.functions).map(|note| PageTrouble::Functions { note }));
    troubles.extend(services.troubled_jobs().map(|job| PageTrouble::Job { name: job.name.clone(), note: job.sentence() }));
    troubles.extend(services.site.iter().map(|note| PageTrouble::Site { note: note.clone() }));
    troubles
}

/// The link of `version` that `azproxy site preview` printed (`version 3: https://...`), wiped when it is dropped.
pub(crate) fn link_of(out: &[u8], version: u64) -> Option<Zeroizing<String>> {
    let text = Zeroizing::new(String::from_utf8_lossy(out).to_string());
    let head = format!("version {version}: ");
    let found = text.lines().find_map(|line| line.strip_prefix(head.as_str())).map(|link| Zeroizing::new(link.trim().to_string()));
    found.filter(|link| link.starts_with("https://") && link.contains("?azp-preview="))
}

/// Sends the approvals of `plan` to `members` and then its file. `run` runs one call of azproxy. A server that missed an approval would take
/// any version from then on, so the page does not go there.
fn approve_with(plan: &ApprovePlan, members: &[String], run: &mut dyn FnMut(&[String]) -> Result<Ran, PagesError>) -> Result<Delivery, PagesError> {
    let mut parts = Vec::with_capacity(plan.hosts.len() * 2);
    for args in plan.approve_args() {
        parts.push(delivery_of(&run(&args)?, members)?);
    }
    let approved = Delivery::merged(&parts);
    if approved.complete() {
        for args in plan.deploy_args() {
            parts.push(delivery_of(&run(&args)?, members)?);
        }
        return Ok(Delivery::merged(&parts));
    }
    let mut last = PagesError::Unreachable;
    for proxy in &approved.done {
        for args in plan.deploy_args_to(proxy) {
            match delivery_of(&run(&args)?, std::slice::from_ref(proxy)) {
                Ok(delivery) => parts.push(delivery),
                Err(error) => {
                    parts.push(Delivery { missed: vec![proxy.clone()], ..Delivery::default() });
                    last = error;
                }
            }
        }
    }
    let all = Delivery::merged(&parts);
    if all.done.is_empty() {
        Err(last)
    } else {
        Ok(all)
    }
}

/// What the `azproxy.json` of `folder` has made smaller.
pub(crate) fn smaller_of(folder: &str) -> Result<Vec<Smaller>, PagesError> {
    let parts = azproxy::packager::optimized(Path::new(folder)).map_err(|failure| PagesError::Failed(failure.message))?;
    let parts = parts.ok_or_else(|| PagesError::Refused(Words::new("azworkspace-pages-advanced-no-file").arg("path", folder)))?;
    Ok(parts
        .into_iter()
        .map(|part| match part {
            azlin_sdt::sitefill::Part::Pictures => Smaller::Pictures,
            azlin_sdt::sitefill::Part::Texts => Smaller::Texts,
            azlin_sdt::sitefill::Part::Copies => Smaller::Copies,
        })
        .collect())
}

impl PagesBackend for AzproxyPages {
    fn is_sample(&self) -> bool {
        false
    }

    fn read_file(&self, path: &str) -> Result<PageFile, PagesError> {
        let file = azproxy::pagefile::read(Path::new(path)).map_err(|failure| {
            let key = match failure.code.as_str() {
                "file-missing" => "azworkspace-file-missing",
                "sdt-old-form" => "azworkspace-file-old-form",
                "sdt-toml-version" => "azworkspace-fleet-needs-newer",
                code if code.starts_with("sdt-reject") || code.starts_with("sdt-sig") => "azworkspace-file-not-signed",
                _ => "azworkspace-file-damaged",
            };
            PagesError::Refused(Words::new(key).arg("path", path))
        })?;
        Ok(PageFile { path: path.to_string(), name: file.name, hosts: file.hosts, version: file.version, publisher: file.publisher, bytes: file.bytes, modified: file.modified, needs_runner: file.needs_runner, needs_database: file.needs_database })
    }

    fn smaller(&self, folder: &str) -> Result<Vec<Smaller>, PagesError> {
        smaller_of(folder)
    }

    fn stamp(&self, path: &str) -> Option<(u64, u64)> {
        azproxy::pagefile::stamp(Path::new(path)).ok()
    }

    fn push_file(&self, plan: &PushPlan, on: &(dyn Fn(&str, PushStep) + Sync)) -> Result<Delivery, PagesError> {
        let home = self.azproxy.home().ok_or_else(|| PagesError::Failed("azproxy has no home folder".to_string()))?;
        let file = self.read_file(&plan.path)?;
        if (file.version, &file.publisher) != (plan.version, &plan.publisher) {
            return Err(PagesError::Refused(Words::new("azworkspace-file-other")));
        }
        let proxies: Vec<(String, String)> = plan.proxies.iter().filter_map(|name| Some((home.record(name).ok()?.login.split_once('@')?.1.to_string(), name.clone()))).collect();
        // the calls to the servers say where the file is: the copy, then the script that checks it and makes it live
        let (say, heard) = std::sync::mpsc::channel::<(String, PushStep)>();
        let args: Vec<String> = ["deploy", &plan.path, "--site", &plan.host, "--network", &plan.network].iter().map(ToString::to_string).collect();
        let keychain = self.keychain()?;
        std::thread::scope(|scope| {
            let sending = scope.spawn(move || {
                let watched = self.azproxy.watched(proxies, say);
                let ran = watched.run(keychain, &args, None);
                let delivery = delivery_of(&ran, &plan.proxies);
                drop(watched);
                delivery
            });
            while let Ok((name, step)) = heard.recv() {
                on(&name, step);
            }
            sending.join().unwrap_or_else(|_| Err(PagesError::Failed("the push ended early".to_string())))
        })
    }

    fn make_site(&self, plan: &MakePlan, secrets: &MakeSecrets, on: &(dyn Fn(MakeStep) + Sync)) -> Result<MadeSite, PagesError> {
        let home = self.azproxy.home().ok_or_else(|| PagesError::Failed("azproxy has no home folder".to_string()))?;
        let folder = self.azproxy.sites_dir().ok_or_else(|| PagesError::Failed("no home folder".to_string()))?;
        let file = folder.join(format!("{}.sdt", plan.host));
        let fetched = folder.join(&plan.host);
        // the values of the setup are written beside the files that this program made, never into a folder of the person
        let (dir, values) = match &plan.files {
            SiteFiles::Fetched => (fetched.clone(), fetched.join("setup.json")),
            SiteFiles::Folder(own) => (PathBuf::from(own), folder.join(format!("{}.setup.json", plan.host))),
        };
        let (dir_text, file_text) = (dir.to_string_lossy().to_string(), file.to_string_lossy().to_string());
        let run = |args: Vec<String>, input: Option<&Secret>| -> Result<Ran, PagesError> { Ok(self.azproxy.run(self.keychain()?, &args, input)) };
        let must = |ran: Ran| if ran.status == 0 { Ok(ran) } else { Err(PagesError::Failed(said(&ran))) };
        on(MakeStep::Files);
        // A file that is there is the one of an earlier try: it goes on where that one stopped. A site that somebody else put there is left alone.
        let tried = file.is_file();
        let setup = AzproxyPages::setup_of(plan)?;
        let same = tried && std::fs::read_to_string(&values).is_ok_and(|text| same_parts(&text, &setup));
        let looked = self.of_the_list(&plan.network, |json| place_of(json, &plan.host))?;
        let place = looked.place;
        let is_open = match place {
            Place::Free => true,
            Place::Begun => tried,
            Place::Stands => same,
        };
        if !is_open {
            return Err(PagesError::Refused(Words::new("azworkspace-newsite-taken").arg("host", &plan.host)));
        }
        looked.may_begin(&plan.host, &plan.without)?;
        let whole = match (place, &plan.files) {
            // it keeps the version that it has
            (Place::Stands, SiteFiles::Fetched | SiteFiles::Folder(_)) => true,
            (Place::Free | Place::Begun, SiteFiles::Fetched) => same,
            // the person may have changed the folder since
            (Place::Free | Place::Begun, SiteFiles::Folder(_)) => false,
        };
        if !whole {
            gone(&file)?;
            match &plan.files {
                SiteFiles::Fetched => {
                    must(run(plan.init_args(&dir_text), None)?)?;
                }
                SiteFiles::Folder(_) => self.take_folder(&dir, &plan.host, &folder)?,
            }
            must(self.azproxy.run(self.keychain_to_pack()?, &plan.package_args(&dir_text, &file_text), None))?;
        }
        std::fs::write(&values, setup).map_err(|error| PagesError::Failed(format!("{}: {error}", values.display())))?;
        on(MakeStep::Servers);
        let made = self.read_file(&file_text)?;
        let (delivery, binding) = match place {
            // An earlier try went on after the window had closed. Its site keeps its version and its database, whatever the form says now: only the
            // order goes there, and the step of the site says that it is set up.
            Place::Stands => (Delivery { done: plan.proxies.clone(), ..Delivery::default() }, SiteBinding::ItsOwn),
            Place::Free | Place::Begun => {
                let sent = run(plan.deploy_args(&file_text), None)?;
                let delivery = delivery_of(&sent, &plan.proxies)?;
                on(MakeStep::Database);
                let [secret, bind, check] = plan.database_args();
                let silent = |ran: Ran| if took_it(&ran) { Ok(()) } else { Err(PagesError::Refused(Words::new("azworkspace-newsite-database-silent").arg("why", said(&ran)))) };
                silent(run(secret, Some(&secrets.database))?)?;
                silent(run(bind, None)?)?;
                silent(run(check, None)?)?;
                let live = run(plan.live_args(made.version), None)?;
                // a server that is off hears of the version from the others; the end of the setup says whether one of them has it
                if live.status != 0 && live.status != LATER {
                    return Err(PagesError::Failed(said(&live)));
                }
                (delivery, SiteBinding::OfTheForm)
            }
        };
        on(MakeStep::Setup);
        let password = self.password()?;
        let ran = run(plan.setup_args(&values.to_string_lossy()), Some(&password))?;
        let end = order_end(&ran, &plan.host, Do::Setup)?;
        let lookup = azproxy::unknown::system_lookup();
        let servers: Vec<ServerAt> = plan.proxies.iter().map(|name| {
            let Some(at) = home.record(name).ok().and_then(|record| Some(record.login.split_once('@')?.1.to_string())) else { return ServerAt::NotKnown };
            match at.parse::<IpAddr>() {
                Ok(address) => ServerAt::Known(vec![address]),
                Err(_) => lookup(&at).map_or(ServerAt::NotKnown, ServerAt::Known),
            }
        }).collect();
        // The site is made: a list that cannot be read says nothing of its certificate, and the password is shown all the same.
        let listing = run(SitePlan::list_json_args(&plan.network), None).map(|ran| ran.out).unwrap_or_default();
        let domain = with_certificate(domain_look(&lookup(&plan.host), &servers), &listing, &plan.proxies, &plan.host);
        Ok(MadeSite { file: made, delivery, end, password, domain, binding })
    }

    fn new_password(&self, plan: &PasswordPlan) -> Result<MadePassword, PagesError> {
        let password = self.password()?;
        let ran = self.azproxy.run(self.keychain()?, &plan.args(), Some(&password));
        // an order that is not over holds its password: it is shown, with what it waits for
        order_end(&ran, &plan.host, Do::Password).map(|end| MadePassword { end, password })
    }

    fn sync_network(&self, sync: &NetworkSync, change: &MemberChange) -> Result<Synced, PagesError> {
        if sync.kind != NetworkKind::Pages {
            return Ok(Synced::default());
        }
        let home = self.azproxy.home().ok_or_else(|| PagesError::Failed("azproxy has no home folder".to_string()))?;
        let is_made = || home.network_names().contains(&sync.name);
        let is_in = |server: &str| azproxy::serverlist::members(&home, &sync.name).iter().any(|member| member == server);
        // What azproxy says of the servers and of earlier removals.
        let mut notes: Vec<String> = Vec::new();
        // `is_so`: each command asks the servers first, and may hear that another computer did the same already
        let mut call = |words: &[&str], is_so: &dyn Fn() -> bool| -> Result<(), PagesError> {
            let args: Vec<String> = ["network"].iter().chain(words).map(ToString::to_string).collect();
            let ran = self.azproxy.run(self.keychain()?, &args, None);
            match ran.status {
                // a server that was off when the list went out is named below; when all were, the change waits here ([`PagesBackend::sent`])
                0 | LATER => {
                    notes.extend(ran.notes);
                    Ok(())
                }
                REFUSED if is_so() => Ok(()),
                _ => Err(PagesError::Failed(ran.why)),
            }
        };
        if let MemberChange::Joined(server) = change {
            home.record(server).map_err(|_| PagesError::Unreachable)?;
        }
        if matches!(change, MemberChange::Made | MemberChange::Joined(_)) && !is_made() {
            call(&["create", &sync.name], &is_made)?;
        }
        match change {
            MemberChange::Made => {}
            MemberChange::Joined(server) => call(&["move", server, &sync.name], &|| false)?,
            // `network remove` takes a server out of the network where it is: one that another computer moved to `shop` stays in `shop`
            MemberChange::Left(server) if !is_in(server) && !azproxy::machines::networks_shown(&home, server).is_empty() => {}
            MemberChange::Left(server) => call(&["remove", server], &|| !is_in(server))?,
        }
        // A server that does not answer is not put in, and "try it later" is no change that waits.
        if matches!(change, MemberChange::Joined(server) if !is_in(server)) {
            return Err(PagesError::Unreachable.with_notes(notes));
        }
        let late = azproxy::serverlist::undelivered(&home, &sync.name);
        let (missed, done): (Vec<String>, Vec<String>) = self.members(&sync.name)?.into_iter().partition(|name| late.contains(name));
        Ok(Synced { delivery: Delivery { done, missed, notes, unsure: Vec::new() }, learned: Learned::of(&sync.members, &azproxy::serverlist::members(&home, &sync.name)) })
    }

    fn sent(&self, name: &str) -> Result<networks::Sent, PagesError> {
        let home = self.azproxy.home().ok_or_else(|| PagesError::Failed("azproxy has no home folder".to_string()))?;
        sent_of(&home, name).map_err(|failure| PagesError::Failed(failure.message))
    }

    fn read_networks(&self) -> Result<Vec<NetworkSync>, PagesError> {
        let Some(home) = self.azproxy.home() else { return Ok(Vec::new()) };
        Ok(home
            .network_names()
            .into_iter()
            .take(MAX_NETWORKS)
            .filter_map(|name| home.network(&name).ok().map(|network| NetworkSync { name, kind: NetworkKind::Pages, members: network.members }))
            .collect())
    }

    fn read_sites(&self, network: &str) -> Result<Vec<SiteReport>, PagesError> {
        self.of_the_list(network, sites_of_listing)
    }

    fn look_folder(&self, folder: &str) -> Result<FolderLook, PagesError> {
        let site = |project: &Project| FolderSite {
            framework: project.framework,
            name: project.text(),
            output: match &project.output {
                Output::Built(folder) | Output::Usual(folder) => OutputFolder::Named(folder.clone()),
                Output::Unsaid => OutputFolder::NotSaid,
            },
            pages: match &project.output {
                Output::Built(_) => SitePages::Made,
                Output::Usual(_) | Output::Unsaid => SitePages::NotMade,
            },
        };
        // the form looks while a path is typed: `/Users/ada` stands there before `/Users/ada/site` does
        if self.azproxy.holds_the_home(Path::new(folder)) {
            return Err(PagesError::Failed(format!("{folder}: not the folder of a site")));
        }
        match project::look(Path::new(folder)) {
            Ok(Look::HasSiteFile) => {
                let (folder, limits) = (Path::new(folder), azproxy::limits::Limits::default().sdt);
                // drop: a file that says nothing is told by the deploy, with the line where it is wrong
                let Says { host, setup } = project::says(folder, &limits).unwrap_or_default();
                let setup = setup.map(|SetupValues { title, language }| FolderSetup { title, language });
                Ok(FolderLook::HasSiteFile { workflow: workflow::offered(folder, &limits), address: host, setup })
            }
            Ok(Look::Php(name)) => Ok(FolderLook::Php(name)),
            Ok(Look::Web(Recognised::Known(found))) => Ok(FolderLook::Sites(vec![site(&found)])),
            Ok(Look::Web(Recognised::Several(found))) => Ok(FolderLook::Sites(found.iter().map(site).collect())),
            Ok(Look::Web(Recognised::None(_))) => Ok(FolderLook::NoneKnown),
            Err(failure) => Err(PagesError::Failed(failure.message)),
        }
    }

    fn write_workflow(&self, plan: &WorkflowPlan) -> Result<WorkflowFile, PagesError> {
        let folder = Path::new(&plan.folder);
        if self.azproxy.holds_the_home(folder) {
            return Err(PagesError::Failed(format!("{}: not the folder of a site", plan.folder)));
        }
        let output = match &plan.output {
            OutputFolder::Named(output) => Some(output.clone()),
            OutputFolder::NotSaid => None,
        };
        let wanted = Wanted { verb: "workflow write", host: Some(&plan.host), framework: plan.framework, output };
        let mut said = Vec::new();
        let written = workflow::write(folder, &wanted, &azproxy::limits::Limits::default().sdt, &mut azlin_sdt::rng::OsRng, &mut said);
        // the azproxy.json can be written and the workflow not: what it does not take over is said once, now
        let notes = notes_of(&String::from_utf8_lossy(&said));
        match written {
            Ok(written) => Ok(WorkflowFile { path: written.path.display().to_string(), notes }),
            Err(NoWorkflow::Cannot(why)) => Err(no_workflow(&why).with_notes(notes)),
            Err(NoWorkflow::Refused(failure)) => Err(PagesError::Failed(failure.message).with_notes(notes)),
        }
    }

    fn deploy(&self, plan: &DeployPlan, source: &DeploySource) -> Result<Delivery, PagesError> {
        let keychain = match source {
            DeploySource::Project { folder, framework, output: OutputFolder::Named(output) } if !project::is_finished(Path::new(folder), output, *framework) => {
                return Err(PagesError::Refused(not_built_words(&project::how_to_build(Path::new(folder), output))));
            }
            DeploySource::Folder(folder) => {
                // drop: a file that is no azproxy.json is told by the deploy itself, with the line where it is wrong
                let not = project::not_built(Path::new(folder), &azproxy::limits::Limits::default().sdt).ok().flatten();
                if let Some(not) = not {
                    return Err(PagesError::Refused(not_built_words(&not)));
                }
                self.keychain_to_pack()?
            }
            DeploySource::Project { .. } => self.keychain_to_pack()?,
            DeploySource::Php(folder) => {
                if self.azproxy.holds_the_home(Path::new(folder)) {
                    return Err(PagesError::Failed(format!("{folder}: not the folder of a site")));
                }
                self.keychain_to_pack()?
            }
            DeploySource::Sdt(_) => self.keychain()?,
        };
        let members = self.members(&plan.site.network)?;
        let mut notes = Vec::new();
        if let Some(args) = plan.pack_args(source) {
            let packed = self.azproxy.run(self.keychain()?, &args, None);
            if packed.status != 0 {
                return Err(PagesError::Refused(Words::new("azworkspace-pages-deploy-php-not-packed").arg("why", packed.why)).with_notes(packed.notes));
            }
            notes = packed.notes;
        }
        let ran = self.azproxy.run(keychain, &plan.args(source), None);
        notes.extend(ran.notes.iter().cloned());
        match delivery_of(&ran, &members) {
            Ok(delivery) => Ok(Delivery { notes, ..delivery }),
            Err(why) => Err(why.with_notes(notes)),
        }
    }

    fn approve(&self, plan: &ApprovePlan) -> Result<Delivery, PagesError> {
        approve_with(plan, &self.members(&plan.network)?, &mut |args| Ok(self.azproxy.run(self.keychain()?, args, None)))
    }

    fn standing(&self, network: &str) -> Result<StandingRead, PagesError> {
        let ran = self.azproxy.run(self.keychain()?, &SitePlan::list_json_args(network), None);
        match standing_of_listing(&ran.out) {
            Ok(read) => Ok(read),
            Err(_) if ran.status == TRY_LATER => Err(PagesError::Unreachable),
            Err(_) if ran.status != 0 => Err(PagesError::Failed(ran.why)),
            Err(error) => Err(error),
        }
    }

    fn ask_again(&self, plan: &AskAgainPlan) -> Result<Delivery, PagesError> {
        let ran = self.azproxy.run(self.keychain()?, &plan.args(), None);
        delivery_of(&ran, &self.members(&plan.network)?)
    }

    fn set_mode(&self, plan: &ModePlan) -> Result<Delivery, PagesError> {
        self.for_network(&plan.site.network, &plan.args(), self.keychain()?).map(|(delivery, _)| delivery)
    }

    fn rollout(&self, plan: &RolloutPlan) -> Result<Delivery, PagesError> {
        self.for_network(&plan.site.network, &plan.args(), self.keychain()?).map(|(delivery, _)| delivery)
    }

    fn preview(&self, plan: &PreviewPlan) -> Result<PreviewLink, PagesError> {
        let now = azproxy::clock::now();
        let (delivery, ran) = self.for_network(&plan.site.network, &plan.args(), self.keychain()?)?;
        // It gives none when a server did not load the version in time, and says which one.
        let url = link_of(&ran.out, plan.version).ok_or_else(|| PagesError::Failed(if ran.why.is_empty() { "azproxy printed no link".to_string() } else { ran.why.clone() }))?;
        Ok(PreviewLink { url, until: now + u64::from(plan.minutes) * 60, delivery })
    }

    fn revoke_previews(&self, site: &SitePlan) -> Result<Delivery, PagesError> {
        self.for_network(&site.network, &site.revoke_args(), self.keychain()?).map(|(delivery, _)| delivery)
    }

    fn remove_site(&self, site: &SitePlan) -> Result<Delivery, PagesError> {
        self.for_network(&site.network, &site.remove_args(), self.keychain()?).map(|(delivery, _)| delivery)
    }

    fn pause_site(&self, site: &SitePlan, paused: bool) -> Result<Delivery, PagesError> {
        self.for_network(&site.network, &site.pause_args(paused), self.keychain()?).map(|(delivery, _)| delivery)
    }

    fn set_pinned(&self, plan: &PinPlan) -> Result<Delivery, PagesError> {
        self.for_network(&plan.site.network, &plan.args(), self.keychain()?).map(|(delivery, _)| delivery)
    }

    fn set_memory(&self, plan: &MemoryPlan) -> Result<Delivery, PagesError> {
        self.for_network(&plan.network, &plan.args(), self.keychain()?).map(|(delivery, _)| delivery)
    }
}

#[cfg(test)]
#[path = "ws_pages_real_test.rs"]
mod ws_pages_real_test;
