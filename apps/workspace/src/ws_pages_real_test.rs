//! The pages through azproxy in this process, against azproxy's own home in a temporary folder: the networks are made to match
//! there, a server that does not answer (a closed port on this computer) is a machine that missed the call, and what azproxy
//! printed is read back as the reports, the deliveries and the link of a preview.

use std::{path::PathBuf, sync::Arc, time::Duration};

use azlin_sdt::{framework::Framework, network::Network};
use azproxy::{
    home::{Home, ProxyRecord},
    outcome::{Answer, Cause, Left, Net, Reason, Sent},
    service_state::{ServiceState, Services, Word},
    sitelist::{Listing, PreviewInfo, ProxySites, RolloutInfo, SiteInfo, VersionRef},
};
use azul_storage::{
    keyring::{CountingKeyring, KeyringStore},
    testing::TempDir,
};
use azworkspace_core::{
    connect::NO_OWNER_KEY,
    databases::{DbAccess, Engine},
    databases_backend::BindPlan,
    networks::{self, Learned, MemberChange, NetworkKind, NetworkSync, NotYet},
    pages_approve::ApprovePlan,
    pages_backend::{PagesBackend, PagesError},
    pages_net::{DeployPlan, DeploySource, FolderLook, FolderSetup, FolderSite, OutputFolder, PageTrouble, SitePages, SitePlan, Smaller, WorkflowFile, WorkflowPlan},
    secret_stores::Zeroizing,
    ssh::{pin, HostKey, Output, SshTransport, Target},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use azproxy::firstrun::Do;
use azworkspace_core::new_site::{AppKind, DomainLook, MakePlan, MakeSecrets, OrderEnd, OrderWait, SiteFiles};

use super::{approve_with, delivery_of, domain_look, link_of, order_end, place_of, same_parts, sites_of_listing, smaller_of, took_it, websites_of, with_certificate, AzproxyPages, Place, ServerAt, Websites};
use crate::{
    ws_connect_real::{notes_of, AzproxyConnect, Ran, LATER},
    ws_fakes::UnreachableSsh,
};

/// A port on this computer that nothing listens on: an ssh to it is refused at once.
const CLOSED_PORT: u16 = 9;

/// Servers that name their sites and do nothing else.
struct Lists(Vec<(&'static str, Vec<SiteInfo>)>);

impl SshTransport for Lists {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(HostKey { line: format!("[127.0.0.1]:{CLOSED_PORT} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKRXV5SCpECPszp/IH5lbzyilMVsbssgYt9YU48KgmmD"), algorithm: "ssh-ed25519".to_string(), fingerprint: "SHA256:HIZtEQv3FVtQqcVb6wfrN+Z6jPBZCB3ypH9AcjZ0KtU".to_string() })
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        if !script.contains("AZ-JSON=") {
            return UnreachableSsh.run(target, script, timeout);
        }
        // the login of a server is its name
        let Some((name, sites)) = self.0.iter().find(|(name, _)| *name == target.user) else { return UnreachableSsh.run(target, script, timeout) };
        let listing = Listing { proxies: vec![ProxySites { proxy: (*name).to_string(), address: "a".to_string(), sites: Ok(sites.clone()), memory: None, peers: None, disk: None, before: Ok(Vec::new()) }] };
        Ok(Output { code: 0, stdout: format!("AZ-RC=0\nAZ-JSON={}\n", listing.to_json()), stderr: String::new(), truncated: false, ..Output::default() })
    }
}

fn bench(name: &str, proxies: &[&str]) -> (TempDir, PathBuf, Arc<CountingKeyring>, AzproxyPages) {
    bench_with(name, proxies, None)
}

fn bench_with(name: &str, proxies: &[&str], servers: Option<Lists>) -> (TempDir, PathBuf, Arc<CountingKeyring>, AzproxyPages) {
    let dir = TempDir::new(name);
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    for (nr, proxy) in (1u8..).zip(proxies) {
        Home::new(home.clone())
            .save_record(&ProxyRecord {
                name: (*proxy).to_string(),
                login: format!("{proxy}@127.0.0.1"),
                ssh_port: CLOSED_PORT,
                key: dir.path().join("no-key"),
                bind: "127.0.0.1".to_string(),
                port: 8080,
                // a list with one key for two servers is refused
                bridge_public: vec![nr; 32],
                link: azproxy::serverlist::LinkId::parse(&format!("{nr:02x}").repeat(48)).expect("96 digits"),
                version: "v".to_string(),
                object: None,
                drive: None,
                publisher: None,
                instance: None,
                peer_port: None,
                mode: azproxy::unit::Mode::System,
            })
            .unwrap();
    }
    let keyring = Arc::new(CountingKeyring::new());
    let store: Arc<dyn KeyringStore> = keyring.clone();
    // the first install made it: it signs the list of a network
    Home::new(home.clone()).with_keychain(azproxy::keychain::Keychain::in_keyring(store.clone())).control_keys(true).expect("a control key");
    let azproxy = AzproxyConnect::at(home.clone(), dir.path().join("ssh"), Some(store));
    let azproxy = match servers {
        Some(servers) => {
            pin(&Home::new(home.clone()).known_hosts(), &servers.scan_host_key("127.0.0.1", CLOSED_PORT).expect("a key")).expect("pinned");
            azproxy.with_ssh(Arc::new(servers))
        }
        None => azproxy,
    };
    (dir, home, keyring, AzproxyPages::new(azproxy))
}

fn sync(name: &str, members: &[&str]) -> NetworkSync {
    NetworkSync { name: name.to_string(), kind: NetworkKind::Pages, members: members.iter().map(ToString::to_string).collect() }
}

/// A network of this computer whose servers answered when they were put in: `network move` takes no other.
fn has_network(home: &std::path::Path, name: &str, servers: &[&str]) {
    Home::new(home.to_path_buf()).save_network(&Network { name: name.to_string(), epoch: 0, members: names(servers) }).unwrap();
}

fn ran(status: i32, rows: &[(&str, Answer<()>)]) -> Ran {
    Ran { status, rows: rows.iter().map(|(name, answer)| ((*name).to_string(), answer.clone())).collect(), out: Zeroizing::new(Vec::new()), why: "what azproxy said".to_string(), notes: Vec::new() }
}

fn silent(sent: Sent) -> Answer<()> {
    Answer::NoAnswer { sent, reason: Reason::new(Cause::Net(Net::LinkLost), "nothing answers") }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

#[test]
fn a_change_of_a_network_is_made_in_the_home_of_azproxy_and_nothing_else_is() {
    let (_dir, home, _keyring, pages) = bench("pages-real-sync", &["web1", "web2", "web3"]);
    let members = |name: &str| Home::new(home.clone()).network(name).unwrap().members;
    let joined = |name: &str| MemberChange::Joined(name.to_string());
    has_network(&home, "main", &["web1", "web2", "web3"]);
    // no server answers here, so none goes into another network, and each one stays where it is
    let refused = pages.sync_network(&sync("shop", &["web1"]), &joined("web1"));
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!((members("shop"), members("main")), (names(&[]), names(&["web1", "web2", "web3"])));
    // one can be taken out all the same
    let changed = pages.sync_network(&sync("main", &["elsewhere", "web2", "web3"]), &MemberChange::Left("web1".to_string())).expect("taken out");
    assert!(changed.delivery.notes.iter().any(|note| note.contains("web2 did not say which server list of main it holds")), "{:?}", changed.delivery.notes);
    assert_eq!((pages.sent("main"), pages.sent("never-made")), (Ok(networks::Sent::NotYet(NotYet::Other)), Ok(networks::Sent::Yes)));
    assert_eq!((members("main"), changed.learned), (names(&["web2", "web3"]), Learned { joined: Vec::new(), left: names(&["elsewhere"]) }));
    assert_eq!(pages.read_networks().unwrap(), vec![sync("main", &["web2", "web3"]), sync("shop", &[])]);
    // it is out already: that is what the person asked for
    pages.sync_network(&sync("main", &["web2", "web3"]), &MemberChange::Left("web1".to_string())).expect("out as before");
    assert!(!home.join("lists/main.txt").exists(), "no list was signed while no server answered");
    assert_eq!(pages.sync_network(&sync("other", &["nobody"]), &joined("nobody")), Err(PagesError::Unreachable), "this computer has no login for it");
}

/// `network remove` takes a server out of the network where it is. A window that still shows `web1` in `main`, when a terminal moved it to `shop`, must not take
/// it out of `shop`.
#[test]
fn a_server_that_was_moved_to_another_network_stays_there_when_the_window_takes_it_out_of_the_old_one() {
    let (_dir, home, _keyring, pages) = bench("pages-real-moved", &["web1", "web2"]);
    has_network(&home, "main", &["web2"]);
    has_network(&home, "shop", &["web1"]);
    let done = pages.sync_network(&sync("main", &["web2"]), &MemberChange::Left("web1".to_string())).expect("it is out already");
    assert_eq!((done.delivery.notes, done.learned), (Vec::new(), Learned::default()), "no command ran");
    assert_eq!(pages.read_networks().unwrap(), vec![sync("main", &["web2"]), sync("shop", &["web1"])]);
}

#[test]
fn a_server_that_does_not_answer_is_unreachable_and_nothing_is_signed() {
    let (_dir, home, keyring, pages) = bench("pages-real-down", &["web1"]);
    has_network(&home, "main", &["web1"]);
    let before = keyring.counts().1;
    assert!(matches!(pages.read_sites("main"), Err(PagesError::Unreachable)), "{:?}", pages.read_sites("main"));
    assert!(matches!(pages.read_sites("nothing"), Err(PagesError::Failed(_))), "no such network");
    assert_eq!(keyring.counts().1, before, "nothing was written to the keyring");
}

/// A new customer never typed a command, so no key was there: "New website" ended with "No owner key on this computer."
#[test]
fn the_first_website_of_a_network_makes_the_owner_key() {
    let (dir, home, _keyring, pages) = bench_with("pages-real-first", &["web1"], Some(Lists(vec![("web1", Vec::new())])));
    // the servers take nothing, so what comes after the package fails
    has_network(&home, "main", &["web1"]);
    let folder = dir.path().join("site");
    std::fs::create_dir_all(folder.join("public")).unwrap();
    std::fs::write(folder.join("azproxy.json"), r#"{"format": 3, "site": {"name": "Kestrel", "hosts": ["www.example.org"], "kind": "static"}, "package": {"root": "public"}}"#).unwrap();
    std::fs::write(folder.join("public/index.html"), "<h1>Kestrel</h1>").unwrap();
    let plan = DeployPlan { site: SitePlan { page: "page-1".to_string(), network: "main".to_string(), host: "www.example.org".to_string() }, version: 1, smaller: None, staged: false };
    let said = pages.deploy(&plan, &DeploySource::Folder(folder.display().to_string()));
    assert!(!matches!(&said, Err(PagesError::Refused(words)) if words.key == NO_OWNER_KEY), "{said:?}");
    let failed = |why: String| Words::new("failed").arg("why", why);
    assert!(pages.azproxy.keychain_with_key(&failed).is_ok(), "the key is there: {said:?}");
}

/// An old PHP site was named and then refused: "WordPress needs a .sdt file. Create it with azproxy package" (S1044).
#[test]
fn s1044_a_php_site_is_packed_and_deployed_and_its_files_stay_as_they_are() {
    let (dir, _home, _keyring, pages) = bench_with("pages-real-php", &["web1"], Some(Lists(vec![("web1", Vec::new())])));
    drop(pages.sync_network(&sync("main", &["web1"]), &MemberChange::Joined("web1".to_string())));
    let folder = dir.path().join("shop");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("index.php"), "<?php echo 'Hello';\n").unwrap();
    let path = folder.display().to_string();
    assert!(matches!(pages.look_folder(&path).unwrap(), FolderLook::Php(_)));
    let plan = DeployPlan { site: SitePlan { page: "page-1".to_string(), network: "main".to_string(), host: "www.example.org".to_string() }, version: 1, smaller: None, staged: false };
    let source = DeploySource::Php(path);
    let said = pages.deploy(&plan, &source);
    let build = folder.join(azproxy::package::walk::OUT_DIR).join("build");
    assert_eq!(folder.join(azworkspace_core::pages_net::PHP_BUILD), build, "where azproxy writes it");
    // the servers of this test take nothing: the deploy comes as far as they
    assert!(build.join("azproxy.json").is_file(), "{said:?}");
    assert!(!matches!(&said, Err(PagesError::Refused(_))), "{said:?}");
    assert_eq!(std::fs::read_to_string(folder.join("index.php")).unwrap(), "<?php echo 'Hello';\n");
}

/// A settings file that nobody can read may close a folder. Nothing is deployed, and the sentence of azproxy names the file.
#[cfg(unix)]
#[test]
fn s1044_a_php_site_that_azproxy_refuses_is_not_deployed_and_the_reason_is_shown() {
    let (dir, _home, _keyring, pages) = bench_with("pages-real-php-refused", &["web1"], Some(Lists(vec![("web1", Vec::new())])));
    drop(pages.sync_network(&sync("main", &["web1"]), &MemberChange::Joined("web1".to_string())));
    let folder = dir.path().join("shop");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("index.php"), "<?php echo 'Hello';\n").unwrap();
    std::os::unix::fs::symlink("elsewhere", folder.join(".htaccess")).unwrap();
    let plan = DeployPlan { site: SitePlan { page: "page-1".to_string(), network: "main".to_string(), host: "www.example.org".to_string() }, version: 1, smaller: None, staged: false };
    match pages.deploy(&plan, &DeploySource::Php(folder.display().to_string())) {
        Err(PagesError::Refused(words)) => {
            assert_eq!(words.key, "azworkspace-pages-deploy-php-not-packed");
            assert!(words.get("why").is_some_and(|why| why.contains(".htaccess")), "{words:?}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_folder_is_not_packed_without_the_owner_key_and_no_key_is_made() {
    let (dir, home, keyring, pages) = bench_with("pages-real-no-key", &["web1"], Some(Lists(vec![("web1", vec![site("blog.example.org", 1, &[])])])));
    has_network(&home, "main", &["web1"]);
    let before = keyring.names();
    let plan = DeployPlan { site: SitePlan { page: "page-1".to_string(), network: "main".to_string(), host: "www.example.org".to_string() }, version: 1, smaller: None, staged: false };
    let folder = DeploySource::Folder(dir.path().join("site").display().to_string());
    match pages.deploy(&plan, &folder) {
        Err(PagesError::Refused(words)) => assert_eq!(words.key, NO_OWNER_KEY),
        other => panic!("{other:?}"),
    }
    assert_eq!(keyring.names(), before, "no other key in the keyring");
}

/// The owner key is one for all networks of a person: the key of the websites in one of them is not doubled for the first one of another.
#[test]
fn no_key_is_made_while_a_server_of_another_network_has_a_website_or_does_not_answer() {
    let plan = DeployPlan { site: SitePlan { page: "page-1".to_string(), network: "blog".to_string(), host: "www.example.org".to_string() }, version: 1, smaller: None, staged: false };
    let has_one = vec![("web1", vec![site("shop.example.org", 1, &[])]), ("web2", Vec::new())];
    for (name, servers) in [("pages-real-other-site", has_one), ("pages-real-other-silent", vec![("web2", Vec::new())])] {
        let (dir, home, keyring, pages) = bench_with(name, &["web1", "web2"], Some(Lists(servers)));
        for (network, server) in [("main", "web1"), ("blog", "web2")] {
            Home::new(home.clone()).save_network(&Network { name: network.to_string(), epoch: 1, members: vec![server.to_string()] }).unwrap();
        }
        let before = keyring.names();
        let said = pages.deploy(&plan, &DeploySource::Folder(dir.path().join("site").display().to_string()));
        assert!(matches!(&said, Err(PagesError::Refused(words)) if words.key == NO_OWNER_KEY) || matches!(&said, Err(PagesError::Unreachable)), "{name}: {said:?}");
        assert_eq!(keyring.names(), before, "{name}");
    }
}

#[test]
fn a_folder_is_read_and_a_site_that_is_not_built_is_refused_before_a_key_is_asked_for() {
    let (dir, home, keyring, pages) = bench("pages-real-look", &["web1"]);
    has_network(&home, "main", &["web1"]);
    let sites = dir.path().join("sites");
    let blog = sites.join("blog");
    std::fs::create_dir_all(blog.join("content")).unwrap();
    std::fs::write(blog.join("hugo.toml"), "title = 'Blog'\n").unwrap();
    let path = blog.display().to_string();
    assert_eq!(pages.look_folder(&path).unwrap(), FolderLook::Sites(vec![FolderSite { framework: Framework::Hugo, name: "Hugo".to_string(), output: OutputFolder::Named("public".to_string()), pages: SitePages::NotMade }]));
    let plan = DeployPlan { site: SitePlan { page: "page-1".to_string(), network: "main".to_string(), host: "blog.example.org".to_string() }, version: 1, staged: false, smaller: None };
    let before = keyring.counts();
    match pages.deploy(&plan, &DeploySource::Project { folder: path.clone(), framework: Framework::Hugo, output: OutputFolder::Named("public".to_string()) }) {
        Err(PagesError::Refused(words)) => assert_eq!((words.key.as_str(), words.get("build")), ("azworkspace-pages-deploy-not-built-one", Some("hugo build --gc --minify"))),
        other => panic!("{other:?}"),
    }
    assert_eq!(keyring.counts(), before);
    std::fs::write(blog.join("azproxy.json"), "{}").unwrap();
    assert_eq!(pages.look_folder(&path).unwrap(), FolderLook::HasSiteFile { workflow: None, address: None, setup: None });
    assert_eq!(pages.look_folder(&sites.display().to_string()).unwrap(), FolderLook::Sites(vec![FolderSite { framework: Framework::Hugo, name: "Hugo in blog".to_string(), output: OutputFolder::Named("blog/public".to_string()), pages: SitePages::NotMade }]));
    for path in ["/nowhere/at/all", "/", &dir.path().display().to_string()] {
        assert!(matches!(pages.look_folder(path), Err(PagesError::Failed(_))), "{path}: not there, or the home of the person lies in it");
    }
}

#[test]
fn the_sentences_beside_an_answer_are_kept_and_what_is_too_much_is_counted() {
    assert_eq!(notes_of("azproxy: one\nwrote x\nazproxy: two\n"), ["one", "two"]);
    let many = "azproxy: x\n".repeat(53);
    let notes = notes_of(&many);
    assert_eq!((notes.len(), notes[50].as_str()), (51, "3 more lines"));
}

/// An address of somebody, and not one of an example.
const HERE: &str = "docs.kestrel.test";

#[test]
fn the_workflow_of_a_project_is_written_into_its_repository_and_a_reason_has_its_words() {
    let (dir, _home, _keyring, pages) = bench("pages-real-workflow", &["web1"]);
    let docs = dir.path().join("sites/docs");
    std::fs::create_dir_all(docs.join("docs")).unwrap();
    std::fs::write(docs.join("mkdocs.yml"), "site_name: Docs\n").unwrap();
    let plan = |framework: Framework, output: &str| WorkflowPlan { folder: docs.display().to_string(), host: HERE.to_string(), framework: Some(framework), output: OutputFolder::Named(output.to_string()) };
    let refused = |plan: &WorkflowPlan| match pages.write_workflow(plan) {
        Err(PagesError::Refused(words)) => words.key,
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(&plan(Framework::MkDocs, "site")), "azworkspace-pages-workflow-no-repository");
    std::fs::create_dir_all(docs.join(".git")).unwrap();
    std::fs::write(docs.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_eq!(refused(&plan(Framework::Hugo, "public")), "azworkspace-pages-workflow-no-program");
    std::fs::write(docs.join("docs/_redirects"), "/shop /pay 302 Country=de\n").unwrap();
    let WorkflowFile { path, notes } = pages.write_workflow(&plan(Framework::MkDocs, "site")).unwrap();
    assert!(notes.iter().any(|note| note.starts_with("_redirects line 1 (/shop) is not used")), "{notes:?}");
    assert!(path.ends_with(".github/workflows/pages.yml") && std::path::Path::new(&path).is_file(), "{path}");
    assert_eq!(pages.look_folder(&docs.display().to_string()).unwrap(), FolderLook::HasSiteFile { workflow: None, address: Some(HERE.to_string()), setup: None }, "it has one");
    assert_eq!(refused(&plan(Framework::MkDocs, "site")), "azworkspace-pages-workflow-there");
    // one that was removed is written again, and azproxy finds the framework by itself
    std::fs::remove_file(&path).unwrap();
    assert_eq!(pages.look_folder(&docs.display().to_string()).unwrap(), FolderLook::HasSiteFile { workflow: Some(Framework::MkDocs), address: Some(HERE.to_string()), setup: None });
    let again = WorkflowPlan { framework: None, output: OutputFolder::NotSaid, ..plan(Framework::MkDocs, "site") };
    assert_eq!(pages.write_workflow(&again).unwrap().path, path);
    // what azproxy says of the files is there also when no workflow comes of it
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir_all(docs.join("site")).unwrap();
    std::fs::write(docs.join("site/_redirects"), "/a /b\n").unwrap();
    let other = WorkflowPlan { host: "other.example.org".to_string(), ..again };
    let failed = pages.write_workflow(&other).unwrap_err();
    assert!(failed.log_text().is_some_and(|text| text.contains("other.example.org")) && failed.notes().iter().any(|note| note.contains("site/_redirects")), "{failed:?}");
}

#[test]
fn which_machines_took_a_call_is_a_row_for_each_and_one_that_may_have_it_is_not_missed() {
    let members = names(&["web1", "web2", "web3"]);
    let done = || Answer::Done(());
    let all = delivery_of(&ran(0, &[("web1", done()), ("web2", done()), ("web3", done())]), &members).unwrap();
    assert!(all.complete() && all.done.len() == 3);
    let some = delivery_of(&ran(75, &[("web1", silent(Sent::No)), ("web2", done()), ("web3", silent(Sent::Maybe))]), &members).unwrap();
    assert_eq!((some.done, some.missed, some.unsure), (names(&["web2"]), names(&["web1"]), names(&["web3"])));
    let left = |part: fn(Reason) -> Left| Answer::Partly { did: (), left: vec![part(Reason::new(Cause::NotYet, "it still gives v4"))] };
    let part = delivery_of(&ran(75, &[("web1", done()), ("web2", left(Left::Undone)), ("web3", left(Left::Open))]), &members).unwrap();
    assert_eq!((part.done, part.missed, part.unsure), (names(&["web1"]), names(&["web2"]), names(&["web3"])));
    let none: Vec<(&str, Answer<()>)> = ["web1", "web2", "web3"].map(|name| (name, silent(Sent::No))).to_vec();
    assert_eq!(delivery_of(&ran(75, &none), &members), Err(PagesError::Unreachable));
    assert_eq!(delivery_of(&ran(75, &[]), &members), Err(PagesError::Unreachable), "one server, not asked");
    assert_eq!(delivery_of(&ran(64, &[]), &members), Err(PagesError::Failed("what azproxy said".to_string())));
}

#[test]
fn a_server_that_was_not_asked_missed_the_call_and_one_that_is_new_in_the_network_counts() {
    let members = names(&["web1", "web9"]);
    let done = || Answer::Done(());
    let some = delivery_of(&ran(0, &[("web1", done())]), &members).unwrap();
    assert_eq!((some.complete(), some.done, some.missed), (false, names(&["web1"]), names(&["web9"])));
    let new = delivery_of(&ran(1, &[("web1", done()), ("web9", done()), ("web2", Answer::Refused(Reason::new(Cause::Busy, "at work")))]), &members).unwrap();
    assert_eq!((new.complete(), new.missed), (false, names(&["web2"])));
}

#[test]
fn a_command_that_failed_beside_what_every_server_did_is_not_complete() {
    let members = names(&["web1", "web2"]);
    let rows = [("web1", Answer::Done(())), ("web2", Answer::Done(()))];
    for status in [1, 75] {
        assert_eq!(delivery_of(&ran(status, &rows), &members), Err(PagesError::Failed("what azproxy said".to_string())));
    }
    // a server that has it is named although another one has no room
    let some = delivery_of(&ran(1, &[("web1", Answer::Done(())), ("web2", Answer::Refused(Reason::new(Cause::PinBudget, "no room")))]), &members).unwrap();
    assert_eq!((some.done, some.missed), (names(&["web1"]), names(&["web2"])));
}

fn site(host: &str, live: u64, staged: &[u64]) -> SiteInfo {
    let version = |version: u64| VersionRef { version, root: format!("{version:02}").repeat(32) };
    SiteInfo {
        host: host.to_string(),
        mode: "staged".to_string(),
        live: Some(version(live)),
        staged: staged.iter().copied().map(version).collect(),
        older: Vec::new(),
        with_setup: Vec::new(),
        highest: live,
        rollout: None,
        previews: PreviewInfo::default(),
        bytes: 2048,
        changed: 1_800_000_000,
        follows: None,
        certificate: None,
        problem: None,
        publisher: None,
        approval: None,
        pinned: false,
        paused: None,
        memory_index_bytes: 0,
        memory_body_bytes: 0,
        app_cache_bytes: 0,
        services: azproxy::service_state::Services::default(),
        monitor: Default::default(),
    }
}

#[test]
fn the_listing_of_the_servers_becomes_one_report_for_each_site() {
    let mut shop = site("shop.example.org", 3, &[4]);
    shop.rollout = Some(RolloutInfo { percent: 25, new_version: Some(4), new_root: "04".repeat(32), old_version: Some(3), old_root: Some("03".repeat(32)) });
    shop.previews = PreviewInfo { count: 1, open: 1, loaded: None, last_end: 1_800_003_600, ends: vec![(4, 1_800_003_600)] };
    let listing = Listing {
        proxies: vec![
            ProxySites { proxy: "web1".to_string(), address: "a".to_string(), sites: Ok(vec![shop, site("blog.example.org", 1, &[])]), memory: None, peers: None, disk: None, before: Ok(Vec::new()) },
            ProxySites { proxy: "web2".to_string(), address: "b".to_string(), sites: Ok(vec![site("shop.example.org", 3, &[])]), memory: None, peers: None, disk: None, before: Ok(Vec::new()) },
            ProxySites { proxy: "web3".to_string(), address: "c".to_string(), sites: Err("connection refused".to_string()), memory: None, peers: None, disk: None, before: Ok(Vec::new()) },
        ],
    };
    let json = serde_json::to_vec(&listing.to_json()).unwrap();
    let sites = sites_of_listing(&json).unwrap();
    assert_eq!(sites.iter().map(|s| s.host.as_str()).collect::<Vec<_>>(), ["blog.example.org", "shop.example.org"]);
    let shop = &sites[1];
    assert_eq!(shop.proxies.iter().map(|p| (p.proxy.as_str(), p.reachable)).collect::<Vec<_>>(), [("web1", true), ("web2", true), ("web3", false)]);
    let one = &shop.proxies[0];
    assert_eq!((one.live, one.staged.clone(), one.rollout, one.previews.clone(), one.bytes), (Some(3), vec![4], Some((4, 25)), vec![(4, 1_800_003_600)], 2048));
    assert_eq!(sites[0].proxies[1].live, None, "web2 answered and has no blog");
    let share = |live: u64, percent: u8| {
        let mut shop = site("shop.example.org", live, &[]);
        shop.rollout = Some(RolloutInfo { percent, new_version: Some(4), new_root: "04".repeat(32), old_version: Some(3), old_root: Some("03".repeat(32)) });
        let listing = Listing { proxies: vec![ProxySites { proxy: "web1".to_string(), address: "a".to_string(), sites: Ok(vec![shop]), memory: None, peers: None, disk: None, before: Ok(Vec::new()) }] };
        sites_of_listing(&serde_json::to_vec(&listing.to_json()).unwrap()).unwrap()[0].proxies[0].rollout
    };
    assert_eq!(share(3, 0), None, "nobody gets it: it waits");
    assert_eq!(share(4, 100), None, "it is the live version, and a rollback goes to the one before");
    assert_eq!(share(3, 100), Some((4, 100)), "the server has not taken it yet");
    let down = Listing { proxies: vec![ProxySites { proxy: "web3".to_string(), address: "c".to_string(), sites: Err("refused".to_string()), memory: None, peers: None, disk: None, before: Ok(Vec::new()) }] };
    assert_eq!(sites_of_listing(&serde_json::to_vec(&down.to_json()).unwrap()), Err(PagesError::Unreachable));
    assert!(matches!(sites_of_listing(b"not json"), Err(PagesError::Failed(_))));
}

/// The app does not answer on one server, its backup failed there, and a file is damaged: each is one trouble of that server alone.
#[test]
fn a_network_has_no_website_yet_when_every_server_says_so() {
    let server = |name: &str, sites| ProxySites { proxy: name.to_string(), address: "a".to_string(), sites, memory: None, peers: None, disk: None, before: Ok(Vec::new()) };
    let of = |proxies: Vec<ProxySites>| websites_of(&serde_json::to_vec(&Listing { proxies }.to_json()).unwrap());
    let silent = || server("web2", Err("connection refused".to_string()));
    assert_eq!(of(vec![server("web1", Ok(Vec::new())), server("web2", Ok(Vec::new()))]), Ok(Websites::NoneYet));
    assert_eq!(of(vec![server("web1", Ok(vec![site("blog.example.org", 1, &[])])), silent()]), Ok(Websites::There));
    assert_eq!(of(vec![server("web1", Ok(Vec::new())), silent()]), Err(PagesError::Unreachable), "the other one may have some");
    assert_eq!((of(vec![silent()]), of(Vec::new())), (Err(PagesError::Unreachable), Err(PagesError::Unreachable)));
}

#[test]
fn what_a_server_says_does_not_work_reaches_the_report_of_the_page() {
    let mut shop = site("shop.example.org", 3, &[]);
    let job = |name: &str, last: &str, note: &str| azproxy::app_jobs::JobState { name: name.to_string(), end: azproxy::app_jobs::End::of_word(last), since: 5, note: note.to_string() };
    shop.services = Services {
        app: Some(ServiceState::new(1, Word::Failed, 3, "ended 5 times")),
        relay: Some(ServiceState::new(1, Word::Ready, 0, "mysql")),
        jobs: vec![job("backup", "failed", "exit code 1"), job("cron", "done", ""), job("later", "not-yet", ""), job("new", "a-new-word", "")],
        site: vec!["the certificate status is damaged".to_string()],
        ..Services::default()
    };
    shop.problem = Some("in one line".to_string());
    let sites = |sites| ProxySites { proxy: "web".to_string(), address: "a".to_string(), sites: Ok(sites), memory: None, peers: None, disk: None, before: Ok(Vec::new()) };
    let listing = Listing { proxies: vec![ProxySites { proxy: "web1".to_string(), ..sites(vec![shop]) }, ProxySites { proxy: "web2".to_string(), ..sites(vec![site("shop.example.org", 3, &[])]) }] };
    let read = sites_of_listing(&serde_json::to_vec(&listing.to_json()).unwrap()).unwrap();
    let [first, second] = read[0].proxies.as_slice() else { panic!("two servers: {read:?}") };
    assert_eq!(second.troubles, Vec::new());
    assert_eq!(first.troubles.len(), 4, "{:?}", first.troubles);
    assert_eq!(first.troubles[0], PageTrouble::App { note: "ended 5 times".to_string() });
    assert_eq!(first.troubles[1], PageTrouble::Job { name: "backup".to_string(), note: "failed: exit code 1".to_string() });
    assert!(matches!(&first.troubles[2], PageTrouble::Job { name, note } if name == "new" && note.contains("a-new-word")), "a word that nobody knows is no good news");
    assert_eq!(first.troubles[3], PageTrouble::Site { note: "the certificate status is damaged".to_string() });
}

#[test]
fn the_link_of_a_preview_is_the_line_of_its_version() {
    let out = b"== web1 ==\nversion 4: https://shop.example.org/?azp-preview=0123abcd\nOpen each link once.\n";
    assert_eq!(link_of(out, 4).as_deref().map(String::as_str), Some("https://shop.example.org/?azp-preview=0123abcd"));
    assert!(link_of(out, 5).is_none());
    assert!(link_of(b"version 4: http://elsewhere/\n", 4).is_none(), "only a link of a preview");
}

#[test]
fn budget_refusals_map_to_refused_errors_and_memory_fields_parse() {
    let members = names(&["web1"]);
    let pin_err = delivery_of(&ran(1, &[("web1", Answer::Refused(Reason::new(Cause::PinBudget, "no room")))]), &members).unwrap_err();
    assert_eq!(pin_err, PagesError::Refused(azworkspace_core::words::Words::new("azworkspace-pages-backend-pin-budget")));
    // The words of azproxy name commands: the window has sentences of its own.
    for (cause, key) in [(Cause::AccessUnsure, "azworkspace-pages-backend-access-unsure"), (Cause::AccessMissing, "azworkspace-pages-backend-access-missing")] {
        let row = Answer::Refused(Reason::new(cause, "run azproxy access set --replace"));
        assert_eq!(delivery_of(&ran(1, &[("web1", row)]), &members).unwrap_err(), PagesError::Refused(azworkspace_core::words::Words::new(key)));
    }
    let full_err = delivery_of(&ran(1, &[("web1", Answer::Refused(Reason::new(Cause::MemoryFull, "no room")))]), &members).unwrap_err();
    assert_eq!(full_err, PagesError::Refused(azworkspace_core::words::Words::new("azworkspace-pages-backend-memory-full")));
    let old = delivery_of(&ran(1, &[("web1", Answer::Refused(Reason::new(Cause::Unsupported, "an unknown kind of record")))]), &members).unwrap_err();
    assert_eq!(old, PagesError::Refused(azworkspace_core::words::Words::new("azworkspace-requests-old-server")));
    // AzWorkspace was updated and the servers were not: its templates have settings that they cannot read
    for cause in [Cause::TooOld, Cause::Unlisted("sdt-toml-version".to_string())] {
        let row = Answer::Refused(Reason::new(cause, "min_azproxy = \"9.0.0\" asks for a newer azproxy than 0.3.2: azproxy update"));
        assert_eq!(delivery_of(&ran(1, &[("web1", row)]), &members).unwrap_err(), PagesError::Refused(azworkspace_core::words::Words::new("azworkspace-pages-backend-servers-old")));
    }
    let mut pinned = site("shop.example.org", 3, &[]);
    pinned.pinned = true;
    pinned.memory_index_bytes = 512;
    pinned.memory_body_bytes = 1024;
    pinned.app_cache_bytes = 256;
    let listing = Listing { proxies: vec![ProxySites { proxy: "web1".to_string(), address: "a".to_string(), sites: Ok(vec![pinned]), memory: None, peers: None, disk: None, before: Ok(Vec::new()) }] };
    let sites = sites_of_listing(&serde_json::to_vec(&listing.to_json()).unwrap()).unwrap();
    let p = &sites[0].proxies[0];
    assert_eq!((p.pinned, p.memory_index_bytes, p.memory_body_bytes, p.app_cache_bytes), (true, 512, 1024, 256));
}

#[test]
fn the_file_goes_only_to_servers_that_took_the_approval() {
    let plan = ApprovePlan { network: "main".to_string(), hosts: names(&["shop.example.org", "www.example.org"]), file: "/p.sdt".to_string(), version: 4, later: false };
    let members = names(&["web1", "web2"]);
    // which calls were made, when the approval of the second address does not reach the servers `missed`
    let calls = |missed: &[&str]| {
        let mut made: Vec<String> = Vec::new();
        let result = approve_with(&plan, &members, &mut |args| {
            made.push(args.join(" "));
            let away = args[..3] == ["site", "approve", "www.example.org"] && !missed.is_empty();
            let row = |name: &'static str| (name, if away && missed.contains(&name) { silent(Sent::No) } else { Answer::Done(()) });
            Ok(ran(if away { 75 } else { 0 }, &[row("web1"), row("web2")]))
        });
        (result, made)
    };
    let (all, made) = calls(&[]);
    assert_eq!((all.unwrap().done, made.len()), (members.clone(), 4));
    assert!(made[..2].iter().all(|call| call.starts_with("site approve")) && made[2..].iter().all(|call| call.starts_with("deploy") && call.ends_with("--network main")));
    let (some, made) = calls(&["web2"]);
    let some = some.unwrap();
    assert_eq!((some.done, some.missed), (names(&["web1"]), names(&["web2"])));
    assert_eq!(made.len(), 4);
    assert!(made[2..].iter().all(|call| call.ends_with("--proxy web1")), "{made:?}");
    let (none, made) = calls(&["web1", "web2"]);
    assert_eq!((none, made.len()), (Err(PagesError::Unreachable), 2), "no server has the approval, no server gets the file");
}

#[test]
fn the_end_of_a_setup_is_the_tag_of_azproxy_and_a_strange_one_is_not_good() {
    let ran = |status: i32, out: &str, why: &str| Ran { status, rows: Vec::new(), out: Zeroizing::new(out.as_bytes().to_vec()), why: why.to_string(), notes: Vec::new() };
    let said = |stage: &str, said: &str| {
        let out = format!("vps1: took it\n{}\n", serde_json::json!({ "site": "shop.example.org", "do": "setup", "setup": stage, "said": said }));
        order_end(&ran(1, &out, "exit 1"), "shop.example.org", Do::Setup)
    };
    assert_eq!(said("done", "the admin is ada"), Ok(OrderEnd::Done));
    assert_eq!(said("was-there", ""), Ok(OrderEnd::WasThere));
    assert_eq!(said("waits-database", ""), Ok(OrderEnd::Waits(OrderWait::Database)));
    assert_eq!(said("waits-other-server", ""), Ok(OrderEnd::Waits(OrderWait::Server)));
    assert_eq!(said("waits-look", ""), Ok(OrderEnd::Waits(OrderWait::Answer)));
    assert_eq!(said("no-answer-maybe-done", ""), Ok(OrderEnd::NoAnswer));
    assert_eq!(said("no-answer-not-sent", ""), Err(PagesError::Unreachable));
    assert_eq!(said("refused-step", "the package has no theme x"), Err(PagesError::Refused(Words::new("azworkspace-newsite-setup-failed").arg("why", "the package has no theme x"))));
    assert_eq!(said("refused-foreign", "x"), Err(PagesError::Refused(Words::new("azworkspace-newsite-setup-foreign"))));
    assert_eq!(said("done-in-a-new-way", ""), Ok(OrderEnd::NotKnown));
    // A sentence alone is no end, also with the exit status 0.
    assert!(order_end(&ran(0, "shop.example.org: the site is set up\n", ""), "shop.example.org", Do::Setup).is_err());
    assert_eq!(order_end(&ran(75, "", "exit 75"), "shop.example.org", Do::Setup), Err(PagesError::Unreachable));
    assert_eq!(order_end(&ran(64, "", "the file is wrong"), "shop.example.org", Do::Setup), Err(PagesError::Failed("the file is wrong".to_string())));
    assert!(same_parts(r#"{"language":"de","database":"small","title":"a"}"#, r#"{"language":"de","database":"small","title":"b"}"#));
    assert!(!same_parts(r#"{"language":"de","database":"small"}"#, r#"{"language":"de","database":"outside"}"#) && !same_parts("{", "{"));
}

/// A server that is off does not stop a new site, and one that cannot use the database does.
#[test]
fn a_call_for_the_database_is_done_when_every_server_that_is_there_did_it() {
    let refused = || Answer::Refused(Reason::new(Cause::DatabaseCheck, "access denied"));
    assert!(took_it(&ran(0, &[])) && took_it(&ran(0, &[("web1", Answer::Done(()))])));
    assert!(took_it(&ran(LATER, &[("web1", Answer::Done(())), ("web2", silent(Sent::No))])));
    for rows in [vec![], vec![("web1", silent(Sent::No))], vec![("web1", Answer::Done(())), ("web2", refused())]] {
        assert!(!took_it(&ran(LATER, &rows)), "{rows:?}");
    }
    assert!(!took_it(&ran(1, &[("web1", Answer::Done(()))])), "it failed at something else");
}

/// A site that answers is never given another database.
#[test]
fn the_place_of_a_new_site_is_free_begun_or_taken() {
    let sites = |name: &str, sites| ProxySites { proxy: name.to_string(), address: "a".to_string(), sites, memory: None, peers: None, disk: None, before: Ok(Vec::new()) };
    let shop = |live: bool, staged: &[u64], app: Option<Word>| {
        let mut one = site("shop.example.org", 1, staged);
        one.live = one.live.filter(|_| live);
        one.services.app = app.map(|word| ServiceState::new(1, word, 1, ""));
        one
    };
    let looked = |proxies: Vec<ProxySites>| place_of(&serde_json::to_vec(&Listing { proxies }.to_json()).unwrap(), "shop.example.org");
    let place = |proxies: Vec<ProxySites>| looked(proxies).map(|looked| looked.place);
    let one = |site: SiteInfo| place(vec![sites("web1", Ok(vec![site]))]);
    assert_eq!(place(vec![sites("web1", Ok(vec![site("blog.example.org", 1, &[])]))]), Ok(Place::Free));
    assert_eq!(one(shop(false, &[], None)), Ok(Place::Free), "only its settings are there");
    assert_eq!((one(shop(false, &[1], None)), one(shop(true, &[], Some(Word::Unset)))), (Ok(Place::Begun), Ok(Place::Begun)));
    for app in [Some(Word::Ready), Some(Word::Starting), Some(Word::NotSaid), Some(Word::Failed), None] {
        assert_eq!(one(shop(true, &[], app)), Ok(Place::Stands), "{app:?}");
    }
    let two = |first: SiteInfo, second: SiteInfo| place(vec![sites("web1", Ok(vec![first])), sites("web2", Ok(vec![second])), sites("web3", Err("refused".to_string()))]);
    assert_eq!(two(shop(true, &[], Some(Word::Unset)), shop(true, &[], Some(Word::Ready))), Ok(Place::Stands), "one server shows it");
    assert_eq!(place(vec![sites("web1", Err("refused".to_string()))]), Err(PagesError::Unreachable));

    // The shop stands on web2 only, and web2 is off: web1 has never heard of it. The person is asked before the shop gets another site over it.
    let web2_is_off = |on_web1: Vec<SiteInfo>| looked(vec![sites("web1", Ok(on_web1)), sites("web2", Err("timed out".to_string()))]).unwrap();
    let asked = Err(PagesError::MayStand { host: "shop.example.org".to_string(), silent: names(&["web2"]) });
    assert_eq!(web2_is_off(Vec::new()).may_begin("shop.example.org", &[]), asked);
    assert_eq!(web2_is_off(vec![shop(false, &[1], None)]).may_begin("shop.example.org", &names(&["web3"])), asked, "the yes was for another server");
    assert_eq!(web2_is_off(Vec::new()).may_begin("shop.example.org", &names(&["web2"])), Ok(()));
    assert_eq!(looked(vec![sites("web1", Ok(Vec::new()))]).unwrap().may_begin("shop.example.org", &[]), Ok(()), "every server answered");
}

#[test]
fn a_domain_is_here_elsewhere_or_not_there_yet() {
    let ip = |text: &str| text.parse::<std::net::IpAddr>().unwrap();
    let here = [ServerAt::Known(vec![ip("192.0.2.7"), ip("2001:db8::7")])];
    assert_eq!(domain_look(&Ok(vec![ip("198.51.100.1"), ip("192.0.2.7")]), &here), DomainLook::Here);
    assert_eq!(domain_look(&Ok(vec![ip("198.51.100.1")]), &here), DomainLook::Elsewhere(vec!["198.51.100.1".to_string()]));
    assert_eq!(domain_look(&Ok(vec![ip("198.51.100.1")]), &[]), DomainLook::NotLooked);
    assert_eq!(domain_look(&Ok(vec![ip("198.51.100.1")]), &[ServerAt::Known(vec![ip("192.0.2.7")]), ServerAt::NotKnown]), DomainLook::NotLooked);
    for nothing in [Ok(Vec::new()), Err("not found".to_string())] {
        assert_eq!(domain_look(&nothing, &here), DomainLook::NotFound);
    }
}

#[test]
fn a_site_without_a_certificate_is_not_open_yet() {
    let list = |one: &str, two: &str| format!(r#"{{"proxies":[{{"name":"vps1","sites":[{{"host":"shop.example.org","certificate":{one}}}]}},{{"name":"vps2","sites":[{{"host":"shop.example.org","certificate":{two}}}]}}]}}"#);
    let (none, own, serving) = (r#"{"state":"none"}"#, r#"{"state":"none","self_signed":true}"#, r#"{"state":"serving"}"#);
    let look = |list: &str, servers: &[&str]| with_certificate(DomainLook::Here, list.as_bytes(), &servers.iter().map(ToString::to_string).collect::<Vec<_>>(), "shop.example.org");
    assert_eq!(look(&list(none, own), &["vps1", "vps2"]), DomainLook::NoCertificate);
    assert_eq!(look(&list(none, serving), &["vps1", "vps2"]), DomainLook::Here, "one of them has it");
    assert_eq!(look(&list(none, none), &["vps1", "vps2", "vps3"]), DomainLook::Here, "a silent server may have it");
    assert_eq!(look("", &["vps1"]), DomainLook::Here);
    assert_eq!(with_certificate(DomainLook::NotFound, list(none, none).as_bytes(), &["vps1".to_string()], "shop.example.org"), DomainLook::NotFound);
}

#[test]
fn the_file_of_a_folder_says_what_is_made_smaller() {
    let dir = TempDir::new("pages-real-smaller");
    let folder = dir.path().display().to_string();
    match smaller_of(&folder) {
        Err(PagesError::Refused(words)) => assert_eq!(words.key, "azworkspace-pages-advanced-no-file"),
        other => panic!("{other:?}"),
    }
    let file = |more: &str| std::fs::write(dir.path().join("azproxy.json"), format!("{{ \"format\": 3, \"site\": {{ \"name\": \"A\", \"hosts\": [\"a.test\"], \"kind\": \"static\" }}{more} }}")).unwrap();
    file("");
    assert_eq!(smaller_of(&folder).unwrap(), Smaller::ALL);
    file(", \"optimize\": { \"pictures\": false }");
    assert_eq!(smaller_of(&folder).unwrap(), [Smaller::Texts, Smaller::Copies]);
    file(", \"optimise\": 1");
    assert!(matches!(smaller_of(&folder), Err(PagesError::Failed(_))));
}

/// The folder of a WordPress that AzDrive made: the form knows its title and its language, the site gets the address that is typed, and the
/// values of the setup do not go into the folder.
#[test]
fn a_new_site_from_a_folder_takes_the_folder_as_it_is() {
    let (dir, home, _keyring, pages) = bench("pages-real-folder-site", &["web1"]);
    has_network(&home, "main", &["web1"]);
    let own = dir.path().join("my shop");
    let starter = azlin_sdt::starters::STARTERS.iter().find(|starter| starter.id() == "wordpress").expect("WordPress");
    for (path, text) in starter.render("My shop", "de_DE_formal").into_iter().chain([("app/wp-login.php".to_string(), "<?php".to_string())]) {
        let at = own.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let folder = own.display().to_string();
    let look = || pages.look_folder(&folder).unwrap();
    let setup = FolderSetup { title: "My shop".to_string(), language: "de_DE_formal".to_string() };
    assert_eq!(look(), FolderLook::HasSiteFile { workflow: None, address: None, setup: Some(setup.clone()) }, "the address of the template is nobody's");
    let bind = BindPlan { host: "shop.kestrel.test".to_string(), alias: "main".to_string(), engine: Engine::MySql, url: "mysql://wp@db.kestrel.test/wp".to_string(), access: DbAccess::ReadWrite, secret_name: None };
    let plan = MakePlan { kind: AppKind::WordPress, files: SiteFiles::Folder(folder.clone()), host: "shop.kestrel.test".to_string(), network: "main".to_string(), proxies: names(&["web1"]), without: Vec::new(), title: "My shop".to_string(), admin: "ada".to_string(), email: "ada@kestrel.test".to_string(), language: "de_DE_formal".to_string(), database: bind };
    let secrets = MakeSecrets { database: Secret::new("Kestrel-Lagoon-7") };
    // no server answers: nobody knows whether the address is free, and the folder stays as it is
    assert_eq!(pages.make_site(&plan, &secrets, &|_| {}).unwrap_err(), PagesError::Unreachable);
    assert_eq!(look(), FolderLook::HasSiteFile { workflow: None, address: None, setup: Some(setup.clone()) });
    // an earlier try got the app from its makers
    let sites = dir.path().join("Azlin Sites");
    std::fs::create_dir_all(sites.join("shop.kestrel.test")).unwrap();
    std::fs::write(sites.join("shop.kestrel.test/setup.json"), plan.setup_json()).unwrap();
    let before = std::fs::read_to_string(own.join("setup.json")).unwrap();
    pages.take_folder(&own, "shop.kestrel.test", &sites).unwrap();
    assert_eq!(look(), FolderLook::HasSiteFile { workflow: None, address: Some("shop.kestrel.test".to_string()), setup: Some(setup) });
    assert_eq!(std::fs::read_to_string(own.join("setup.json")).unwrap(), before);
    assert!(!sites.join("shop.kestrel.test/setup.json").exists(), "a later site that is made without the folder starts anew");
    // what the folder says beside the form goes into the setup
    std::fs::write(own.join("setup.json"), r#"{"title": "Old", "public": false}"#).unwrap();
    let values: serde_json::Value = serde_json::from_str(&AzproxyPages::setup_of(&plan).unwrap()).unwrap();
    assert_eq!((values["title"].as_str(), values["public"].as_bool()), (Some("My shop"), Some(false)));
    std::fs::write(own.join("setup.json"), "{").unwrap();
    assert!(matches!(AzproxyPages::setup_of(&plan), Err(PagesError::Refused(words)) if words.key == "azworkspace-newsite-setup-broken"));
    // what the step would refuse at the end is said before anything is sent, and a password is written nowhere
    for (text, key, name) in [
        (r#"{"password": "Kestrel-Lagoon-7"}"#, "azworkspace-newsite-setup-password", None),
        (r#"{"timezone": 2}"#, "azworkspace-newsite-setup-value", Some("timezone")),
        (r#"{"colour": "red"}"#, "azworkspace-newsite-setup-value", Some("colour")),
    ] {
        std::fs::write(own.join("setup.json"), text).unwrap();
        let wanted = name.iter().fold(Words::new(key), |words, name| words.arg("name", name));
        assert_eq!(pages.make_site(&plan, &secrets, &|_| {}).unwrap_err(), PagesError::Refused(wanted));
        assert!(!sites.join("shop.kestrel.test.setup.json").exists());
    }
    // an earlier try made the folder itself, and the person put a theme into it
    let fetched = sites.join("shop.kestrel.test");
    for file in ["azproxy.json", "setup.json"] {
        std::fs::copy(own.join(file), fetched.join(file)).unwrap();
    }
    pages.take_folder(&fetched, "shop.kestrel.test", &sites).unwrap();
    assert!(fetched.join("setup.json").exists());
    // two addresses are the choice of a person
    let site_file = std::fs::read_to_string(own.join("azproxy.json")).unwrap().replace("\"shop.kestrel.test\"", "\"www.kestrel.test\", \"kestrel.test\"");
    std::fs::write(own.join("azproxy.json"), &site_file).unwrap();
    assert!(matches!(pages.take_folder(&own, "new.kestrel.test", &sites), Err(PagesError::Refused(words)) if words.key == "azworkspace-newsite-folder-other"));
    pages.take_folder(&own, "kestrel.test", &sites).unwrap();
    assert_eq!(std::fs::read_to_string(own.join("azproxy.json")).unwrap(), site_file);
    // the folder with azproxy's keys in it is no site
    assert!(matches!(pages.take_folder(dir.path(), "shop.kestrel.test", &sites), Err(PagesError::Failed(_))));
}

/// "The servers did not do it. The log has the reason." was all that a new website of AzDrive said that nobody had built.
#[test]
fn a_new_website_that_is_not_built_says_the_commands_before_a_key_is_asked_for() {
    let (dir, home, keyring, pages) = bench("pages-real-not-built", &["web1"]);
    has_network(&home, "main", &["web1"]);
    let shop = dir.path().join("sites/shop");
    std::fs::create_dir_all(&shop).unwrap();
    std::fs::write(shop.join("azproxy.json"), r#"{"format": 3, "site": {"name": "Shop", "hosts": ["shop.example.org"], "kind": "static"}, "package": {"root": "dist"}}"#).unwrap();
    std::fs::write(shop.join("package.json"), r#"{"scripts": {"build": "astro build"}, "dependencies": {"astro": "5.1.0"}}"#).unwrap();
    std::fs::write(shop.join("package-lock.json"), "{}").unwrap();
    std::fs::create_dir_all(shop.join("src/pages")).unwrap();
    std::fs::write(shop.join("src/pages/index.astro"), "<h1>Shop</h1>").unwrap();
    let plan = DeployPlan { site: SitePlan { page: "page-1".to_string(), network: "main".to_string(), host: "shop.example.org".to_string() }, version: 1, staged: false, smaller: None };
    let before = keyring.counts();
    let deploy = || pages.deploy(&plan, &DeploySource::Folder(shop.display().to_string()));
    let said = || match deploy() {
        Err(PagesError::Refused(words)) => words,
        other => panic!("{other:?}"),
    };
    let words = said();
    assert_eq!((words.key.as_str(), words.get("install"), words.get("build")), ("azworkspace-pages-deploy-not-built-two", Some("npm ci"), Some("npm run build")));
    std::fs::create_dir(shop.join("node_modules")).unwrap();
    let words = said();
    assert_eq!((words.key.as_str(), words.get("build")), ("azworkspace-pages-deploy-not-built-one", Some("npm run build")));
    assert_eq!(keyring.counts(), before);
    std::fs::create_dir(shop.join("dist")).unwrap();
    std::fs::write(shop.join("dist/index.html"), "<h1>Shop</h1>").unwrap();
    assert_eq!(deploy().unwrap_err(), PagesError::Unreachable, "it is built: next are the servers, which say whether a key is made");
}
