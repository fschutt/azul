//! What the Requests screen does outside the window: it reads the folder of the shared drive, checks a page, approves or refuses it. Every
//! function blocks: a worker calls it ([`run`]).
//!
//! The rules of trust are the ones of `azlin-page-approval`. This file adds the admin's own things: the control key in the keyring of
//! azproxy, the private copies of the pages (`<workspace>/page-requests/<build>.sdt`), the ledger (`<workspace>/page-approvals.json`),
//! and the servers behind [`PagesBackend::approve`].

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azlin_page_approval::{
    admin::{fingerprint, Card, Decision, Verdict},
    ledger::{Approved, Inbox, Ledger, Standing, Who},
    place,
    request::SignedRequest,
    review::{self, Package, Review, Row},
    Group, Refused,
};
use azlin_sdt::{filelock, pack::AZPROXY_VERSION, sitemeta::First, text::hex, Limits as SdtLimits};
use azproxy::{home::Home, keychain::Keychain, records::ApprovedBuild};
use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::{keyring::KeyringStore, LocalDrive};
use azworkspace_core::{
    pages_approve::ApprovePlan,
    pages_backend::{Delivery, PagesBackend},
    words::Words,
};

use crate::ws_requests_sql::{self as sql, Sql};

/// The ledger of the admin, in the folder of the workspace.
const LEDGER: &str = "page-approvals.json";
/// The words for a computer that does not take the requests any more.
pub(crate) const ELSEWHERE: &str = "azworkspace-requests-err-elsewhere";
/// The private copies of the pages.
const COPIES: &str = "page-requests";

/// Which networks serve a site, and which version of it is live, as the workspace knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Served {
    pub(crate) host: String,
    pub(crate) networks: Vec<String>,
    pub(crate) live: Option<u64>,
}

/// The world of a job.
#[derive(Clone)]
pub(crate) struct World {
    /// The folder of the workspace.
    pub(crate) dir: PathBuf,
    /// The keyring of azproxy's keys: the control key signs the card, the decisions and the approvals.
    pub(crate) keyring: Option<Arc<dyn KeyringStore>>,
    /// The home of azproxy's records.
    pub(crate) home: Option<PathBuf>,
    pub(crate) pages: Arc<dyn PagesBackend>,
    pub(crate) served: Vec<Served>,
    /// The network a new site goes to: the only one there is.
    pub(crate) only_network: Option<String>,
    /// The senders who are out, as the lists of the workspace say it.
    pub(crate) out: Vec<OutSender>,
    pub(crate) now: u64,
}

/// A key whose person was removed or may not send pages any more, or that was on a device that is lost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutSender {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) lost: bool,
}

/// What a job does.
#[derive(Clone)]
pub(crate) enum Work {
    /// Looks at the requests. One that the rule lets through is carried out when the keyring gives the control key; a look of the timer
    /// has a keyring that never asks the person.
    Look,
    /// Takes requests in this folder under this name.
    Take { folder: String, name: String },
    Stop,
    /// Copies and checks the page of a request.
    Read { signed: Box<SignedRequest> },
    Answer { signed: Box<SignedRequest>, say: Say },
    /// Puts an approved page on the servers that serve the site now, also on the ones that were missed.
    Place { build: String },
    /// Later versions of this page do not follow by themselves any more.
    AskAgain { build: String },
}

/// What the admin says to a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Say {
    /// `compared`: the code of a new sender was compared with the person.
    /// `despite`: said once more for a sender who is out.
    Approve { later: bool, compared: bool, despite: bool },
    Refuse { reason: String },
}

/// Who the admin is, while requests are taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Me {
    pub(crate) name: String,
    pub(crate) folder: String,
    /// The code of the control key.
    pub(crate) code: String,
}

/// One request in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) signed: SignedRequest,
    pub(crate) standing: Standing,
    pub(crate) who: Who,
}

/// An approved page: one that a server still misses, or one whose later versions follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Waiting {
    pub(crate) build: String,
    pub(crate) host: String,
    pub(crate) version: u64,
}

/// What a look found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) me: Option<Me>,
    pub(crate) items: Vec<Item>,
    pub(crate) waiting: Vec<Waiting>,
    /// The pages whose later versions follow by the rule.
    pub(crate) following: Vec<Waiting>,
    pub(crate) unreadable: usize,
    pub(crate) more: bool,
    /// The pages that went live by the rule at this look: host and version.
    pub(crate) followed: Vec<(String, u64)>,
}

/// How the texts of the statements stand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Texts {
    /// The page has no statements.
    None,
    Read(Vec<Sql>),
    /// The page has statements and their texts did not come with it.
    Missing,
}

/// A page that was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) review: Review,
    pub(crate) texts: Texts,
    /// The networks it would go to; empty when no server serves the site.
    pub(crate) networks: Vec<String>,
    /// The hosts that a page of somebody else has now, and whose: approving moves them to this sender.
    pub(crate) others: Vec<(String, String)>,
    /// The approved version whose copy cannot be read: there is something to compare with, and it was not compared.
    pub(crate) lost: Option<u64>,
    /// The hosts with a live page, and its version, that this computer knows nothing of: approving takes them over.
    pub(crate) unknown: Vec<(String, u64)>,
    /// A server did not say what is at these addresses.
    pub(crate) unasked: bool,
    /// The page wants its first version hidden: the servers keep it, and nobody sees it before it gets a share.
    pub(crate) hidden: bool,
}

impl Shown {
    /// Whether approving moves an address from another page to this one, and something that the servers keep for the address with it.
    pub(crate) fn takes_over(&self) -> bool {
        let kept = |row: &Row| row.ask.group == Group::Secret || (row.ask.group == Group::Storage && row.ask.word(0) == "server");
        (!self.others.is_empty() || !self.unknown.is_empty()) && self.review.rows.iter().any(kept)
    }

    /// Whether the page asks for nothing that the version before it did not ask for, its statements included. Statements whose texts did not
    /// come may be anything.
    pub(crate) fn nothing_new(&self) -> bool {
        self.review.nothing_new()
            && match &self.texts {
                Texts::None => true,
                Texts::Read(texts) => texts.iter().all(|one| !one.new),
                Texts::Missing => false,
            }
    }
}

/// What an approval did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Did {
    pub(crate) host: String,
    pub(crate) hosts: Vec<String>,
    pub(crate) site: String,
    pub(crate) version: u64,
    /// `None`: refused.
    pub(crate) approved: bool,
    /// Which servers took it; `None` when no network serves the site.
    pub(crate) delivery: Option<Delivery>,
    pub(crate) network: Option<String>,
    /// The key and the name of a sender whose page was approved: whose key it is is noted in the workspace.
    pub(crate) sender: Option<(String, String)>,
    /// The drive did not take the answer yet: the next look tries again.
    pub(crate) unsaid: bool,
    /// The rule for later versions was ended.
    pub(crate) ended: bool,
    /// Why a network did not take the page.
    pub(crate) trouble: Option<Words>,
}

/// What became of a page on its way to the servers.
#[derive(Default)]
struct Put {
    /// The first network that took it.
    network: Option<String>,
    /// `None` when no network serves the page.
    delivery: Option<Delivery>,
    trouble: Option<Words>,
}

/// The answer of a job.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Seen(Result<Box<Seen>, Words>),
    Read { id: [u8; 16], result: Result<Box<Shown>, Words> },
    Did { id: Option<[u8; 16]>, result: Result<Box<Did>, Words> },
}

/// The words for a refusal of the shared crate.
pub(crate) fn words(refused: &Refused) -> Words {
    let key = match refused.code {
        "drive" => "azworkspace-requests-err-drive",
        "gone" => "azworkspace-requests-err-gone",
        "other-file" => "azworkspace-requests-err-other-file",
        "too-large" => "azworkspace-requests-err-too-large",
        "package" => "azworkspace-requests-err-package",
        "ledger" => "azworkspace-requests-err-ledger",
        "reason" => "azworkspace-requests-err-reason",
        _ => "azworkspace-requests-err-other",
    };
    Words::new(key).arg("why", refused.detail.chars().take(300).collect::<String>())
}

/// Changes the ledger in the folder of the workspace, one program at a time.
fn change_ledger<T>(dir: &Path, edit: impl FnOnce(&mut Ledger) -> Result<T, Words>) -> Result<T, Words> {
    let file = dir.join(LEDGER);
    std::fs::create_dir_all(dir).map_err(|error| words(&Refused::new("disk", error.to_string())))?;
    let _held = filelock::hold(&filelock::beside(&file)).map_err(|error| words(&Refused::new("disk", error.detail)))?;
    let mut ledger = Ledger::load(&file).map_err(|refused| words(&refused))?;
    let before = ledger.clone();
    let value = edit(&mut ledger)?;
    if ledger != before {
        ledger.save(&file).map_err(|refused| words(&refused))?;
    }
    Ok(value)
}

/// The senders this computer knows: key and name.
pub(crate) fn senders(dir: &Path) -> Result<Vec<(String, String)>, Words> {
    let ledger = Ledger::load(&dir.join(LEDGER)).map_err(|refused| words(&refused))?;
    Ok(ledger.senders().iter().map(|sender| (sender.key.clone(), sender.name.clone())).collect())
}

/// These senders are out: no version of theirs follows by the rule any more, and none of them is known. Returns the ones that were not out
/// before.
pub(crate) fn end_senders(dir: &Path, keys: &[String], now: u64) -> Result<Vec<String>, Words> {
    change_ledger(dir, |ledger| {
        let new = keys.iter().filter(|key| !ledger.ended_since(key, 0)).cloned().collect();
        keys.iter().for_each(|key| ledger.end_sender(key, now));
        Ok(new)
    })
}

/// Server, site, and the version that is live there.
pub(crate) type LiveRow = (String, String, u64);

/// Takes in what is live on the sites of a sender who is out ([`Ledger::note_live`]).
pub(crate) fn note_live(dir: &Path, key: &str, first: bool, theirs: &[LiveRow], seen: &[LiveRow]) -> Result<Vec<LiveRow>, Words> {
    change_ledger(dir, |ledger| Ok(ledger.note_live(key, first, theirs, seen)))
}

/// Held while approvals or their ends are signed and sent, so that an approval that was decided before a sender went out is never signed
/// after it. It waits for the other one.
pub(crate) fn hold_signing(dir: &Path) -> Result<std::fs::File, Words> {
    let failed = |detail: String| words(&Refused::new("disk", detail));
    std::fs::create_dir_all(dir).map_err(|error| failed(error.to_string()))?;
    filelock::hold(&dir.join("page-approvals.signing.lock")).map_err(|error| failed(error.detail))
}

impl World {
    fn ledger_file(&self) -> PathBuf {
        self.dir.join(LEDGER)
    }

    /// The private copy of an approved page, by its build.
    fn copy(&self, build: &str) -> PathBuf {
        self.dir.join(COPIES).join(format!("{build}.sdt"))
    }

    /// The private copy of a page that waits, by the number of its request. The build that a request names is a claim until the page is
    /// checked: a copy under that name could take the place of the approved page of somebody else.
    fn waiting_copy(&self, signed: &SignedRequest) -> PathBuf {
        self.dir.join(COPIES).join(format!("request-{}.sdt", hex(&signed.request.id)))
    }

    fn ledger(&self) -> Result<Ledger, Words> {
        Ledger::load(&self.ledger_file()).map_err(|refused| words(&refused))
    }

    /// Changes the ledger, one program at a time.
    fn change<T>(&self, edit: impl FnOnce(&mut Ledger) -> Result<T, Words>) -> Result<T, Words> {
        change_ledger(&self.dir, edit)
    }

    /// The control key. It is made only on a computer that looks after no server yet: where there are servers, they take their records
    /// from a key that exists, and a new one would sign what they refuse.
    fn control(&self, make: bool) -> Result<SigningKeys, Words> {
        let failed = |why: String| Words::new("azworkspace-requests-err-key").arg("why", why);
        let (Some(keyring), Some(home)) = (&self.keyring, &self.home) else { return Err(failed("no keyring".to_string())) };
        let home = Home::new(home.clone());
        let fresh = home.names().is_empty();
        Keychain::in_keyring(keyring.clone()).control_keys(&home, make && fresh).map(|held| held.keys).map_err(|failure| failed(failure.message))
    }

    fn drive(ledger: &Ledger) -> Result<LocalDrive, Words> {
        if ledger.folder.is_empty() {
            return Err(Words::new("azworkspace-requests-err-off"));
        }
        if !Path::new(&ledger.folder).is_dir() {
            return Err(Words::new("azworkspace-requests-err-folder").arg("folder", &ledger.folder));
        }
        Ok(LocalDrive::without_manifest(&ledger.folder).contained())
    }

    /// Whether this computer still takes the requests: another one of the same admin may have taken them on since.
    fn seat(&self, ledger: &Ledger, drive: &LocalDrive) -> Result<(), Words> {
        let card = place::admin(drive, &ledger.me, self.now).map_err(|refused| words(&refused))?;
        if ledger.is_seated(card.as_ref()) {
            Ok(())
        } else {
            Err(Words::new(ELSEWHERE))
        }
    }

    fn live(&self, host: &str) -> Option<u64> {
        self.served.iter().find(|served| served.host == host).and_then(|served| served.live)
    }

    /// The networks that serve a page with these hosts, or the only one there is for a page that none serves yet.
    fn networks(&self, hosts: &[String]) -> Vec<String> {
        let mut networks: Vec<String> = self.served.iter().filter(|served| hosts.contains(&served.host)).flat_map(|served| served.networks.iter().cloned()).collect();
        networks.sort();
        networks.dedup();
        if networks.is_empty() {
            networks.extend(self.only_network.clone());
        }
        networks
    }

    /// The version a page is compared with: the approved one that is live, else the newest approved one, else the file that this
    /// computer deployed last.
    fn base(&self, ledger: &Ledger, host: &str) -> Option<(Package, u64)> {
        if let Some(have) = ledger.base(host, self.live(host)) {
            let key = azlin_sdt::text::unhex::<32>(&have.key)?;
            let package = review::open_file(&self.copy(&have.build), Some(key), AZPROXY_VERSION).ok()?;
            return (hex(&package.file.build_id) == have.build).then_some((package, have.at));
        }
        let file = Home::new(self.home.clone()?).build_file(host);
        let package = file.is_file().then(|| review::open_file(&file, None, AZPROXY_VERSION).ok())??;
        let at = package.file.meta.generated.as_ref().map_or(0, |generated| generated.built_at);
        Some((package, at))
    }

    /// Copies the page of a request, checks it, and makes the review.
    fn read(&self, ledger: &Ledger, signed: &SignedRequest) -> Result<Shown, Words> {
        let drive = World::drive(ledger)?;
        let copy = self.waiting_copy(signed);
        place::fetch(&drive, &signed.request, &copy, SdtLimits::default().container_bytes).map_err(|refused| words(&refused))?;
        let checked = review::open_package(&copy, signed, AZPROXY_VERSION).and_then(|package| Ok((package, place::fetch_statements(&drive, &signed.request)?)));
        let (package, texts) = match checked {
            Ok(checked) => checked,
            Err(refused) => {
                // what is not the page of the request is not kept
                let _ = std::fs::remove_file(&copy);
                return Err(words(&refused));
            }
        };
        let base = self.base(ledger, &signed.request.host);
        let mut review = Review::of(signed, &package, base.as_ref().map(|(package, at)| (package, *at)));
        ledger.mark_hosts(&mut review, |host| self.live(host));
        let known: Vec<String> = ledger.base(&signed.request.host, self.live(&signed.request.host)).map(|have| have.statements.clone()).unwrap_or_default();
        let texts = match (&package.statements, texts) {
            (None, _) => Texts::None,
            (Some(_), None) => Texts::Missing,
            (Some(manifest), Some(texts)) => {
                let mut read = sql::join(manifest, &texts).map_err(|why| Words::new("azworkspace-requests-err-statements").arg("why", why))?;
                for one in &mut read {
                    one.new = review.base.is_some() && !known.contains(&one.mark);
                }
                Texts::Read(read)
            }
        };
        let hosts = &package.file.meta.site.hosts;
        let others = hosts.iter().filter_map(|host| self.owner(ledger, host).filter(|(key, _)| *key != hex(&signed.publisher)).map(|(_, name)| (host.clone(), name))).collect();
        let lost = ledger.base(&signed.request.host, self.live(&signed.request.host)).filter(|_| review.base.is_none()).map(|have| have.version);
        let hidden = package.file.meta.deploy.first == First::Staged && self.live(&signed.request.host).is_none();
        Ok(Shown { networks: self.networks(hosts), review, texts, others, lost, unknown: Vec::new(), unasked: false, hidden })
    }

    /// What this computer approved for `host` last, by whatever program: `azproxy site approve` in a terminal counts too.
    fn given(&self, host: &str) -> Option<ApprovedBuild> {
        azproxy::approval::remembered(&Home::new(self.home.clone()?), host)
    }

    /// Whether the live version `version` of `host` is one that this computer approved in AzWorkspace, or deployed.
    fn knows(&self, ledger: &Ledger, host: &str, version: u64) -> bool {
        let builds: Vec<&Approved> = ledger.approvals().iter().filter(|have| have.host == host).collect();
        if builds.is_empty() {
            return self.base(ledger, host).is_some_and(|(package, _)| package.file.meta.generated.as_ref().is_some_and(|generated| generated.version == version));
        }
        builds.iter().any(|have| have.version == version) && self.given(host).is_none_or(|given| builds.iter().any(|have| have.build == hex(&given.root)))
    }

    /// Whether a version of this sender may go to these sites without a person: every network answered, and no server holds an approval that
    /// ends it. Another computer of the same admin may have ended it, and this one does not know.
    fn agreed(&self, hosts: &[String], key: &str) -> bool {
        let networks = self.networks(hosts);
        !networks.is_empty() && networks.iter().all(|network| self.pages.standing(network).is_ok_and(|read| read.sites.iter().filter(|site| hosts.contains(&site.host)).all(|site| site.allows(key))))
    }

    /// The sender with this key when they are out.
    fn out_of(&self, key: &str) -> Option<&OutSender> {
        self.out.iter().find(|out| out.key == key)
    }

    /// Who signed a request: the lists of the workspace come before what this computer remembers.
    fn who(&self, ledger: &Ledger, signed: &SignedRequest) -> Who {
        match self.out_of(&hex(&signed.publisher)) {
            Some(out) => Who::Out { name: out.name.clone(), lost: out.lost },
            None => ledger.sender(&signed.publisher, &signed.request.name),
        }
    }

    /// Whether the site `host` still belongs to the sender of `have`, its newest approval here, and later versions follow. The admin may
    /// have given the address to another page since, with azproxy.
    fn still(&self, ledger: &Ledger, have: &Approved) -> bool {
        if self.out_of(&have.key).is_some() {
            return false;
        }
        let Some(given) = self.given(&have.host).filter(|given| given.later && hex(&given.publisher) == have.key) else { return false };
        let root = hex(&given.root);
        // a version that did not reach the servers yet was approved after the one that they hold
        have.build == root || (!have.placed && ledger.approvals().iter().any(|before| before.host == have.host && before.build == root))
    }

    /// Asks the servers what is at the addresses of a page now. An address with a live page that nobody approved on this computer is said:
    /// approving takes it over, with the files and the secrets that the servers keep for it.
    fn ask_servers(&self, ledger: &Ledger, shown: &mut Shown) {
        let hosts: Vec<String> = shown.review.hosts().into_iter().map(str::to_string).collect();
        let mut live: Vec<(String, u64)> = hosts.iter().filter_map(|host| Some((host.clone(), self.live(host)?))).collect();
        shown.unasked |= shown.networks.is_empty();
        for network in &shown.networks {
            match self.pages.read_sites(network) {
                Ok(sites) => {
                    shown.unasked |= sites.iter().flat_map(|site| &site.proxies).any(|proxy| !proxy.reachable);
                    for site in sites.iter().filter(|site| hosts.contains(&site.host)) {
                        live.extend(site.proxies.iter().filter_map(|proxy| proxy.live).max().map(|version| (site.host.clone(), version)));
                    }
                }
                Err(_) => shown.unasked = true,
            }
        }
        for (host, version) in live {
            if !self.knows(ledger, &host, version) && !shown.unknown.iter().any(|(known, _)| *known == host) {
                shown.unknown.push((host, version));
            }
        }
        shown.hidden &= shown.unknown.is_empty();
    }

    /// Whose page a site has now, as far as this computer knows: the key in digits, and the name or the code of the key.
    fn owner(&self, ledger: &Ledger, host: &str) -> Option<(String, String)> {
        let key = match ledger.base(host, self.live(host)) {
            Some(have) => have.key.clone(),
            None => {
                let (package, _) = self.base(ledger, host)?;
                hex(&package.file.sig.publisher)
            }
        };
        let name = ledger.name_of(&key).map_or_else(|| azlin_sdt::text::unhex::<32>(&key).map(|id| azlin_page_approval::code_of(&id)).unwrap_or_default(), str::to_string);
        Some((key, name))
    }

    /// Takes away the private copies that nothing needs any more: the page of a request that does not wait, of a version that is not kept.
    fn sweep(&self, ledger: &Ledger, inbox: &Inbox) {
        let kept: Vec<String> = ledger.approvals().iter().map(|have| have.build.clone()).chain(inbox.open().map(|signed| format!("request-{}", hex(&signed.request.id)))).collect();
        for entry in std::fs::read_dir(self.dir.join(COPIES)).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.strip_suffix(".sdt").is_some_and(|build| !kept.iter().any(|have| have == build)) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// Puts an approved page on its servers.
    fn put(&self, hosts: &[String], build: &str, version: u64, later: bool) -> Put {
        let networks = self.networks(hosts);
        let mut parts = Vec::with_capacity(networks.len());
        let mut put = Put::default();
        for network in &networks {
            let plan = ApprovePlan { network: network.clone(), hosts: hosts.to_vec(), file: self.copy(build).display().to_string(), version, later };
            match self.pages.approve(&plan) {
                Ok(delivery) => {
                    parts.push(delivery);
                    put.network.get_or_insert_with(|| network.clone());
                }
                Err(error) => {
                    // a network that did not take it is said by its name; the ones that did serve the page by now
                    parts.push(Delivery { missed: vec![network.clone()], ..Delivery::default() });
                    put.trouble.get_or_insert_with(|| error.words());
                }
            }
        }
        put.delivery = (!parts.is_empty()).then(|| Delivery::merged(&parts));
        put
    }

    /// Answers a request. The page is the private copy that was shown: its digest is taken again, and what it says is held against the
    /// request again. The answer is written down before a server hears of it: a server that takes the approval and fails after it never
    /// holds a page that this computer calls refused. What did not reach the servers stays on the list of the pages to be put there.
    fn answer(&self, signed: &SignedRequest, say: &Say, by_rule: bool) -> Result<Did, Words> {
        let request = &signed.request;
        let ledger = self.ledger()?;
        let drive = World::drive(&ledger)?;
        let keys = self.control(false)?;
        if fingerprint(&keys.verify_keys()) != ledger.me {
            return Err(Words::new("azworkspace-requests-err-other-admin"));
        }
        self.seat(&ledger, &drive)?;
        let inbox = ledger.inbox(&drive, &ledger.me, self.now).map_err(|refused| words(&refused))?;
        // the request must still wait: it was not taken back, answered elsewhere, or replaced since it was opened
        if !inbox.items.iter().any(|item| item.signed == *signed && item.standing == Standing::Open) {
            return Err(Words::new("azworkspace-requests-err-changed"));
        }
        let build = hex(&request.build);
        let mut did = Did { host: request.host.clone(), hosts: vec![request.host.clone()], site: String::new(), version: request.version, approved: false, delivery: None, network: None, sender: None, unsaid: false, ended: false, trouble: None };
        let mut approval = None;
        let verdict = match say {
            Say::Refuse { reason } => Verdict::Refused { reason: reason.clone() },
            Say::Approve { later, compared, despite } => {
                let who = self.who(&ledger, signed);
                // somebody who is out: this one page, said twice, and never the ones after it
                if matches!(who, Who::Out { .. }) && (*later || !despite) {
                    return Err(Words::new("azworkspace-requests-err-out"));
                }
                if !matches!(who, Who::Known(_)) && !compared {
                    return Err(Words::new("azworkspace-requests-err-compare"));
                }
                let waiting = self.waiting_copy(signed);
                let package = review::open_package(&waiting, signed, AZPROXY_VERSION).map_err(|refused| words(&refused))?;
                // from here on the page is known to be its build, and it is kept under it
                std::fs::copy(&waiting, self.copy(&build)).map_err(|error| words(&Refused::new("disk", error.to_string())))?;
                let statements = match (&package.statements, place::fetch_statements(&drive, request).map_err(|refused| words(&refused))?) {
                    (Some(manifest), Some(texts)) => sql::join(manifest, &texts).map_err(|why| Words::new("azworkspace-requests-err-statements").arg("why", why))?.into_iter().map(|one| one.mark).collect(),
                    _ => Vec::new(),
                };
                did.hosts.clone_from(&package.file.meta.site.hosts);
                did.site = azlin_page_approval::asks::shown(&package.file.meta.site.name);
                did.approved = true;
                approval = Some((statements, *later));
                Verdict::Approved { later: *later }
            }
        };
        let decision = Decision { id: request.id, build: request.build, verdict, by: ledger.name.clone(), at: self.now };
        let text = decision.sign(&keys, &mut OsRng).map_err(|refused| words(&refused))?;
        let out = self.out_of(&hex(&signed.publisher));
        // from here to the last server no sender goes out in between
        let _signing = if approval.is_some() { Some(hold_signing(&self.dir)?) } else { None };
        let compared = matches!(say, Say::Approve { compared: true, .. });
        let gone = self.change(|ledger| {
            let mut gone = Vec::new();
            if let Some((statements, later)) = &approval {
                let later = *later;
                // the sender went out while the page was checked: nothing of it is signed
                let known = matches!(ledger.sender(&signed.publisher, &request.name), Who::Known(_));
                if out.is_none() && (ledger.ended_since(&hex(&signed.publisher), self.now) || (!known && !compared)) {
                    return Err(Words::new("azworkspace-requests-err-changed"));
                }
                if out.is_none() && !matches!(ledger.sender(&signed.publisher, &request.name), Who::Known(_)) {
                    ledger.trust(&signed.publisher, &request.name, self.now).map_err(|refused| words(&refused))?;
                }
                for host in &did.hosts {
                    gone.extend(ledger.approve(Approved { host: host.clone(), key: hex(&signed.publisher), version: request.version, build: build.clone(), later, at: self.now, statements: statements.clone(), by_rule, placed: false }));
                }
            }
            ledger.close(request, Some(text), self.now);
            Ok(gone)
        })?;
        if let Some((_, later)) = approval {
            did.sender = out.is_none().then(|| (hex(&signed.publisher), request.name.clone()));
            let put = self.put(&did.hosts, &build, request.version, later);
            (did.network, did.delivery, did.trouble) = (put.network, put.delivery, put.trouble);
        }
        did.unsaid = self.change(|ledger| {
            if did.delivery.as_ref().is_some_and(Delivery::complete) {
                ledger.mark_placed(&build, true);
            }
            Ok(ledger.deliver(&drive) > 0)
        })?;
        for old in gone {
            let _ = std::fs::remove_file(self.copy(&old));
        }
        let _ = std::fs::remove_file(self.waiting_copy(signed));
        Ok(did)
    }

    /// The approved page `build` goes on the servers that serve its site by now.
    fn place(&self, build: &str) -> Result<Did, Words> {
        let _signing = hold_signing(&self.dir)?;
        let ledger = self.ledger()?;
        if let Ok(drive) = World::drive(&ledger) {
            self.seat(&ledger, &drive)?;
        }
        // only the newest approval of a site: an older one would put an older page back
        let have = ledger.newest().into_iter().find(|have| have.build == build).cloned().ok_or_else(|| Words::new("azworkspace-requests-err-changed"))?;
        if self.out_of(&have.key).is_some() {
            return Err(Words::new("azworkspace-requests-err-out-place").arg("host", &have.host));
        }
        let key = azlin_sdt::text::unhex::<32>(&have.key);
        let package = review::open_file(&self.copy(build), key, AZPROXY_VERSION).map_err(|refused| words(&refused))?;
        if hex(&package.file.build_id) != have.build {
            return Err(words(&Refused::new("other-file", "the copy is another page")));
        }
        // a site of this page that has a newer approval keeps it
        let hosts = ledger.hosts_of(build);
        let put = self.put(&hosts, build, have.version, have.later);
        let Some(delivery) = put.delivery else { return Err(Words::new("azworkspace-requests-no-server").arg("host", &have.host)) };
        self.change(|ledger| {
            ledger.mark_placed(build, delivery.complete());
            Ok(())
        })?;
        Ok(Did { host: have.host, hosts, site: azlin_page_approval::asks::shown(&package.file.meta.site.name), version: have.version, approved: true, delivery: Some(delivery), network: put.network, sender: None, unsaid: false, ended: false, trouble: put.trouble })
    }

    /// Ends the rule for the later versions of the page `build`: here at once, and on the servers by a new approval of the same build.
    fn ask_again(&self, build: &str) -> Result<Did, Words> {
        self.change(|ledger| {
            if !ledger.newest().iter().any(|have| have.build == build) {
                return Err(Words::new("azworkspace-requests-err-changed"));
            }
            ledger.ask_again(build);
            Ok(())
        })?;
        Ok(Did { ended: true, ..self.place(build)? })
    }

    fn seen(&self, ledger: &Ledger, inbox: Inbox, code: String) -> Seen {
        let items = inbox.items.into_iter().map(|item| Item { who: self.who(ledger, &item.signed), signed: item.signed, standing: item.standing }).collect();
        let pages = |wanted: fn(&Approved) -> bool| {
            let mut list: Vec<Waiting> = Vec::new();
            for have in ledger.newest().into_iter().filter(|have| wanted(have)) {
                if !list.iter().any(|one| one.build == have.build) {
                    list.push(Waiting { build: have.build.clone(), host: have.host.clone(), version: have.version });
                }
            }
            list
        };
        let (waiting, following) = (pages(|have| !have.placed), pages(|have| have.later));
        Seen { me: Some(Me { name: ledger.name.clone(), folder: ledger.folder.clone(), code }), items, waiting, following, unreadable: inbox.unreadable, more: inbox.more, followed: Vec::new() }
    }

    /// Looks at the folder. A request that asks for nothing new goes live by the rule that the admin chose with an earlier approval.
    fn look(&self) -> Result<Seen, Words> {
        let ledger = self.ledger()?;
        if ledger.folder.is_empty() {
            return Ok(Seen::default());
        }
        let drive = World::drive(&ledger)?;
        self.seat(&ledger, &drive)?;
        let code = azlin_page_approval::code_of(ledger.me.as_bytes());
        let inbox = ledger.inbox(&drive, &ledger.me, self.now).map_err(|refused| words(&refused))?;
        self.change(|ledger| {
            ledger.deliver(&drive);
            ledger.settle(&inbox, self.now);
            Ok(())
        })?;
        self.sweep(&ledger, &inbox);
        let mut answered = false;
        let mut arrived = Vec::new();
        // a version that followed by the rule while a server was away goes there without a person as well
        if self.keyring.is_some() {
            let mut behind: Vec<String> = ledger.newest().into_iter().filter(|have| have.by_rule && !have.placed).map(|have| have.build.clone()).filter(|build| ledger.newest().into_iter().filter(|have| have.build == *build).all(|have| self.still(&ledger, have) && self.agreed(&ledger.hosts_of(build), &have.key))).collect();
            behind.dedup();
            arrived.extend(behind.iter().filter_map(|build| self.place(build).ok()));
        }
        for signed in inbox.open() {
            // an answer in this very loop may have changed it
            let ledger = self.ledger()?;
            let may = ledger.base(&signed.request.host, None).is_some_and(|have| have.later && have.key == hex(&signed.publisher) && signed.request.version > have.version);
            if !may || self.out_of(&hex(&signed.publisher)).is_some() {
                continue;
            }
            // whatever does not work here waits for the admin, who sees why when the request is opened
            let Ok(mut shown) = self.read(&ledger, signed) else { continue };
            let ids: Option<Vec<String>> = match &shown.texts {
                Texts::None => Some(Vec::new()),
                Texts::Read(read) => Some(read.iter().map(|one| one.mark.clone()).collect()),
                Texts::Missing => None,
            };
            let hosts: Vec<String> = shown.review.hosts().into_iter().map(str::to_string).collect();
            let still = ledger.newest().into_iter().filter(|have| hosts.contains(&have.host)).all(|have| self.still(&ledger, have));
            if still && ids.is_some_and(|ids| ledger.follows(&shown.review, &ids)) {
                // the address may have been given to another page on another computer: the servers say what is live there
                self.ask_servers(&ledger, &mut shown);
                if !shown.unknown.is_empty() || !self.agreed(&hosts, &hex(&signed.publisher)) {
                    continue;
                }
                if let Ok(did) = self.answer(signed, &Say::Approve { later: true, compared: false, despite: false }, true) {
                    answered = true;
                    arrived.push(did);
                }
            }
        }
        // only what every server serves is called live; the rest is on the list of the pages that a server misses
        let followed = arrived.into_iter().filter(|did| did.delivery.as_ref().is_some_and(Delivery::complete)).map(|did| (did.host, did.version)).collect();
        let ledger = self.ledger()?;
        let inbox = if answered { ledger.inbox(&drive, &ledger.me, self.now).map_err(|refused| words(&refused))? } else { inbox };
        Ok(Seen { followed, ..self.seen(&ledger, inbox, code) })
    }

    fn take(&self, folder: &str, name: &str) -> Result<Seen, Words> {
        let folder = folder.trim();
        if !Path::new(folder).is_absolute() || !Path::new(folder).is_dir() {
            return Err(Words::new("azworkspace-requests-err-folder").arg("folder", folder));
        }
        if azlin_page_approval::plain(name, azlin_page_approval::request::MAX_NAME).is_empty() {
            return Err(Words::new("azworkspace-requests-err-name"));
        }
        let keys = self.control(true)?;
        let (card, text) = Card::sign(name, &keys, self.now, &mut OsRng).map_err(|refused| words(&refused))?;
        let drive = LocalDrive::without_manifest(folder).contained();
        let before = place::admin(&drive, &card.id, self.now).map_err(|refused| words(&refused))?;
        place::put_admin(&drive, &card, &text).map_err(|refused| words(&refused))?;
        self.change(|ledger| {
            let moved = !ledger.is_seated(before.as_ref());
            ledger.take(&card, folder, moved);
            Ok(())
        })?;
        self.look()
    }

    fn stop(&self) -> Result<Seen, Words> {
        let ledger = self.ledger()?;
        if let Ok(drive) = World::drive(&ledger) {
            // the card of another computer stays
            if self.seat(&ledger, &drive).is_ok() {
                place::remove_admin(&drive, &ledger.me).map_err(|refused| words(&refused))?;
            }
        }
        self.change(|ledger| {
            ledger.folder.clear();
            Ok(())
        })?;
        Ok(Seen::default())
    }
}

/// Does `work`.
pub(crate) fn run(world: &World, work: Work) -> Answer {
    match work {
        Work::Look => Answer::Seen(world.look().map(Box::new)),
        Work::Take { folder, name } => Answer::Seen(world.take(&folder, &name).map(Box::new)),
        Work::Stop => Answer::Seen(world.stop().map(Box::new)),
        Work::Read { signed } => {
            let read = || -> Result<Shown, Words> {
                let ledger = world.ledger()?;
                let mut shown = world.read(&ledger, &signed)?;
                world.ask_servers(&ledger, &mut shown);
                Ok(shown)
            };
            Answer::Read { id: signed.request.id, result: read().map(Box::new) }
        }
        Work::Answer { signed, say } => Answer::Did { id: Some(signed.request.id), result: world.answer(&signed, &say, false).map(Box::new) },
        Work::Place { build } => Answer::Did { id: None, result: world.place(&build).map(Box::new) },
        Work::AskAgain { build } => Answer::Did { id: None, result: world.ask_again(&build).map(Box::new) },
    }
}

#[cfg(all(test, unix))] // the test plays the server
#[path = "ws_requests_work_test.rs"]
mod ws_requests_work_test;
