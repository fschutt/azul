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
use azworkspace_core::pages_backend::PagesError;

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
}

impl PagesBackend for LocalPages {
    fn is_sample(&self) -> bool {
        false
    }
    fn approve(&self, plan: &ApprovePlan) -> Result<Delivery, PagesError> {
        if *self.down.lock().unwrap() {
            return Err(PagesError::Unreachable);
        }
        for args in plan.approve_args().into_iter().chain([plan.deploy_args()]) {
            let args: Vec<String> = args.into_iter().map(|word| if word == "--network" { "--root".to_string() } else if word == plan.network { self.root.display().to_string() } else { word }).collect();
            let ran = self.azproxy.run(self.azproxy.keychain().unwrap(), &args, None);
            if ran.status != 0 {
                return Err(PagesError::Failed(format!("{}: {}", ran.why, String::from_utf8_lossy(&ran.out))));
            }
        }
        Ok(Delivery { done: vec!["one".to_string()], missed: Vec::new() })
    }
    fn sync_network(&self, _: &azworkspace_core::networks::NetworkSync) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
    fn read_networks(&self) -> Result<Vec<azworkspace_core::networks::NetworkSync>, PagesError> {
        Err(PagesError::NotBuilt("test"))
    }
    fn read_sites(&self, _: &str) -> Result<Vec<azworkspace_core::pages_backend::SiteReport>, PagesError> {
        Err(PagesError::NotBuilt("test"))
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
    let proxy = Store::new(&root);
    azproxy::commands::keygen(&root, &mut Vec::new()).unwrap();
    let control = Keychain::in_keyring(keyring.clone()).control_keys(&Home::new(home.clone()), true).unwrap();
    control::trust(&proxy, &records::public_text(&control.keys.verify_keys()), false).unwrap();
    let pages = Arc::new(LocalPages { azproxy: AzproxyConnect::at(home.clone(), dir.path().join("ssh"), Some(keyring.clone())), root, down: Mutex::new(false) });
    let world = World {
        dir: dir.path().join("workspace"),
        keyring: Some(keyring),
        home: Some(home),
        pages: pages.clone(),
        served: vec![Served { host: HOST.to_string(), networks: vec!["main".to_string()], live: None }],
        only_network: None,
        now: azproxy::clock::now(),
    };
    Bench { owner: OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap(), team: LocalDrive::new(team), pages, proxy, world, dir }
}

impl Bench {
    /// A page of `owner`, packaged from a folder as AzDrive does it.
    fn page(&self, owner: &OwnerKeys, version: u64, more: &str, body: &str) -> PathBuf {
        let folder = self.dir.path().join(format!("site-{version}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("sdt.toml"), format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"{HOST}\"]\nkind = \"static\"\n{more}")).unwrap();
        std::fs::write(folder.join("index.html"), body).unwrap();
        let out = self.dir.path().join(format!("page-{version}.sdt"));
        let request = pack::Request { folder: &folder, out: &out, version: Some(version), allow: &[], now: self.world.now, until: None, generator: "test", program_version: AZPROXY_VERSION };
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

    fn approve(&self, signed: &SignedRequest, later: bool) -> Result<Did, Words> {
        self.world.answer(signed, &Say::Approve { later, compared: true }, false)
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
    let early = bench.world.answer(&signed, &Say::Approve { later: true, compared: false }, false).unwrap_err();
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
    let file = bench.world.waiting_copy(&signed);
    let args: Vec<String> = ["accept", &file.display().to_string(), "--site", HOST, "--root", &bench.pages.root.display().to_string()].iter().map(ToString::to_string).collect();
    let ran = bench.pages.azproxy.run(bench.pages.azproxy.keychain().unwrap(), &args, None);
    assert!(ran.status == 2 && ran.why.contains("sdt-needs-approval"), "{} {}", ran.status, ran.why);
    bench.world.answer(&signed, &Say::Approve { later: false, compared: false }, false).unwrap();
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
fn servers_that_are_down_leave_the_request_open_and_a_page_without_servers_waits() {
    let mut bench = bench();
    bench.take();
    let mut one = bench.send(1, CLOSED);
    let signed = bench.open();
    bench.read(&signed);
    *bench.pages.down.lock().unwrap() = true;
    bench.approve(&signed, false).unwrap_err();
    assert_eq!(bench.state(&mut one), State::Waiting, "nothing is said that is not true");
    *bench.pages.down.lock().unwrap() = false;
    let served = std::mem::take(&mut bench.world.served);
    let did = bench.approve(&signed, false).unwrap();
    assert_eq!((did.delivery, bench.live()), (None, None));
    let waiting = bench.world.look().unwrap().waiting;
    assert_eq!((waiting.len(), waiting[0].version), (1, 1));
    assert_eq!(bench.world.place(&waiting[0].build).unwrap_err().key, "azworkspace-requests-no-server");
    bench.world.served = served;
    bench.world.place(&waiting[0].build).unwrap();
    assert_eq!(bench.live().unwrap().0, 1);
    assert!(bench.world.look().unwrap().waiting.is_empty());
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
    std::fs::create_dir_all(folder.join("_azl")).unwrap();
    std::fs::write(folder.join("sdt.toml"), format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"{HOST}\"]\nkind = \"static\"\n")).unwrap();
    std::fs::write(folder.join("index.html"), "x").unwrap();
    std::fs::write(folder.join("_azl").join("statements.toml"), format!("format = \"azl-statement-manifest\"\nversion = 1\n\n[[stmt]]\nhandle = \"{handle}\"\nname = \"order\"\nalias = \"main\"\nkind = \"read\"\nparams = 1\norigin = \"scan\"\n")).unwrap();
    let out = bench.dir.path().join("sql.sdt");
    let request = pack::Request { folder: &folder, out: &out, version: Some(1), allow: &[], now: bench.world.now, until: None, generator: "test", program_version: AZPROXY_VERSION };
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
