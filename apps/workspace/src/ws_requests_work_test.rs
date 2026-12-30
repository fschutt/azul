//! Two people, one shared folder and a proxy of its own: a person sends pages, the admin answers them, and the proxy holds what it holds
//! by the signed records alone. The proxy is the library of azproxy over a folder of the test (`--root` in place of `--network`).

use std::sync::Mutex;

use azlin_page_approval::{
    request::Request,
    sent::{self, Sent, State},
};
use azlin_sdt::{
    pack::{self, FixedLedger},
    OwnerKeys, Suite,
};
use azproxy::{control, records, store::Store};
use azul_storage::{
    ctl::Quiet,
    keyring::MemoryKeyring,
    testing::TempDir,
};
use azworkspace_core::{
    pages_backend::{PagesError, ProxySite, SiteReport},
    pages_standing::{StandingRead, StandingSite},
};

use super::*;
use crate::ws_connect_real::AzproxyConnect;

const HOST: &str = "shop.example.org";
const CLOSED: &str = "\n[[header]]\nmatch = \"/*\"\nset = { Content-Security-Policy = \"default-src 'self'; form-action 'self'\" }\n";
const WIDER: &str = "\n[[header]]\nmatch = \"/*\"\nset = { Content-Security-Policy = \"default-src 'self'; form-action 'self'; connect-src 'self' https://api.example.net\" }\n";

/// The servers: one proxy over a folder. It counts the calls, and it can be down.
struct LocalPages {
    azproxy: AzproxyConnect,
    root: PathBuf,
    down: Mutex<bool>,
    /// A second server of the network that does not answer.
    lame: Mutex<bool>,
}

impl PagesBackend for LocalPages {
    fn is_sample(&self) -> bool {
        false
    }
    fn approve(&self, plan: &ApprovePlan) -> Result<Delivery, PagesError> {
        if *self.down.lock().unwrap() || plan.network == "dark" {
            return Err(PagesError::Unreachable);
        }
        for args in plan.approve_args().into_iter().chain(plan.deploy_args()) {
            let args: Vec<String> = args.into_iter().map(|word| if word == "--network" { "--root".to_string() } else if word == plan.network { self.root.display().to_string() } else { word }).collect();
            let ran = self.azproxy.run(self.azproxy.keychain().unwrap(), &args, None);
            if ran.status != 0 {
                return Err(PagesError::Failed(format!("{}: {}", ran.why, String::from_utf8_lossy(&ran.out))));
            }
        }
        turn(&self.root);
        let missed = if *self.lame.lock().unwrap() { vec!["two".to_string()] } else { Vec::new() };
        Ok(Delivery { done: vec!["one".to_string()], missed, ..Delivery::default() })
    }
    fn sync_network(&self, _: &azworkspace_core::networks::NetworkSync, _: &azworkspace_core::networks::MemberChange) -> Result<azworkspace_core::pages_backend::Synced, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
    fn read_networks(&self) -> Result<Vec<azworkspace_core::networks::NetworkSync>, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
    fn standing(&self, network: &str) -> Result<StandingRead, PagesError> {
        if *self.down.lock().unwrap() || network == "dark" {
            return Err(PagesError::Unreachable);
        }
        let rows = Store::open(&self.root).and_then(|proxy| azproxy::sitelist::collect(&proxy, azproxy::clock::now(), None)).map_err(|failure| PagesError::Failed(failure.message))?;
        Ok(StandingRead { sites: rows.into_iter().map(|row| StandingSite { proxy: "one".to_string(), host: row.host, live: row.live.map(|live| (live.version, live.root)), approval: row.approval, publisher: row.publisher, follows: row.follows.is_some() }).collect(), silent: Vec::new() })
    }
    fn read_sites(&self, _: &str) -> Result<Vec<SiteReport>, PagesError> {
        if *self.down.lock().unwrap() {
            return Err(PagesError::Unreachable);
        }
        let rows = Store::open(&self.root).and_then(|proxy| azproxy::sitelist::collect(&proxy, azproxy::clock::now(), None)).map_err(|failure| PagesError::Failed(failure.message))?;
        Ok(rows.into_iter().map(|row| SiteReport { host: row.host, proxies: vec![ProxySite { proxy: "one".to_string(), reachable: true, live: row.live.map(|one| one.version), ..ProxySite::default() }] }).collect())
    }
    fn deploy(&self, _: &azworkspace_core::pages_net::DeployPlan, _: &azworkspace_core::pages_net::DeploySource) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
    fn set_mode(&self, _: &azworkspace_core::pages_net::ModePlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
    fn rollout(&self, _: &azworkspace_core::pages_net::RolloutPlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
    fn preview(&self, _: &azworkspace_core::pages_net::PreviewPlan) -> Result<azworkspace_core::pages_backend::PreviewLink, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
    fn revoke_previews(&self, _: &azworkspace_core::pages_net::SitePlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
    fn remove_site(&self, _: &azworkspace_core::pages_net::SitePlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }

    fn pause_site(&self, _: &azworkspace_core::pages_net::SitePlan, _: bool) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
}

/// What a running proxy does by itself: it applies the plans that signed records left.
fn turn(root: &Path) {
    let proxy = Store::open(root).unwrap();
    for host in proxy.site_names() {
        let store = proxy.site(&host).unwrap();
        let live = store.current().unwrap().map(|dir| azproxy::site::Site::load(&dir).unwrap());
        let _ = azproxy::rollout::take(&store, &azproxy::limits::Limits::default(), &azproxy::server::Shared::new(live));
    }
}

struct Bench {
    dir: TempDir,
    world: World,
    pages: Arc<LocalPages>,
    proxy: Store,
    /// The other person.
    owner: OwnerKeys,
    team: LocalDrive,
}

fn bench() -> Bench {
    let dir = TempDir::new("azworkspace-requests");
    let team = dir.path().join("team");
    std::fs::create_dir_all(&team).unwrap();
    let home = dir.path().join("azproxy");
    let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let root = dir.path().join("proxy");
    azproxy::commands::keygen(&root, azproxy::commands::Keys::Missing, &mut Vec::new()).unwrap();
    let proxy = Store::open(&root).unwrap();
    let control = Keychain::in_keyring(keyring.clone()).control_keys(&Home::new(home.clone()), true).unwrap();
    control::trust(&proxy, &records::public_text(&control.keys.verify_keys()), false).unwrap();
    let pages = Arc::new(LocalPages { azproxy: AzproxyConnect::at(home.clone(), dir.path().join("ssh"), Some(keyring.clone())), root, down: Mutex::new(false), lame: Mutex::new(false) });
    let world = World {
        dir: dir.path().join("workspace"),
        keyring: Some(keyring),
        home: Some(home),
        pages: pages.clone(),
        served: vec![Served { host: HOST.to_string(), networks: vec!["main".to_string()], live: None }],
        only_network: None,
        out: Vec::new(),
        now: azproxy::clock::now(),
    };
    Bench { owner: OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap(), team: LocalDrive::new(team), pages, proxy, world, dir }
}

impl Bench {
    /// A page of `owner`, packaged from a folder as AzDrive does it.
    fn page(&self, owner: &OwnerKeys, version: u64, more: &str, body: &str) -> PathBuf {
        let folder = self.dir.path().join(format!("site-{version}"));
        // start with an empty folder: packing an earlier page of the same version has left an azproxy.json in it
        if folder.exists() {
            std::fs::remove_dir_all(&folder).unwrap();
        }
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("sdt.toml"), format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"{HOST}\"]\nkind = \"static\"\n{more}")).unwrap();
        std::fs::write(folder.join("index.html"), body).unwrap();
        let out = self.dir.path().join(format!("page-{version}.sdt"));
        let request = pack::Request { folder: &folder, out: &out, version: Some(version), allow: &[], now: self.world.now, until: None, generator: "test", program_version: AZPROXY_VERSION, browser: None };
        let mut ledger = FixedLedger { site_id: [5; 16], highest: None };
        pack::pack(&request, &mut ledger, owner, &SdtLimits::default(), &mut OsRng).unwrap();
        out
    }

    fn send(&self, version: u64, more: &str) -> Sent {
        let page = self.page(&self.owner, version, more, &format!("<h1>version {version}</h1>"));
        let card = place::admins(&self.team, self.world.now).unwrap().remove(0);
        // each request is a second newer than the one before
        let ask = sent::Ask { page: &page, statements: None, admin: &card, name: "Sam Sender", note: "", days: 7, now: self.world.now + version };
        sent::send(&self.team, "team", &self.owner, &ask, AZPROXY_VERSION, &mut OsRng, &Quiet).unwrap()
    }

    fn take(&self) -> Seen {
        self.world.take(&self.dir.path().join("team").display().to_string(), "Ada Admin").unwrap()
    }

    fn open(&self) -> SignedRequest {
        self.world.look().unwrap().items.into_iter().find(|item| item.standing == Standing::Open).unwrap().signed
    }

    fn read(&self, signed: &SignedRequest) -> Shown {
        self.world.read(&self.world.ledger().unwrap(), signed).unwrap()
    }

    /// Reads the page, as the sheet does before its button works, and approves it.
    fn approve(&self, signed: &SignedRequest, later: bool) -> Result<Did, Words> {
        if !self.world.waiting_copy(signed).exists() {
            let _ = self.world.read(&self.world.ledger().unwrap(), signed);
        }
        self.world.answer(signed, &Say::Approve { later, compared: true, despite: false }, false)
    }

    /// Somebody puts a file on the proxy without AzWorkspace.
    fn accept(&self, file: &Path) -> crate::ws_connect_real::Ran {
        let args: Vec<String> = ["accept", &file.display().to_string(), "--site", HOST, "--root", &self.pages.root.display().to_string()].iter().map(ToString::to_string).collect();
        self.pages.azproxy.run(self.pages.azproxy.keychain().unwrap(), &args, None)
    }

    /// The review as the window asks for it.
    fn review(&self, signed: &SignedRequest) -> Shown {
        match run(&self.world, Work::Read { signed: Box::new(signed.clone()) }) {
            Answer::Read { result, .. } => *result.unwrap(),
            _ => panic!("the answer to another question"),
        }
    }

    /// The version that the proxy serves.
    fn live(&self) -> Option<(u64, String)> {
        let dir = self.proxy.site(HOST).unwrap().current().unwrap()?;
        let site = azproxy::site::Site::load(&dir).unwrap();
        let page = std::fs::read_dir(dir.join("f")).unwrap().flatten().filter_map(|entry| std::fs::read_to_string(entry.path()).ok()).find(|text| text.contains("<h1>")).unwrap_or_default();
        Some((site.version, page))
    }

    fn state(&self, sent: &mut Sent) -> State {
        sent.refresh(&self.team, self.world.now + 100).unwrap();
        sent.state.clone()
    }
}

#[test]
fn a_page_goes_live_when_the_admin_approves_it_and_not_before() {
    let bench = bench();
    assert_eq!(bench.world.look().unwrap(), Seen::default(), "nothing is taken before the admin says so");
    let seen = bench.take();
    assert_eq!((seen.items.len(), seen.me.unwrap().name.as_str()), (0, "Ada Admin"));
    let mut sent = bench.send(1, CLOSED);
    let signed = bench.open();
    let shown = bench.read(&signed);
    assert!(shown.review.base.is_none() && shown.others.is_empty() && shown.networks == ["main"]);
    assert_eq!(bench.live(), None);
    // the code of a new sender comes first
    let early = bench.world.answer(&signed, &Say::Approve { later: true, compared: false, despite: false }, false).unwrap_err();
    assert_eq!(early.key, "azworkspace-requests-err-compare");
    assert_eq!((bench.live(), bench.state(&mut sent)), (None, State::Waiting));
    let did = bench.approve(&signed, true).unwrap();
    assert!(did.approved && did.delivery.is_some() && !did.unsaid);
    assert_eq!(bench.live().unwrap().0, 1);
    assert!(matches!(bench.state(&mut sent), State::Approved { later: true, .. }));
    // an answered request is not answered twice
    assert_eq!(bench.approve(&signed, true).unwrap_err().key, "azworkspace-requests-err-changed");
}

#[test]
fn a_later_version_follows_by_the_rule_and_one_that_asks_for_more_waits() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    let mut two = bench.send(2, CLOSED);
    let seen = bench.world.look().unwrap();
    assert_eq!(seen.followed, [(HOST.to_string(), 2)]);
    assert_eq!(bench.live().unwrap().0, 2);
    assert!(matches!(bench.state(&mut two), State::Approved { .. }));
    let mut three = bench.send(3, WIDER);
    assert!(bench.world.look().unwrap().followed.is_empty());
    assert_eq!((bench.live().unwrap().0, bench.state(&mut three)), (2, State::Waiting));
    let signed = bench.open();
    let shown = bench.read(&signed);
    assert_eq!(shown.review.rows.iter().filter(|row| row.new).map(|row| row.ask.to_string()).collect::<Vec<_>>(), ["outgoing load api.example.net"]);
    assert_eq!(shown.review.base.as_ref().unwrap().version, 2, "it is compared with the version that went live by the rule");
    // the proxy itself holds the same line: the file alone does not get in
    let ran = bench.accept(&bench.world.waiting_copy(&signed));
    assert!(ran.status == 2 && ran.why.contains("sdt-needs-approval"), "{} {}", ran.status, ran.why);
    bench.world.answer(&signed, &Say::Approve { later: false, compared: false, despite: false }, false).unwrap();
    assert_eq!(bench.live().unwrap().0, 3);
    // the rule is off now
    bench.send(4, WIDER);
    assert!(bench.world.look().unwrap().followed.is_empty());
}

#[test]
fn what_was_read_goes_live_and_not_what_lies_on_the_drive_by_then() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    let signed = bench.open();
    bench.read(&signed);
    // another page of the same person is put in its place after the admin has read it
    let other = bench.page(&bench.owner, 1, WIDER, "<h1>swapped</h1>");
    let on_drive = bench.dir.path().join("team").join(place::key(&signed.request.id, place::Part::Page));
    std::fs::copy(&other, &on_drive).unwrap();
    bench.approve(&signed, false).unwrap();
    assert_eq!(bench.live().unwrap(), (1, "<h1>version 1</h1>".to_string()));
    // a page that is swapped before it is read is never shown, and nothing of it stays here
    bench.send(2, CLOSED);
    let second = bench.open();
    std::fs::copy(&other, bench.dir.path().join("team").join(place::key(&second.request.id, place::Part::Page))).unwrap();
    let ledger = bench.world.ledger().unwrap();
    assert_eq!(bench.world.read(&ledger, &second).unwrap_err().key, "azworkspace-requests-err-other-file");
    assert!(!bench.world.waiting_copy(&second).exists());
    // the private copy is checked again when the button is pressed
    std::fs::copy(&other, bench.world.waiting_copy(&second)).unwrap();
    assert_eq!(bench.approve(&second, false).unwrap_err().key, "azworkspace-requests-err-other-file");
}

#[test]
fn a_refusal_has_a_reason_and_a_request_that_was_taken_back_is_not_approved() {
    let bench = bench();
    bench.take();
    let mut one = bench.send(1, CLOSED);
    let signed = bench.open();
    bench.read(&signed);
    assert_eq!(bench.world.answer(&signed, &Say::Refuse { reason: " ".to_string() }, false).unwrap_err().key, "azworkspace-requests-err-reason");
    bench.world.answer(&signed, &Say::Refuse { reason: "Old prices".to_string() }, false).unwrap();
    assert!(matches!(bench.state(&mut one), State::Refused { reason, .. } if reason == "Old prices"));
    assert_eq!(bench.live(), None);
    let mut two = bench.send(2, CLOSED);
    let signed = bench.open();
    bench.read(&signed);
    two.withdraw(&bench.team, &bench.owner, &mut OsRng).unwrap();
    assert_eq!(bench.approve(&signed, false).unwrap_err().key, "azworkspace-requests-err-changed");
    assert_eq!(bench.live(), None);
}

#[test]
fn an_answer_stands_when_the_servers_are_away_and_the_page_goes_there_later() {
    let mut bench = bench();
    bench.take();
    let mut one = bench.send(1, CLOSED);
    let signed = bench.open();
    bench.read(&signed);
    *bench.pages.down.lock().unwrap() = true;
    let did = bench.approve(&signed, false).unwrap();
    assert!(did.trouble.is_some() && did.network.is_none() && bench.live().is_none());
    assert!(matches!(bench.state(&mut one), State::Approved { .. }));
    // a server may hold the approval by now, so the same request cannot be refused any more
    assert_eq!(bench.world.answer(&signed, &Say::Refuse { reason: "Old prices".to_string() }, false).unwrap_err().key, "azworkspace-requests-err-changed");
    let waiting = bench.world.look().unwrap().waiting;
    assert_eq!((waiting.len(), waiting[0].version), (1, 1));
    assert!(bench.world.place(&waiting[0].build).unwrap().trouble.is_some());
    assert_eq!(bench.world.look().unwrap().waiting.len(), 1);
    *bench.pages.down.lock().unwrap() = false;
    assert!(bench.world.place(&waiting[0].build).unwrap().trouble.is_none());
    assert_eq!(bench.live().unwrap().0, 1);
    assert!(bench.world.look().unwrap().waiting.is_empty());
    // no network serves the page
    let served = std::mem::take(&mut bench.world.served);
    bench.send(2, CLOSED);
    let did = bench.approve(&bench.open(), false).unwrap();
    assert!(did.delivery.is_none() && did.trouble.is_none());
    let waiting = bench.world.look().unwrap().waiting;
    assert_eq!((waiting.len(), waiting[0].version, bench.live().unwrap().0), (1, 2, 1));
    assert_eq!(bench.world.place(&waiting[0].build).unwrap_err().key, "azworkspace-requests-no-server");
    bench.world.served = served;
    bench.world.place(&waiting[0].build).unwrap();
    assert_eq!(bench.live().unwrap().0, 2);
    assert!(bench.world.look().unwrap().waiting.is_empty());
}

#[test]
fn nothing_follows_while_the_servers_are_away_and_it_goes_there_when_they_answer() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    let mut two = bench.send(2, CLOSED);
    *bench.pages.down.lock().unwrap() = true;
    let seen = bench.world.look().unwrap();
    assert!(seen.followed.is_empty() && seen.waiting.is_empty(), "somebody may have ended the rule there: nobody knows");
    assert_eq!((bench.live().unwrap().0, bench.state(&mut two)), (1, State::Waiting));
    *bench.pages.down.lock().unwrap() = false;
    let seen = bench.world.look().unwrap();
    assert_eq!((seen.followed.as_slice(), seen.waiting.len()), ([(HOST.to_string(), 2)].as_slice(), 0));
    assert_eq!(bench.live().unwrap().0, 2);
    assert!(bench.world.look().unwrap().followed.is_empty(), "it is said once");
}

#[test]
fn what_a_server_missed_is_not_sent_again_by_itself_when_the_rule_was_ended_there() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    bench.send(2, CLOSED);
    *bench.pages.lame.lock().unwrap() = true;
    assert_eq!(bench.world.look().unwrap().waiting.len(), 1, "a server missed it");
    // another computer of the admin removes the sender; this one does not know
    azproxy::approval::ask_again(&bench.proxy, HOST, &bench.owner.publisher()).unwrap();
    *bench.pages.lame.lock().unwrap() = false;
    let seen = bench.world.look().unwrap();
    assert_eq!((seen.followed.len(), seen.waiting.len()), (0, 1));
    assert!(!azproxy::approval::load(&bench.proxy, HOST).unwrap().unwrap().build.later, "no new approval opened it again");
}

#[test]
fn a_page_that_was_decided_before_the_sender_went_out_is_not_signed_after_it() {
    let mut bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    let mut two = bench.send(2, CLOSED);
    // the servers do not answer at this look, so it does not follow yet
    *bench.pages.down.lock().unwrap() = true;
    let signed = bench.open();
    *bench.pages.down.lock().unwrap() = false;
    bench.read(&signed);
    let key = hex(&bench.owner.publisher());
    // the job of the approval was made with the lists of before
    end_senders(&bench.world.dir, &[key.clone()], bench.world.now + 1).unwrap();
    for compared in [false, true] {
        let say = Say::Approve { later: true, compared, despite: false };
        let why = bench.world.answer(&signed, &say, !compared).unwrap_err().key;
        assert!(why == "azworkspace-requests-err-changed" || (!compared && why == "azworkspace-requests-err-compare"), "{why}");
    }
    assert_eq!((bench.live().unwrap().0, bench.state(&mut two)), (1, State::Waiting));
    // the person is here again: a new look, the code compared, and it works
    bench.world.now += 10;
    bench.world.answer(&signed, &Say::Approve { later: true, compared: true, despite: false }, false).unwrap();
    assert_eq!(bench.live().unwrap().0, 2);
}

#[test]
fn a_page_for_the_address_of_somebody_else_says_so() {
    let mut bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    bench.owner = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    bench.send(9, CLOSED);
    let signed = bench.open();
    assert_eq!(bench.world.look().unwrap().items.iter().find(|item| item.signed == signed).unwrap().who, Who::TakenName);
    assert_eq!(bench.read(&signed).others, [(HOST.to_string(), "Sam Sender".to_string())]);
    assert!(bench.world.look().unwrap().followed.is_empty(), "another key never follows");
}

#[test]
fn a_look_without_the_keyring_reads_the_list_and_carries_nothing_out() {
    let mut bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    bench.send(2, CLOSED);
    let keyring = bench.world.keyring.take();
    let seen = bench.world.look().unwrap();
    assert!(seen.followed.is_empty() && seen.items.iter().any(|item| item.standing == Standing::Open));
    bench.world.keyring = keyring;
    assert_eq!(bench.world.look().unwrap().followed.len(), 1);
}

#[test]
fn a_request_with_its_statements_shows_their_text() {
    let bench = bench();
    bench.take();
    let text = "SELECT id, total FROM orders WHERE id = ?";
    let id = azproxy::sqlgate::allowlist::statement_id(text);
    let handle = azproxy::sqlgate::allowlist::handle_of(b"site key", &id).unwrap();
    let folder = bench.dir.path().join("sql");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("sdt.toml"), format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"{HOST}\"]\nkind = \"static\"\n")).unwrap();
    std::fs::write(folder.join("index.html"), "x").unwrap();
    std::fs::write(folder.join("statements.toml"), format!("format = \"azl-statement-manifest\"\nversion = 1\n\n[[stmt]]\nhandle = \"{handle}\"\nname = \"order\"\nalias = \"main\"\nkind = \"read\"\nparams = 1\norigin = \"scan\"\n")).unwrap();
    let out = bench.dir.path().join("sql.sdt");
    let request = pack::Request { folder: &folder, out: &out, version: Some(1), allow: &[], now: bench.world.now, until: None, generator: "test", program_version: AZPROXY_VERSION, browser: None };
    pack::pack(&request, &mut FixedLedger { site_id: [5; 16], highest: None }, &bench.owner, &SdtLimits::default(), &mut OsRng).unwrap();
    let texts = bench.dir.path().join("texts.toml");
    std::fs::write(&texts, format!("[[stmt]]\nid = \"{id}\"\nhandle = \"{handle}\"\ntemplate = \"{text}\"\n")).unwrap();
    let card = place::admins(&bench.team, bench.world.now).unwrap().remove(0);
    let ask = sent::Ask { page: &out, statements: Some(&texts), admin: &card, name: "Sam Sender", note: "", days: 7, now: bench.world.now };
    sent::send(&bench.team, "team", &bench.owner, &ask, AZPROXY_VERSION, &mut OsRng, &Quiet).unwrap();
    let signed = bench.open();
    let Texts::Read(read) = bench.read(&signed).texts else { panic!("the texts") };
    assert_eq!((read[0].text.as_str(), read[0].tables.join(","), read[0].columns.join(",")), (text, "orders".to_string(), "id,total".to_string()));
    // a text that was changed on the drive is not the one that was sent
    std::fs::write(bench.dir.path().join("team").join(place::key(&signed.request.id, place::Part::Statements)), "[[stmt]]\n").unwrap();
    assert_eq!(bench.world.read(&bench.world.ledger().unwrap(), &signed).unwrap_err().key, "azworkspace-requests-err-other-file");
    assert!(Request::open("").is_err());
}

#[test]
fn a_forged_request_that_names_the_approved_build_does_not_touch_its_copy() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    let first = bench.open();
    bench.read(&first);
    bench.approve(&first, false).expect("it works");
    let kept = bench.world.copy(&hex(&first.request.build));
    let before = std::fs::read(&kept).unwrap();
    // Mallory signs a request that claims Sam's build and carries a page of their own
    let mallory = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let page = bench.page(&mallory, 2, WIDER, "<h1>evil</h1>");
    let (file, size) = place::digest_of(&page).unwrap();
    let request = Request { id: [9; 16], file, size, issued: bench.world.now + 5, until: bench.world.now + 500, ..first.request.clone() };
    let text = request.sign(&mallory, &mut OsRng).unwrap();
    place::put_request(&bench.team, &request.id, &text, &page, None, &Quiet).unwrap();
    let forged = bench.open();
    assert_eq!(forged.request.build, first.request.build);
    let ledger = bench.world.ledger().unwrap();
    assert!(bench.world.read(&ledger, &forged).is_err());
    assert_eq!(std::fs::read(&kept).unwrap(), before, "the approved page is as it was");
    // so the next version is still compared with it, and a copy that is gone is said and never called a first version
    bench.send(3, WIDER);
    let next = bench.world.look().unwrap().items.into_iter().find(|item| item.signed.request.version == 3).unwrap().signed;
    let shown = bench.read(&next);
    assert!(shown.review.base.is_some() && shown.review.rows.iter().any(|row| row.new) && shown.lost.is_none());
    std::fs::remove_file(&kept).unwrap();
    assert_eq!(bench.read(&next).lost, Some(1));
}

impl Bench {
    /// Sends version `version` of a page with one statement. `more` is what the text file says of its values beside the text.
    fn send_statement(&self, version: u64, more: &str) {
        let text = "UPDATE users SET role = ? WHERE id = ?";
        let id = azproxy::sqlgate::allowlist::statement_id(text);
        let handle = azproxy::sqlgate::allowlist::handle_of(b"site key", &id).unwrap();
        let folder = self.dir.path().join(format!("sql-{version}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("sdt.toml"), format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"{HOST}\"]\nkind = \"static\"\n{CLOSED}")).unwrap();
        std::fs::write(folder.join("index.html"), format!("<h1>version {version}</h1>")).unwrap();
        std::fs::write(folder.join("statements.toml"), format!("format = \"azl-statement-manifest\"\nversion = 1\n\n[[stmt]]\nhandle = \"{handle}\"\nname = \"set_role\"\nalias = \"main\"\nkind = \"write\"\norigin = \"scan\"\n")).unwrap();
        let out = self.dir.path().join(format!("sql-{version}.sdt"));
        let request = pack::Request { folder: &folder, out: &out, version: Some(version), allow: &[], now: self.world.now, until: None, generator: "test", program_version: AZPROXY_VERSION, browser: None };
        pack::pack(&request, &mut FixedLedger { site_id: [5; 16], highest: None }, &self.owner, &SdtLimits::default(), &mut OsRng).unwrap();
        let texts = self.dir.path().join(format!("texts-{version}.toml"));
        std::fs::write(&texts, format!("[[stmt]]\nid = \"{id}\"\nhandle = \"{handle}\"\ntemplate = \"{text}\"\n{more}")).unwrap();
        let card = place::admins(&self.team, self.world.now).unwrap().remove(0);
        let ask = sent::Ask { page: &out, statements: Some(&texts), admin: &card, name: "Sam Sender", note: "", days: 7, now: self.world.now + version };
        sent::send(&self.team, "team", &self.owner, &ask, AZPROXY_VERSION, &mut OsRng, &Quiet).unwrap();
    }
}

#[test]
fn a_statement_whose_fixed_value_changes_is_new_and_never_follows() {
    let bench = bench();
    bench.take();
    bench.send_statement(1, "fixed = { 1 = \"user\" }\n");
    let first = bench.open();
    bench.read(&first);
    bench.approve(&first, true).expect("it works");
    // the same statement follows
    bench.send_statement(2, "fixed = { 1 = \"user\" }\n");
    assert_eq!(bench.world.look().unwrap().followed, [(HOST.to_string(), 2)]);
    // the package asks for the same, to the letter; what differs lies in the text file only
    for (version, more) in [(3, "fixed = { 1 = \"admin\" }\n"), (4, "")] {
        bench.send_statement(version, more);
        assert!(bench.world.look().unwrap().followed.is_empty(), "{more:?}");
        let shown = bench.read(&bench.open());
        assert!(shown.review.nothing_new() && !shown.nothing_new(), "the sheet does not call it nothing new: {more:?}");
        let Texts::Read(read) = &shown.texts else { panic!("the texts") };
        assert!(read[0].new);
    }
    assert_eq!(bench.live().unwrap().0, 2);
}

#[test]
fn a_server_or_a_network_that_was_missed_is_brought_up_later() {
    let mut bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    let signed = bench.open();
    bench.read(&signed);
    *bench.pages.lame.lock().unwrap() = true;
    let did = bench.approve(&signed, false).expect("one server took it");
    assert_eq!(did.delivery.unwrap().missed, ["two"]);
    let waiting = bench.world.look().unwrap().waiting;
    assert_eq!(waiting.len(), 1, "it is not on every server");
    bench.world.place(&waiting[0].build).unwrap();
    assert_eq!(bench.world.look().unwrap().waiting.len(), 1, "the server is still off");
    *bench.pages.lame.lock().unwrap() = false;
    bench.world.place(&waiting[0].build).unwrap();
    assert!(bench.world.look().unwrap().waiting.is_empty());
    // of two networks one does not answer: what the other one serves is said, and nobody is told that nothing happened
    bench.world.served[0].networks = vec!["dark".to_string(), "main".to_string()];
    let mut two = bench.send(2, CLOSED);
    let signed = bench.open();
    bench.read(&signed);
    let did = bench.approve(&signed, false).expect("one network took it");
    assert_eq!((did.delivery.unwrap().missed, did.network.as_deref()), (vec!["dark".to_string()], Some("main")));
    assert_eq!(bench.live().unwrap().0, 2);
    assert!(matches!(bench.state(&mut two), State::Approved { .. }));
    // the approval of the version before is not put back in the place of this one
    assert_eq!(bench.world.place(&waiting[0].build).unwrap_err().key, "azworkspace-requests-err-changed");
    assert_eq!(bench.live().unwrap().0, 2);
}

#[test]
fn ask_again_ends_the_rule_here_and_on_the_servers() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    let following = bench.world.look().unwrap().following;
    assert_eq!((following.len(), following[0].host.as_str()), (1, HOST));
    // the servers do not answer: here it holds at once, and the page is on the list of the ones to be put on the servers
    *bench.pages.down.lock().unwrap() = true;
    let did = bench.world.ask_again(&following[0].build).unwrap();
    assert!(did.ended && did.trouble.is_some());
    let seen = bench.world.look().unwrap();
    assert!(seen.following.is_empty() && seen.waiting.len() == 1);
    *bench.pages.down.lock().unwrap() = false;
    let did = bench.world.place(&seen.waiting[0].build).unwrap();
    assert!(did.approved && !did.ended);
    let mut two = bench.send(2, CLOSED);
    assert!(bench.world.look().unwrap().followed.is_empty(), "a version that asks for nothing new waits now");
    assert_eq!(bench.state(&mut two), State::Waiting);
    let ran = bench.accept(&bench.dir.path().join("page-2.sdt"));
    assert!(ran.status == 2 && ran.why.contains("sdt-needs-approval"), "the proxy holds it too: {} {}", ran.status, ran.why);
    assert_eq!(bench.live().unwrap().0, 1);
}

#[test]
fn an_address_with_a_live_page_that_nobody_approved_here_is_said() {
    let bench = bench();
    bench.take();
    // another person put it there from another computer, before anybody spoke of approvals
    let stranger = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let ran = bench.accept(&bench.page(&stranger, 12, CLOSED, "<h1>main site</h1>"));
    assert_eq!(ran.status, 0, "{}", ran.why);
    bench.send(1, CLOSED);
    let signed = bench.open();
    let shown = bench.review(&signed);
    assert_eq!(shown.unknown, [(HOST.to_string(), 12)]);
    assert!(shown.review.base.is_none() && !shown.unasked && !shown.takes_over(), "the page keeps nothing on the server");
    let secret = Row { ask: azlin_page_approval::Ask::new(Group::Secret, &["DB_URL"], None), new: false };
    let mut with = shown.clone();
    with.review.rows.push(secret);
    assert!(with.takes_over());
    *bench.pages.down.lock().unwrap() = true;
    assert!(bench.review(&signed).unasked, "a server that does not answer is no first version");
    *bench.pages.down.lock().unwrap() = false;
    bench.approve(&signed, false).unwrap();
    assert_eq!(bench.live().unwrap().0, 1);
    bench.send(2, CLOSED);
    assert!(bench.review(&bench.open()).unknown.is_empty(), "now it is known");
}

#[test]
fn the_computer_that_took_the_requests_last_answers_them() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    let folder = bench.dir.path().join("team").display().to_string();
    let second = World { dir: bench.dir.path().join("second"), now: bench.world.now + 10, ..bench.world.clone() };
    let seen = second.take(&folder, "Ada Admin").unwrap();
    assert!(seen.items.iter().all(|item| item.standing == Standing::Answered), "what the first one answered is answered");
    let mut two = bench.send(2, CLOSED);
    assert_eq!(bench.world.look().unwrap_err().key, ELSEWHERE);
    assert_eq!(bench.live().unwrap().0, 1, "the rule of the first one does not work any more");
    let signed = second.look().unwrap().items.into_iter().find(|item| item.standing == Standing::Open).unwrap().signed;
    second.answer(&signed, &Say::Refuse { reason: "Old prices".to_string() }, false).unwrap();
    assert!(matches!(bench.state(&mut two), State::Refused { .. }));
    // stop on the first one leaves the card of the second
    bench.world.stop().unwrap();
    assert!(second.look().is_ok());
    // and when the first one takes them back, the refusal holds and nothing follows by itself
    let seen = bench.take();
    assert!(seen.following.is_empty() && seen.items.iter().all(|item| item.standing != Standing::Open));
    bench.send(3, CLOSED);
    assert!(bench.world.look().unwrap().followed.is_empty());
    assert_eq!(bench.live().unwrap().0, 1);
}

#[test]
fn an_address_that_the_admin_gave_to_another_page_with_azproxy_does_not_go_back_by_the_rule() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    // the admin takes the address for a page of their own, in a terminal
    let own = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let page = bench.page(&own, 12, CLOSED, "<h1>own</h1>");
    let file = page.display().to_string();
    for args in [vec!["site", "approve", HOST, &file], vec!["deploy", &file, "--site", HOST]] {
        let args: Vec<String> = args.into_iter().map(str::to_string).chain(["--root".to_string(), bench.pages.root.display().to_string()]).collect();
        let ran = bench.pages.azproxy.run(bench.pages.azproxy.keychain().unwrap(), &args, None);
        assert_eq!(ran.status, 0, "{}", ran.why);
    }
    turn(&bench.pages.root);
    assert_eq!(bench.live().unwrap().0, 12);
    let mut two = bench.send(2, CLOSED);
    assert!(bench.world.look().unwrap().followed.is_empty());
    assert_eq!((bench.live().unwrap().0, bench.state(&mut two)), (12, State::Waiting));
    let shown = bench.review(&bench.open());
    assert_eq!(shown.unknown, [(HOST.to_string(), 12)], "the sheet names the page that would be replaced");
    // the admin may say so all the same
    bench.approve(&bench.open(), true).unwrap();
    assert_eq!(bench.live().unwrap().0, 2);
}

#[test]
fn an_address_that_was_given_away_on_another_computer_does_not_go_back_by_the_rule() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    let remembered = azproxy::approval::remembered(&Home::new(bench.world.home.clone().unwrap()), HOST);
    let own = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let file = bench.page(&own, 12, CLOSED, "<h1>own</h1>").display().to_string();
    for args in [vec!["site", "approve", HOST, &file], vec!["deploy", &file, "--site", HOST]] {
        let args: Vec<String> = args.into_iter().map(str::to_string).chain(["--root".to_string(), bench.pages.root.display().to_string()]).collect();
        assert_eq!(bench.pages.azproxy.run(bench.pages.azproxy.keychain().unwrap(), &args, None).status, 0);
    }
    turn(&bench.pages.root);
    // this computer knows nothing of it: its azproxy folder says what it said before
    azproxy::approval::remember(&Home::new(bench.world.home.clone().unwrap()), HOST, remembered.as_ref()).unwrap();
    bench.send(2, CLOSED);
    assert!(bench.world.look().unwrap().followed.is_empty());
    assert_eq!(bench.live().unwrap().0, 12);
}

#[test]
fn a_page_of_somebody_who_is_out_never_follows_and_is_not_approved_with_one_press() {
    let mut bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    let did = bench.approve(&bench.open(), true).expect("it works");
    let (key, name) = did.sender.unwrap();
    assert_eq!((key.as_str(), name.as_str()), (hex(&bench.owner.publisher()).as_str(), "Sam Sender"));
    // the person is out of the lists; no server heard of it yet
    let mut two = bench.send(2, CLOSED);
    for lost in [false, true] {
        bench.world.out = vec![OutSender { key: key.clone(), name: "Sam Sender".to_string(), lost }];
        let seen = bench.world.look().unwrap();
        assert!(seen.followed.is_empty() && bench.live().unwrap().0 == 1, "what is live stays live, and nothing follows");
        assert_eq!(seen.items.iter().find(|item| item.standing == Standing::Open).unwrap().who, Who::Out { name: "Sam Sender".to_string(), lost });
    }
    let signed = bench.open();
    bench.read(&signed);
    let say = |later, compared, despite| Say::Approve { later, compared, despite };
    for (one, why) in [(say(false, true, false), "err-out"), (say(true, true, true), "err-out"), (say(false, false, true), "err-compare")] {
        assert_eq!(bench.world.answer(&signed, &one, false).unwrap_err().key, format!("azworkspace-requests-{why}"), "{one:?}");
    }
    assert_eq!(bench.state(&mut two), State::Waiting);
    // said twice, this one page goes live, and the ones after it wait
    let did = bench.world.answer(&signed, &say(false, true, true), false).unwrap();
    assert!(did.approved && did.sender.is_none() && bench.live().unwrap().0 == 2);
    let three = bench.send(3, CLOSED);
    assert!(bench.world.look().unwrap().followed.is_empty());
    assert_eq!(bench.accept(&bench.dir.path().join("page-3.sdt")).status, 2, "{}", three.id);
    // nothing of the sender is sent on with a button either
    let build = bench.world.ledger().unwrap().newest()[0].build.clone();
    assert_eq!(bench.world.place(&build).unwrap_err().key, "azworkspace-requests-err-out-place");
}

#[test]
fn a_rule_that_another_computer_ended_on_the_servers_counts_here_too() {
    let bench = bench();
    bench.take();
    bench.send(1, CLOSED);
    bench.approve(&bench.open(), true).expect("it works");
    // the lists of this computer say nothing of it, and its own note says "later" still
    let ended = azproxy::approval::ask_again(&bench.proxy, HOST, &bench.owner.publisher()).unwrap();
    assert!(ended.contains("needs an approval"), "{ended}");
    bench.send(2, CLOSED);
    assert!(bench.world.look().unwrap().followed.is_empty());
    assert_eq!(bench.live().unwrap().0, 1);
}
