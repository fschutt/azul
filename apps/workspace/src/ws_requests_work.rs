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
    review::{self, Package, Review},
    Refused,
};
use azlin_sdt::{filelock, pack::AZPROXY_VERSION, text::hex, Limits as SdtLimits};
use azproxy::{home::Home, keychain::Keychain};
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
    pub(crate) now: u64,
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
    /// Puts an approved page on the servers that serve the site now.
    Place { build: String },
}

/// What the admin says to a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Say {
    /// `compared`: the code of a new sender was compared with the person.
    Approve { later: bool, compared: bool },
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

/// An approved page that no server has yet.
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
    /// The drive did not take the answer yet: the next look tries again.
    pub(crate) unsaid: bool,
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
        let file = self.ledger_file();
        std::fs::create_dir_all(&self.dir).map_err(|error| words(&Refused::new("disk", error.to_string())))?;
        let _held = filelock::hold(&filelock::beside(&file)).map_err(|error| words(&Refused::new("disk", error.detail)))?;
        let mut ledger = self.ledger()?;
        let before = ledger.clone();
        let value = edit(&mut ledger)?;
        if ledger != before {
            ledger.save(&file).map_err(|refused| words(&refused))?;
        }
        Ok(value)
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
        let review = Review::of(signed, &package, base.as_ref().map(|(package, at)| (package, *at)));
        let known: Vec<String> = ledger.base(&signed.request.host, self.live(&signed.request.host)).map(|have| have.statements.clone()).unwrap_or_default();
        let texts = match (&package.statements, texts) {
            (None, _) => Texts::None,
            (Some(_), None) => Texts::Missing,
            (Some(manifest), Some(texts)) => {
                let mut read = sql::join(manifest, &texts).map_err(|why| Words::new("azworkspace-requests-err-statements").arg("why", why))?;
                for one in &mut read {
                    one.new = review.base.is_some() && !known.contains(&one.id);
                }
                Texts::Read(read)
            }
        };
        let hosts = &package.file.meta.site.hosts;
        let others = hosts.iter().filter_map(|host| self.owner(ledger, host).filter(|(key, _)| *key != hex(&signed.publisher)).map(|(_, name)| (host.clone(), name))).collect();
        let lost = ledger.base(&signed.request.host, self.live(&signed.request.host)).filter(|_| review.base.is_none()).map(|have| have.version);
        Ok(Shown { networks: self.networks(hosts), review, texts, others, lost })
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

    /// Puts an approved page on its servers. `None` when no network serves it.
    fn put(&self, hosts: &[String], build: &str, version: u64, later: bool) -> Result<Option<(String, Delivery)>, Words> {
        let networks = self.networks(hosts);
        let mut parts = Vec::with_capacity(networks.len());
        for network in &networks {
            let plan = ApprovePlan { network: network.clone(), hosts: hosts.to_vec(), file: self.copy(build).display().to_string(), version, later };
            parts.push(self.pages.approve(&plan).map_err(|error| error.words())?);
        }
        Ok(networks.first().map(|network| (network.clone(), Delivery::merged(&parts))))
    }

    /// Answers a request. The page is the private copy that was shown: its digest is taken again, and what it says is held against the
    /// request again. Nothing is kept when no server took it, so the admin can press the button again.
    fn answer(&self, signed: &SignedRequest, say: &Say, by_rule: bool) -> Result<Did, Words> {
        let request = &signed.request;
        let ledger = self.ledger()?;
        let drive = World::drive(&ledger)?;
        let keys = self.control(false)?;
        if fingerprint(&keys.verify_keys()) != ledger.me {
            return Err(Words::new("azworkspace-requests-err-other-admin"));
        }
        let inbox = ledger.inbox(&drive, &ledger.me, self.now).map_err(|refused| words(&refused))?;
        // the request must still wait: it was not taken back, answered elsewhere, or replaced since it was opened
        if !inbox.items.iter().any(|item| item.signed == *signed && item.standing == Standing::Open) {
            return Err(Words::new("azworkspace-requests-err-changed"));
        }
        let build = hex(&request.build);
        let mut did = Did { host: request.host.clone(), hosts: vec![request.host.clone()], site: String::new(), version: request.version, approved: false, delivery: None, network: None, unsaid: false };
        let mut approval = None;
        let verdict = match say {
            Say::Refuse { reason } => Verdict::Refused { reason: reason.clone() },
            Say::Approve { later, compared } => {
                if !matches!(ledger.sender(&signed.publisher, &request.name), Who::Known(_)) && !compared {
                    return Err(Words::new("azworkspace-requests-err-compare"));
                }
                let waiting = self.waiting_copy(signed);
                let package = review::open_package(&waiting, signed, AZPROXY_VERSION).map_err(|refused| words(&refused))?;
                // from here on the page is known to be its build, and it is kept under it
                std::fs::copy(&waiting, self.copy(&build)).map_err(|error| words(&Refused::new("disk", error.to_string())))?;
                let statements = match (&package.statements, place::fetch_statements(&drive, request).map_err(|refused| words(&refused))?) {
                    (Some(manifest), Some(texts)) => sql::join(manifest, &texts).map_err(|why| Words::new("azworkspace-requests-err-statements").arg("why", why))?.into_iter().map(|one| one.id).collect(),
                    _ => Vec::new(),
                };
                did.hosts.clone_from(&package.file.meta.site.hosts);
                did.site = azlin_page_approval::asks::shown(&package.file.meta.site.name);
                did.approved = true;
                if let Some((network, delivery)) = self.put(&did.hosts, &build, request.version, *later)? {
                    did.network = Some(network);
                    did.delivery = Some(delivery);
                }
                approval = Some((statements, *later));
                Verdict::Approved { later: *later }
            }
        };
        let decision = Decision { id: request.id, build: request.build, verdict, by: ledger.name.clone(), at: self.now };
        let text = decision.sign(&keys, &mut OsRng).map_err(|refused| words(&refused))?;
        let (gone, unsaid) = self.change(|ledger| {
            let mut gone = Vec::new();
            if let Some((statements, later)) = approval {
                if !matches!(ledger.sender(&signed.publisher, &request.name), Who::Known(_)) {
                    ledger.trust(&signed.publisher, &request.name, self.now).map_err(|refused| words(&refused))?;
                }
                for host in &did.hosts {
                    gone.extend(ledger.approve(Approved { host: host.clone(), key: hex(&signed.publisher), version: request.version, build: build.clone(), later, at: self.now, statements: statements.clone(), by_rule, placed: did.delivery.is_some() }));
                }
            }
            ledger.close(request, Some(text), self.now);
            Ok((gone, ledger.deliver(&drive) > 0))
        })?;
        did.unsaid = unsaid;
        for old in gone {
            let _ = std::fs::remove_file(self.copy(&old));
        }
        let _ = std::fs::remove_file(self.waiting_copy(signed));
        Ok(did)
    }

    /// The approved page `build` goes on the servers that serve its site by now.
    fn place(&self, build: &str) -> Result<Did, Words> {
        let ledger = self.ledger()?;
        let have = ledger.approvals().iter().rev().find(|have| have.build == build).cloned().ok_or_else(|| Words::new("azworkspace-requests-err-changed"))?;
        let key = azlin_sdt::text::unhex::<32>(&have.key);
        let package = review::open_file(&self.copy(build), key, AZPROXY_VERSION).map_err(|refused| words(&refused))?;
        if hex(&package.file.build_id) != have.build {
            return Err(words(&Refused::new("other-file", "the copy is another page")));
        }
        let hosts = package.file.meta.site.hosts.clone();
        let Some((network, delivery)) = self.put(&hosts, build, have.version, have.later)? else { return Err(Words::new("azworkspace-requests-no-server").arg("host", &have.host)) };
        self.change(|ledger| {
            ledger.mark_placed(build);
            Ok(())
        })?;
        Ok(Did { host: have.host, hosts, site: azlin_page_approval::asks::shown(&package.file.meta.site.name), version: have.version, approved: true, delivery: Some(delivery), network: Some(network), unsaid: false })
    }

    fn seen(&self, ledger: &Ledger, inbox: Inbox, code: String) -> Seen {
        let items = inbox.items.into_iter().map(|item| Item { who: ledger.sender(&item.signed.publisher, &item.signed.request.name), signed: item.signed, standing: item.standing }).collect();
        let mut waiting: Vec<Waiting> = Vec::new();
        for have in ledger.approvals().iter().rev().filter(|have| !have.placed) {
            if ledger.base(&have.host, None) == Some(have) && !waiting.iter().any(|one| one.build == have.build) {
                waiting.push(Waiting { build: have.build.clone(), host: have.host.clone(), version: have.version });
            }
        }
        Seen { me: Some(Me { name: ledger.name.clone(), folder: ledger.folder.clone(), code }), items, waiting, unreadable: inbox.unreadable, more: inbox.more, followed: Vec::new() }
    }

    /// Looks at the folder. A request that asks for nothing new goes live by the rule that the admin chose with an earlier approval.
    fn look(&self) -> Result<Seen, Words> {
        let ledger = self.ledger()?;
        if ledger.folder.is_empty() {
            return Ok(Seen::default());
        }
        let drive = World::drive(&ledger)?;
        let code = azlin_page_approval::code_of(ledger.me.as_bytes());
        self.change(|ledger| {
            ledger.deliver(&drive);
            Ok(())
        })?;
        let inbox = ledger.inbox(&drive, &ledger.me, self.now).map_err(|refused| words(&refused))?;
        self.sweep(&ledger, &inbox);
        let mut followed = Vec::new();
        for signed in inbox.open() {
            let may = ledger.base(&signed.request.host, None).is_some_and(|have| have.later && have.key == hex(&signed.publisher) && signed.request.version > have.version);
            if !may {
                continue;
            }
            // whatever does not work here waits for the admin, who sees why when the request is opened
            let Ok(shown) = self.read(&ledger, signed) else { continue };
            let ids: Option<Vec<String>> = match &shown.texts {
                Texts::None => Some(Vec::new()),
                Texts::Read(read) => Some(read.iter().map(|one| one.id.clone()).collect()),
                Texts::Missing => None,
            };
            if ids.is_some_and(|ids| ledger.follows(&shown.review, &ids)) && self.answer(signed, &Say::Approve { later: true, compared: false }, true).is_ok() {
                followed.push((signed.request.host.clone(), signed.request.version));
            }
        }
        let ledger = self.ledger()?;
        let inbox = if followed.is_empty() { inbox } else { ledger.inbox(&drive, &ledger.me, self.now).map_err(|refused| words(&refused))? };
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
        place::put_admin(&drive, &card, &text).map_err(|refused| words(&refused))?;
        self.change(|ledger| {
            ledger.name.clone_from(&card.name);
            ledger.folder = folder.to_string();
            ledger.me.clone_from(&card.id);
            Ok(())
        })?;
        self.look()
    }

    fn stop(&self) -> Result<Seen, Words> {
        let ledger = self.ledger()?;
        if let Ok(drive) = World::drive(&ledger) {
            place::remove_admin(&drive, &ledger.me).map_err(|refused| words(&refused))?;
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
        Work::Read { signed } => Answer::Read { id: signed.request.id, result: world.ledger().and_then(|ledger| world.read(&ledger, &signed)).map(Box::new) },
        Work::Answer { signed, say } => Answer::Did { id: Some(signed.request.id), result: world.answer(&signed, &say, false).map(Box::new) },
        Work::Place { build } => Answer::Did { id: None, result: world.place(&build).map(Box::new) },
    }
}

#[cfg(test)]
#[path = "ws_requests_work_test.rs"]
mod ws_requests_work_test;
