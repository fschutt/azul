//! Two servers with the pages of one sender, each an azproxy over a folder of the test, and one of them off while the sender leaves.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use azlin_page_approval::ledger::{Approved, Ledger};
use azlin_sdt::{
    pack::{self, FixedLedger, AZPROXY_VERSION},
    text::hex,
    Limits as SdtLimits, OwnerKeys, Suite,
};
use azproxy::{control, home::Home, keychain::Keychain, records, store::Store};
use azul_crypto::rng::OsRng;
use azul_storage::{
    keyring::{KeyringStore, MemoryKeyring},
    testing::TempDir,
};
use azworkspace_core::{
    access::Place,
    admin_model::Who,
    networks::{MemberChange, NetworkSync},
    pages_backend::{Delivery, PreviewLink, SiteReport, Synced},
    pages_net::{DeployPlan, DeploySource, ModePlan, PreviewPlan, RolloutPlan, SitePlan},
    pages_standing::StandingSite,
};

use super::*;
use crate::ws_connect_real::AzproxyConnect;

const SHOP: &str = "shop.example.org";
const BLOG: &str = "blog.example.org";
/// A network of which nobody can say what is on it.
const REFUSES: &str = "refuses";

struct Servers {
    azproxy: AzproxyConnect,
    /// Name, folder, and whether it answers.
    list: Mutex<Vec<(&'static str, PathBuf, bool)>>,
    asked: Mutex<Vec<String>>,
}

impl Servers {
    fn switch(&self, name: &str, on: bool) {
        self.list.lock().unwrap().iter_mut().filter(|(one, ..)| *one == name).for_each(|(.., is_on)| *is_on = on);
    }

    fn run(&self, root: &Path, args: &[&str]) -> crate::ws_connect_real::Ran {
        let args: Vec<String> = args.iter().map(ToString::to_string).chain(["--root".to_string(), root.display().to_string()]).collect();
        self.azproxy.run(self.azproxy.keychain().unwrap(), &args, None)
    }

    fn root(&self, name: &str) -> PathBuf {
        self.list.lock().unwrap().iter().find(|(one, ..)| *one == name).unwrap().1.clone()
    }
}

fn not() -> PagesError {
    PagesError::NotBuilt("test")
}

impl PagesBackend for Servers {
    fn is_sample(&self) -> bool {
        false
    }
    fn standing(&self, network: &str) -> Result<StandingRead, PagesError> {
        if network == REFUSES {
            return Err(PagesError::Failed("the answer is no answer".to_string()));
        }
        let list = self.list.lock().unwrap().clone();
        if list.iter().all(|(.., on)| !on) {
            return Err(PagesError::Unreachable);
        }
        let mut read = StandingRead::default();
        for (name, root, on) in list {
            if !on {
                read.silent.push(name.to_string());
                continue;
            }
            let rows = azproxy::sitelist::collect(&Store::open(&root).unwrap(), azproxy::clock::now(), None).unwrap();
            read.sites.extend(rows.into_iter().map(|row| StandingSite { proxy: name.to_string(), host: row.host, live: row.live.map(|live| (live.version, live.root)), approval: row.approval, publisher: row.publisher, follows: row.follows.is_some() }));
        }
        Ok(read)
    }
    fn ask_again(&self, plan: &AskAgainPlan) -> Result<Delivery, PagesError> {
        self.asked.lock().unwrap().push(plan.host.clone());
        let list = self.list.lock().unwrap().clone();
        let mut delivery = Delivery::default();
        for (name, root, on) in list {
            if !on {
                delivery.missed.push(name.to_string());
                continue;
            }
            let ran = self.run(&root, &["site", "ask-again", &plan.host, &plan.publisher]);
            assert_eq!(ran.status, 0, "{} {}", ran.why, String::from_utf8_lossy(&ran.out));
            delivery.done.push(name.to_string());
        }
        Ok(delivery)
    }
    fn sync_network(&self, _: &NetworkSync, _: &MemberChange) -> Result<Synced, PagesError> {
        Err(not())
    }
    fn read_networks(&self) -> Result<Vec<NetworkSync>, PagesError> {
        Err(not())
    }
    fn read_sites(&self, _: &str) -> Result<Vec<SiteReport>, PagesError> {
        Err(not())
    }
    fn deploy(&self, _: &DeployPlan, _: &DeploySource) -> Result<Delivery, PagesError> {
        Err(not())
    }
    fn set_mode(&self, _: &ModePlan) -> Result<Delivery, PagesError> {
        Err(not())
    }
    fn rollout(&self, _: &RolloutPlan) -> Result<Delivery, PagesError> {
        Err(not())
    }
    fn preview(&self, _: &PreviewPlan) -> Result<PreviewLink, PagesError> {
        Err(not())
    }
    fn revoke_previews(&self, _: &SitePlan) -> Result<Delivery, PagesError> {
        Err(not())
    }
    fn remove_site(&self, _: &SitePlan) -> Result<Delivery, PagesError> {
        Err(not())
    }

    fn pause_site(&self, _: &SitePlan, _: bool) -> Result<Delivery, PagesError> {
        Err(not())
    }
}

struct Bench {
    dir: TempDir,
    servers: Arc<Servers>,
    workspace: PathBuf,
    home: Home,
}

fn bench() -> Bench {
    let dir = TempDir::new("azworkspace-access-pages");
    let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let home = Home::new(dir.path().join("azproxy"));
    let control = Keychain::in_keyring(keyring.clone()).control_keys(&home, true).unwrap();
    let list = ["one", "two"].map(|name| {
        let root = dir.path().join(name);
        azproxy::commands::keygen(&root, azproxy::commands::Keys::Missing, &mut Vec::new()).unwrap();
        control::trust(&Store::open(&root).unwrap(), &records::public_text(&control.keys.verify_keys()), false).unwrap();
        (name, root, true)
    });
    let azproxy = AzproxyConnect::at(home.dir().to_path_buf(), dir.path().join("ssh"), Some(keyring));
    Bench { servers: Arc::new(Servers { azproxy, list: Mutex::new(list.to_vec()), asked: Mutex::default() }), workspace: dir.path().join("workspace"), home, dir }
}

impl Bench {
    /// A page of `owner` for `host`.
    fn page(&self, owner: &OwnerKeys, host: &str, version: u64) -> String {
        let folder = self.dir.path().join(format!("{host}-{version}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("sdt.toml"), format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"{host}\"]\nkind = \"static\"\n")).unwrap();
        std::fs::write(folder.join("index.html"), format!("<h1>version {version}</h1>")).unwrap();
        let out = self.dir.path().join(format!("{host}-{version}.sdt"));
        let request = pack::Request { folder: &folder, out: &out, version: Some(version), allow: &[], browser: None, now: azproxy::clock::now(), until: None, generator: "test", program_version: AZPROXY_VERSION };
        pack::pack(&request, &mut FixedLedger { site_id: [5; 16], highest: None }, owner, &SdtLimits::default(), &mut OsRng).unwrap();
        out.display().to_string()
    }

    /// Whether the server takes the file when it comes there by whatever way.
    fn takes(&self, server: &str, file: &str, host: &str) -> bool {
        self.servers.run(&self.servers.root(server), &["accept", file, "--site", host]).status == 0
    }

    fn live(&self, server: &str, host: &str) -> Option<u64> {
        let rows = azproxy::sitelist::collect(&Store::open(&self.servers.root(server)).unwrap(), azproxy::clock::now(), Some(host)).unwrap();
        rows[0].live.as_ref().map(|live| live.version)
    }

    /// Version 1 of `host` is approved on both servers, and later ones may follow.
    fn approved(&self, owner: &OwnerKeys, host: &str) {
        let file = self.page(owner, host, 1);
        for server in ["one", "two"] {
            let ran = self.servers.run(&self.servers.root(server), &["site", "approve", host, &file, "--later"]);
            assert_eq!(ran.status, 0, "{}", ran.why);
            assert!(self.takes(server, &file, host));
        }
        let mut ledger = Ledger::load(&self.workspace.join("page-approvals.json")).unwrap();
        let key = hex(&owner.publisher());
        ledger.trust(&owner.publisher(), "Sam Sender", 5).unwrap();
        ledger.approve(Approved { host: host.to_string(), key, version: 1, build: format!("build-{host}"), later: true, at: 5, statements: Vec::new(), by_rule: false, placed: true });
        std::fs::create_dir_all(&self.workspace).unwrap();
        ledger.save(&self.workspace.join("page-approvals.json")).unwrap();
    }

    fn look(&self) -> Result<Seen, Off> {
        look(&self.workspace, &["main".to_string()], self.servers.as_ref())
    }

    fn take(&self, key: &str) -> Taken {
        self.take_on(&["main"], key)
    }

    fn take_on(&self, networks: &[&str], key: &str) -> Taken {
        let items = vec![Ref::new(RefKind::PageSender, key, "Sam Sender")];
        let networks: Vec<String> = networks.iter().map(ToString::to_string).collect();
        take(&self.workspace, &networks, self.servers.as_ref(), &Take { place: Place::Pages, person: sam(), items, whole: true }, azproxy::clock::now())
    }
}

/// The person whose versions they are.
fn sam() -> Who {
    Who { id: "person-9".to_string(), address: Some("sam@example.org".to_string()) }
}

#[test]
fn a_removed_sender_gets_no_version_live_on_any_server_also_on_one_that_was_off() {
    let bench = bench();
    let (sam, kim) = (OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap(), OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap());
    bench.approved(&sam, SHOP);
    bench.approved(&kim, BLOG);
    let (key, other) = (hex(&sam.publisher()), hex(&kim.publisher()));
    let seen = bench.look().unwrap();
    assert_eq!(seen.entries.iter().filter(|entry| entry.item.id == key || entry.item.id == other).count(), 2, "{seen:?}");
    bench.servers.switch("two", false);
    let taken = bench.take(&key);
    assert_eq!((taken.missed.as_slice(), taken.left.len(), taken.gone.len()), (["two".to_string()].as_slice(), 0, 1), "the server that is off is named");
    let two = bench.page(&sam, SHOP, 2);
    assert!(!bench.takes("one", &two, SHOP));
    assert_eq!((bench.live("one", SHOP), bench.live("two", SHOP)), (Some(1), Some(1)), "what is live stays live");
    assert!(!azproxy::approval::remembered(&bench.home, SHOP).unwrap().later, "a server that joins gets no rule either");
    let ledger = Ledger::load(&bench.workspace.join("page-approvals.json")).unwrap();
    assert!(ledger.senders().iter().all(|sender| sender.key != key) && ledger.newest().iter().filter(|have| have.key == key).all(|have| !have.later));
    // it is on again: it takes nothing until it heard of it, then nothing at all
    bench.servers.switch("two", true);
    assert!(bench.look().unwrap().entries.iter().any(|entry| entry.item.id == key), "it is there until the last server closed it");
    let taken = bench.take(&key);
    assert_eq!((taken.missed.len(), taken.left.len(), taken.open.is_none(), taken.left_behind.is_none()), (0, 0, true, true));
    assert!(!bench.takes("two", &two, SHOP));
    let entries = bench.look().unwrap().entries;
    assert!(entries.iter().all(|entry| entry.item.id != key));
    // nobody else lost anything, and nobody else was asked about
    assert!(entries.iter().any(|entry| entry.item.id == other));
    assert!(bench.takes("one", &bench.page(&kim, BLOG, 2), BLOG));
    assert!(bench.servers.asked.lock().unwrap().iter().all(|host| host == SHOP));
}

/// The sender stays named with the reason, and the servers that can be reached take nothing of them from now on.
#[test]
fn a_network_that_refuses_and_a_damaged_list_do_not_keep_the_servers_open() {
    let bench = bench();
    let sam = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    bench.approved(&sam, SHOP);
    let key = hex(&sam.publisher());
    let taken = bench.take_on(&[REFUSES, "main"], &key);
    assert_eq!((taken.gone.len(), taken.stuck.len(), taken.stuck[0].items[0].id.as_str()), (0, 1, key.as_str()), "{taken:?}");
    let two = bench.page(&sam, SHOP, 2);
    assert!(!bench.takes("one", &two, SHOP) && !bench.takes("two", &two, SHOP));
    assert_eq!(bench.take(&key).gone.len(), 1);

    // the list of the senders on this computer cannot be read
    let bench = self::bench();
    bench.approved(&sam, BLOG);
    std::fs::write(bench.workspace.join("page-approvals.json"), "{ damaged").unwrap();
    let taken = bench.take(&key);
    assert!(taken.gone.is_empty() && !taken.stuck.is_empty(), "{taken:?}");
    let two = bench.page(&sam, BLOG, 2);
    assert!(!bench.takes("one", &two, BLOG) && !bench.takes("two", &two, BLOG));
}

#[test]
fn servers_that_give_no_answer_prove_nothing() {
    let bench = bench();
    let sam = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    bench.approved(&sam, SHOP);
    ["one", "two"].iter().for_each(|name| bench.servers.switch(name, false));
    assert!(bench.look().unwrap_err().again, "it is asked again");
    let taken = bench.take(&hex(&sam.publisher()));
    assert_eq!(taken.missed, ["main"]);
    // here it holds already
    assert!(Ledger::load(&bench.workspace.join("page-approvals.json")).unwrap().senders().is_empty());
}

#[test]
fn a_version_that_went_live_on_a_server_that_was_off_is_named_until_it_is_gone() {
    let bench = bench();
    let sam = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    bench.approved(&sam, SHOP);
    let key = hex(&sam.publisher());
    bench.servers.switch("two", false);
    assert_eq!(bench.take(&key).missed, ["two"]);
    assert_eq!(bench.look().unwrap().missed, ["two"], "a look says it too: the silent server may take a version");
    // nobody reaches it, and it takes what comes over its link
    assert!(bench.takes("two", &bench.page(&sam, SHOP, 2), SHOP) && bench.takes("two", &bench.page(&sam, SHOP, 3), SHOP));
    bench.servers.switch("two", true);
    for _ in 0..2 {
        let taken = bench.take(&key);
        assert!(taken.missed.is_empty() && taken.left.is_empty() && taken.open.is_none(), "nothing of theirs gets in any more");
        let left = taken.left_behind.unwrap();
        assert_eq!((left.key.as_str(), left.args[0].1.as_str()), ("azworkspace-access-pages-after", "shop.example.org 3 (two)"), "somebody is asked about it");
    }
    assert!(!bench.takes("two", &bench.page(&sam, SHOP, 4), SHOP), "from now on nothing comes");
    // the admin puts another page there: nothing is left to look at
    let own = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let file = bench.page(&own, SHOP, 9);
    assert_eq!(bench.servers.run(&bench.servers.root("two"), &["site", "approve", SHOP, &file]).status, 0);
    assert!(bench.takes("two", &file, SHOP));
    assert!(bench.take(&key).left_behind.is_none());
}

#[test]
fn a_site_that_takes_versions_of_nobody_knows_whom_is_no_answer() {
    struct Old;
    impl PagesBackend for Old {
        fn is_sample(&self) -> bool {
            false
        }
        fn standing(&self, _: &str) -> Result<StandingRead, PagesError> {
            Ok(StandingRead { sites: vec![StandingSite { proxy: "old".to_string(), host: SHOP.to_string(), follows: true, ..StandingSite::default() }], silent: Vec::new() })
        }
        fn sync_network(&self, _: &NetworkSync, _: &MemberChange) -> Result<Synced, PagesError> {
            Err(not())
        }
        fn read_networks(&self) -> Result<Vec<NetworkSync>, PagesError> {
            Err(not())
        }
        fn read_sites(&self, _: &str) -> Result<Vec<SiteReport>, PagesError> {
            Err(not())
        }
        fn deploy(&self, _: &DeployPlan, _: &DeploySource) -> Result<Delivery, PagesError> {
            Err(not())
        }
        fn set_mode(&self, _: &ModePlan) -> Result<Delivery, PagesError> {
            Err(not())
        }
        fn rollout(&self, _: &RolloutPlan) -> Result<Delivery, PagesError> {
            Err(not())
        }
        fn preview(&self, _: &PreviewPlan) -> Result<PreviewLink, PagesError> {
            Err(not())
        }
        fn revoke_previews(&self, _: &SitePlan) -> Result<Delivery, PagesError> {
            Err(not())
        }
        fn remove_site(&self, _: &SitePlan) -> Result<Delivery, PagesError> {
            Err(not())
        }

        fn pause_site(&self, _: &SitePlan, _: bool) -> Result<Delivery, PagesError> {
            Err(not())
        }
    }
    let dir = TempDir::new("azworkspace-access-pages-old");
    let item = Ref::new(RefKind::PageSender, "ab".repeat(32), "Sam Sender");
    let taken = take(dir.path(), &["main".to_string()], &Old, &Take { place: Place::Pages, person: sam(), items: vec![item], whole: true }, 5);
    assert_eq!(taken.missed, ["old"], "an older program does not say whose the next version is");
}
