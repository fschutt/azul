use serde_json::Value;

use super::*;
use crate::{
    bundled::Bundled,
    cache_trust::Signing,
    location::Location,
    runner::wasmer_args,
    scratch::{Held, Scratch},
    tools::Database,
    tools_list::{List, ToolLine},
};

static GUEST: &str = include_str!("../../azci-tools/ca-bundle/guest.json");
static TOOLS: &str = include_str!("../../azci-tools/tools.json");

fn scratch(name: &str) -> Scratch {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-guest-ca-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn store(name: &str) -> Held<Store> {
    let root = scratch(name);
    Held::new(Store { root: root.to_path_buf() }, root)
}

fn tool(name: &str) -> Used {
    Used { name: name.to_string(), digest: format!("sha384:{}", "b".repeat(96)), package: true }
}

fn after(args: &[String], flag: &str) -> Vec<String> {
    args.windows(2).filter(|pair| pair[0] == flag).map(|pair| pair[1].clone()).collect()
}

fn shared(read_only: bool, door: bool) -> Trust {
    Trust { folder: PathBuf::from("/s/ca/1"), read_only, door }
}

fn job(tools: &[&str], variables: &[(&str, &str)], trust: Trust) -> Vec<String> {
    let spec = Spec {
        tools: tools.iter().map(|name| tool(name)).collect(),
        variables: variables.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect(),
        trust: Some(trust),
        ..Spec::default()
    };
    let mut args = wasmer_args(None, &spec, None);
    // what is not for the engine
    args.truncate(args.iter().position(|arg| arg == "--").unwrap());
    args
}

#[test]
fn the_file_of_azci_is_the_one_of_its_row() {
    let tools: Value = serde_json::from_str(TOOLS).unwrap();
    let row = tools["tools"].as_array().unwrap().iter().find(|row| row["name"] == NAME).unwrap();
    assert_eq!(row["version"], OWN_VERSION);
    assert_eq!(format!("sha384:{}", row["ca"]["sha384"].as_str().unwrap()), OWN_DIGEST);
    assert_eq!(replicate::sha384(|to| to.write_all(OWN).map_err(|e| e.to_string())).unwrap(), OWN_DIGEST);
    // it can travel with a job
    assert_eq!(Used::parse(&own().to_text()), Some(own()));
    assert!(is_bundle(&own()) && is_own(&own()) && !is_bundle(&tool(NAME)));
}

/// The suite of the tools reads guest.json: what it proves has to be what a job gets.
#[test]
fn a_job_gets_what_the_suite_proves() {
    let guest: Value = serde_json::from_str(GUEST).unwrap();
    let pair = |mount: &Value| (mount[0].as_str().unwrap().to_string(), mount[1].as_str().unwrap().to_string());
    let own = |(part, place): &(&str, &str)| (part.to_string(), place.to_string());
    assert_eq!(guest["names"].as_array().unwrap().iter().map(|name| name.as_str().unwrap()).collect::<Vec<_>>(), NAMES);
    let files = guest["files"].as_object().unwrap();
    assert_eq!(files.len(), FILES.len());
    for (name, text) in FILES {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../azci-tools/ca-bundle").join(files[name].as_str().unwrap());
        assert_eq!(fs::read_to_string(file).unwrap(), text, "{name}");
    }
    assert_eq!(guest["mounts"].as_array().unwrap().iter().map(pair).collect::<Vec<_>>(), MOUNTS.iter().map(own).collect::<Vec<_>>());
    let mounts_of: Vec<_> = guest["mounts_of"].as_object().unwrap().iter().flat_map(|(tool, all)| all.as_array().unwrap().iter().map(|one| (tool.clone(), pair(one)))).collect();
    assert_eq!(mounts_of, MOUNTS_OF.iter().map(|(tool, mount)| (tool.to_string(), own(mount))).collect::<Vec<_>>());
    assert_eq!(guest["variables"], serde_json::json!({ "SSL_CERT_FILE": FILE }));
    let mut of_tools: Vec<_> = guest["variables_of"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(tool, all)| all.as_object().unwrap().iter().map(|(name, value)| (tool.clone(), (name.clone(), value.as_str().unwrap().to_string()))))
        .collect();
    let mut here: Vec<_> = VARIABLES_OF.iter().map(|(tool, one)| (tool.to_string(), own(one))).collect();
    of_tools.sort();
    here.sort();
    assert_eq!(of_tools, here);
}

#[test]
fn every_guest_reads_the_file_at_both_places_and_is_told_by_one_variable() {
    let args = job(&["curl"], &[], shared(true, false));
    assert_eq!(after(&args, "--volume-ro"), ["/s/ca/1/ssl:/etc/ssl", "/s/ca/1/ssl/certs:/etc/ssl/certs"]);
    assert!(after(&args, "--volume").is_empty());
    assert_eq!(after(&args, "--env")[1..], [format!("SSL_CERT_FILE={FILE}")]);
    // a job without it is as it was
    let bare = wasmer_args(None, &Spec { tools: vec![tool("node")], ..Spec::default() }, None);
    assert!(after(&bare, "--volume-ro").is_empty() && after(&bare, "--env").len() == 1);
}

#[test]
fn the_programs_with_a_list_of_their_own_are_told_as_well() {
    let ro = shared(true, false);
    for name in ["node", "node-quickjs"] {
        assert_eq!(after(&job(&[name], &[], ro.clone()), "--env")[2..], ["NODE_OPTIONS=--require /etc/ssl/azci/node.js"], "{name}");
    }
    for name in ["php", "wasix-php"] {
        assert_eq!(after(&job(&[name], &[], ro.clone()), "--env")[2..], ["PHP_INI_SCAN_DIR=/etc/ssl/azci"], "{name}");
    }
    let python = job(&["python"], &[], ro.clone());
    assert_eq!(after(&python, "--env").len(), 2);
    assert_eq!(after(&python, "--volume-ro")[2], "/s/ca/1/pip:/etc/xdg/pip");
    // both nodes: the variable once
    assert_eq!(after(&job(&["node", "node-quickjs"], &[], ro.clone()), "--env").len(), 3);
    // a package of the registry of Wasmer may be any of them
    let spec = Spec { packages: vec![crate::package::Package::Registry("python/python".to_string())], trust: Some(ro), ..Spec::default() };
    let args = wasmer_args(None, &spec, None);
    assert_eq!(after(&args, "--env").len(), 4);
    assert_eq!(after(&args, "--volume-ro").len(), 3);
}

#[test]
fn what_the_job_sets_stays() {
    let ro = || shared(true, false);
    assert_eq!(after(&job(&["curl"], &[("SSL_CERT_FILE", "/work/mine.pem")], ro()), "--env")[1..], ["SSL_CERT_FILE=/work/mine.pem"]);
    // options of node: those of the job, and behind them the script
    assert_eq!(
        after(&job(&["node"], &[("NODE_OPTIONS", "--max-old-space-size=4096")], ro()), "--env")[1..],
        ["NODE_OPTIONS=--max-old-space-size=4096 --require /etc/ssl/azci/node.js".to_string(), format!("SSL_CERT_FILE={FILE}")]
    );
    // node adds these to the file by itself
    assert!(after(&job(&["node"], &[("NODE_EXTRA_CA_CERTS", "/work/mine.pem")], ro()), "--env").contains(&"NODE_EXTRA_CA_CERTS=/work/mine.pem".to_string()));
    // pip follows the variables of OpenSSL only without the settings of azci
    for name in ["SSL_CERT_FILE", "SSL_CERT_DIR"] {
        assert_eq!(after(&job(&["python"], &[(name, "/work/mine")], ro()), "--volume-ro").len(), 2, "{name}");
    }
    // the variables that win over a weaker setting of the job are not set
    for name in BEHIND_A_DOOR {
        assert!(!after(&job(&["curl", "python", "node", "php"], &[], ro()), "--env").iter().any(|v| v.starts_with(&format!("{name}="))), "{name}");
    }
}

#[test]
fn behind_a_door_every_way_leads_to_its_authority() {
    let args = job(&["python"], &[("SSL_CERT_FILE", "/work/mine.pem"), ("PIP_CERT", "/work/mine.pem")], shared(true, true));
    let env = after(&args, "--env");
    for name in BEHIND_A_DOOR.iter().filter(|name| **name != "PIP_CERT") {
        assert!(env.contains(&format!("{name}={FILE}")), "{name}");
    }
    assert!(env.contains(&"PIP_CERT=/work/mine.pem".to_string()) && !env.contains(&format!("PIP_CERT={FILE}")));
    assert_eq!(after(&args, "--volume-ro").len(), 3);
}

#[test]
fn cargo_is_told_where_the_door_is_and_no_other_program_is() {
    let proxy = |tools: &[&str], variables: &[(&str, &str)], door: bool| after(&job(tools, variables, shared(true, door)), "--env").into_iter().filter(|v| v.to_ascii_lowercase().contains("proxy")).collect::<Vec<_>>();
    assert_eq!(proxy(&["cargo"], &[], true), ["CARGO_HTTP_PROXY=http://127.0.0.1:1"]);
    assert_eq!(proxy(&["cargo"], &[("CARGO_HTTP_PROXY", "http://127.0.0.1:8080")], true), ["CARGO_HTTP_PROXY=http://127.0.0.1:8080"]);
    assert!(proxy(&["cargo"], &[], false).is_empty() && proxy(&["curl", "node", "python"], &[], true).is_empty());
}

#[test]
fn jobs_with_the_same_file_share_a_folder_and_a_door_gets_one_of_its_own() {
    let store = store("folder");
    let work = store.root.join("job");
    let one = trust(&store, &[own(), tool("curl")], &work, None, true).unwrap();
    // a job that came without a file: the one of azci
    assert_eq!(trust(&store, &[tool("curl")], &work, None, true).unwrap(), one);
    assert!(one.folder.starts_with(tool_use::folder(&store)) && !work.exists());
    for name in NAMES {
        assert_eq!(fs::read(one.folder.join(name)).unwrap(), OWN, "{name}");
    }
    assert!(fs::read_dir(one.folder.parent().unwrap()).unwrap().count() == 1, "a part was left behind");
    // another file, another folder
    let mut other = own();
    other.digest = replicate::sha384(|to| to.write_all(b"other").map_err(|e| e.to_string())).unwrap();
    tool_use::take(&store, &other, &b"other"[..]).unwrap();
    let second = trust(&store, &[other], &work, None, true).unwrap();
    assert!(second.folder != one.folder && fs::read(second.folder.join(NAMES[2])).unwrap() == b"other");

    let pem = "-----BEGIN CERTIFICATE-----\nQQ==\n-----END CERTIFICATE-----\n";
    let door = trust(&store, &[own()], &work, Some(pem), true).unwrap();
    assert!(door.door && door.folder.starts_with(&work));
    for name in NAMES {
        assert_eq!(fs::read_to_string(door.folder.join(name)).unwrap(), pem, "{name}: the authority of the door and no other");
    }
    assert!(trust(&store, &[own()], &work, Some(""), true).is_err());
}

#[test]
fn a_guest_that_could_write_to_the_folder_gets_a_copy() {
    let store = store("copy");
    let work = store.root.join("job");
    let copy = trust(&store, &[own()], &work, None, false).unwrap();
    assert!(copy.folder.starts_with(&work) && !copy.read_only);
    assert_eq!(fs::read(copy.folder.join(NAMES[2])).unwrap(), OWN);
    let args = job(&[], &[], copy);
    assert!(after(&args, "--volume-ro").is_empty());
    assert_eq!(after(&args, "--volume").len(), 2);
}

#[test]
fn the_folder_of_this_machine_is_not_in_the_text_of_a_job() {
    let spec = Spec { trust: Some(shared(true, false)), ..Spec::default() };
    assert!(!spec.to_text().contains("/s/ca"));
    assert_eq!(Spec::parse(&spec.to_text()).unwrap().trust, None);
}

/// A store with a file of authorities for each version; the file says its version.
fn shelf(file: &Path, versions: &[&str]) -> Vec<String> {
    let digests: Vec<String> = versions.iter().map(|version| replicate::sha384(|to| to.write_all(version.as_bytes()).map_err(|e| e.to_string())).unwrap()).collect();
    let mut statements: Vec<String> = replicate::SCHEMA.iter().map(|s| s.to_string()).collect();
    statements.push("ALTER TABLE tools ADD COLUMN provenance TEXT".to_string());
    for (version, digest) in versions.iter().zip(&digests) {
        statements.push(format!(
            "INSERT INTO tools (name, version, target, digest, size, chunks, file, source, smoke, provenance) VALUES ('{NAME}', '{version}', '{TARGET}', '{digest}', {}, 1, \
             'ca-bundle-{version}.pem', 'build', '', '{{\"patches\":[]}}')",
            version.len()
        ));
        let hex: String = version.bytes().map(|b| format!("{b:02X}")).collect();
        statements.push(format!("INSERT INTO chunks VALUES ('{digest}', 0, X'{hex}')"));
    }
    Bundled.sqlite(file, &statements).unwrap();
    digests
}

fn line(version: &str, digest: &str) -> ToolLine {
    ToolLine { name: NAME.to_string(), version: version.to_string(), target: TARGET.to_string(), digest: digest.to_string(), variables: Vec::new() }
}

/// The guard of a list that the store signed, as a machine keeps it.
fn listed(setup: &Setup, release: &Signing, tools: Vec<ToolLine>) -> Guard {
    crate::tools_list::keep_signed(&setup.cache, release, &List { serial: 5, issued_s: 100, tools, modules: Vec::new() }).unwrap();
    Guard::kept(&setup.cache, Ok(release.verify_keys()), 200, 30)
}

fn setup(root: &Path, master: Option<&str>) -> Setup {
    fs::create_dir_all(root.join("cache")).unwrap();
    let master = master.map(|name| Location::Database(Database::File(root.join(name))));
    Setup { own: None, cache: root.join("cache/tools.db"), master, scratch: root.join("scratch") }
}

/// What a job of now gets, as the text of the file, and what is said.
fn gets(store: &Store, setup: &Setup, guard: &Guard) -> (Result<String, String>, Vec<String>) {
    let mut said = Vec::new();
    let used = bring(store, setup, &Bundled, guard, &mut |line| said.push(line));
    let text = used.map(|used| {
        assert!(is_bundle(&used));
        let bytes = fs::read(tool_use::blob(store, &used)).unwrap();
        if bytes == OWN { "own".to_string() } else { String::from_utf8(bytes).unwrap() }
    });
    (text, said)
}

/// The reason for all of this: a list with an authority less reaches a machine that has the list before.
#[test]
fn a_newer_list_takes_the_place_of_the_one_that_is_cached() {
    let store = store("newer");
    let digests = shelf(&store.root.join("master.db"), &["2025-01-01", "2027-01-05", "2027-01-05-r2", "2027-11-02"]);
    let release = Signing::generate().unwrap();
    let online = setup(&store.root, Some("master.db"));
    let lines = |upto: usize| [("2025-01-01", 0), ("2027-01-05", 1), ("2027-01-05-r2", 2), ("2027-11-02", 3)][..upto].iter().map(|(version, at)| line(version, &digests[*at])).collect::<Vec<_>>();
    assert_eq!(gets(&store, &online, &listed(&online, &release, Vec::new())).0.unwrap(), "own", "a list that names none");
    assert_eq!(gets(&store, &online, &listed(&online, &release, lines(1))).0.unwrap(), "own", "an older one of the store");
    assert_eq!(gets(&store, &online, &listed(&online, &release, lines(2))).0.unwrap(), "2027-01-05");
    assert_eq!(gets(&store, &online, &listed(&online, &release, lines(3))).0.unwrap(), "2027-01-05-r2", "the same source with an authority less");
    // the newest does not come: the newest of this machine, and the job says so
    let offline = setup(&store.root, None);
    let (got, said) = gets(&store, &offline, &listed(&offline, &release, lines(4)));
    assert_eq!(got.unwrap(), "2027-01-05-r2");
    assert_eq!(said.len(), 1);
    assert!(said[0].starts_with("the certificate authorities of 2027-11-02 did not come, this job has an older list"), "{said:?}");
    let (got, _) = gets(&store, &online, &listed(&online, &release, lines(4)));
    assert_eq!(got.unwrap(), "2027-11-02");
    // nothing says which one is right: the one of azci
    assert_eq!(gets(&store, &online, &Guard::kept(&store.root.join("elsewhere/tools.db"), Ok(release.verify_keys()), 200, 30)).0.unwrap(), "own");
}

#[test]
fn a_file_that_was_withdrawn_is_not_taken() {
    let store = store("withdrawn");
    let digests = shelf(&store.root.join("master.db"), &["2027-01-05"]);
    let release = Signing::generate().unwrap();
    let online = setup(&store.root, Some("master.db"));
    let out = |version: &str, digest: &str| ToolLine { target: format!("withdrawn/{TARGET}/holds-a-dropped-authority"), ..line(version, digest) };
    // the one of azci, with a newer one and without
    let guard = listed(&online, &release, vec![out(OWN_VERSION, OWN_DIGEST), line("2027-01-05", &digests[0])]);
    assert_eq!(gets(&store, &online, &guard).0.unwrap(), "2027-01-05");
    assert!(still_good(&guard).is_err(), "a machine does not take it from another one either");
    let guard = listed(&online, &release, vec![out(OWN_VERSION, OWN_DIGEST)]);
    let why = gets(&store, &online, &guard).0.unwrap_err();
    assert!(why.contains(OWN_VERSION) && why.contains("withdrawn") && why.contains("azci update"), "{why}");
    // one of the store
    let guard = listed(&online, &release, vec![out("2027-01-05", &digests[0])]);
    assert_eq!(gets(&store, &online, &guard).0.unwrap(), "own");
    assert!(still_good(&guard).is_ok());
}

#[test]
fn a_store_of_the_user_decides_by_itself() {
    let store = store("own-store");
    shelf(&store.root.join("mine.db"), &["2020-01-01", "2020-02-01"]);
    shelf(&store.root.join("empty.db"), &[]);
    let own = |name: &str| Setup { own: Some(Location::Database(Database::File(store.root.join(name)))), ..setup(&store.root, None) };
    assert_eq!(gets(&store, &own("mine.db"), &Guard::off()).0.unwrap(), "2020-02-01");
    assert_eq!(gets(&store, &own("empty.db"), &Guard::off()).0.unwrap(), "own");
}
