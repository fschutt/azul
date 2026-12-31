use std::fs;

use super::*;
use crate::{
    azci_json::tests::{build, rules, unapproved},
    scratch::Scratch,
};

static PEM: &str = "-----BEGIN CERTIFICATE-----\nQQ==\n-----END CERTIFICATE-----\n";

fn scratch(name: &str) -> Scratch {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-door-guest-{name}-{}", std::process::id())));
    fs::create_dir_all(root.join("job/work")).unwrap();
    root
}

#[test]
fn the_word_of_a_step_is_beside_its_folder_until_the_engine_starts() {
    let root = scratch("file");
    let work = root.join("job/work");
    let loopback = Some(PathBuf::from("/run/user/1/azci-x/job"));
    let via = Via { address: "127.0.0.1:4711".to_string(), word: "Bearer abc".to_string(), loopback, services: vec!["/run/user/1/azci-x/0/6379".into()], authority: PEM.to_string() };
    note(&work, Some(&via)).unwrap();
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(root.join("job/door")).unwrap().permissions()) & 0o077, 0);
    assert!(take(&work) == Some(via) && take(&work).is_none());
    let file = |address: &str, word: &str, authority: &str| json!({"address": address, "word": word, "authority": authority}).to_string();
    fs::write(root.join("job/door"), file("127.0.0.1:1", "x", PEM)).unwrap();
    assert!(take(&work).is_some());
    let no_authority = r#"{"address": "127.0.0.1:1", "word": "x"}"#.to_string();
    for bad in [String::new(), "{}".to_string(), file("192.0.2.1:80", "x", PEM), file("127.0.0.1", "x", PEM), file("127.0.0.1:1", "a\nb", PEM), file("127.0.0.1:1", "x", ""), no_authority] {
        fs::write(root.join("job/door"), &bad).unwrap();
        assert!(take(&work).is_none(), "{bad}");
    }
}

#[test]
fn a_guest_is_led_to_the_door_and_told_nothing_of_the_word() {
    let loopback = Some(PathBuf::from("/run/user/1/azci-x/job"));
    let via = Via { address: "127.0.0.1:4711".to_string(), word: "Bearer abc".to_string(), loopback, services: Vec::new(), authority: PEM.to_string() };
    let mut args: Vec<String> = ["run", "--net=dns:allow=api.github.com:443", "node", "--", "x"].map(str::to_string).to_vec();
    lead(&mut args, &via);
    assert_eq!(&args[..4], ["run", "--net-via=127.0.0.1:4711", "--net-loopback=/run/user/1/azci-x/job", "node"]);
    assert!(args.ends_with(&["node", "--", "x"].map(str::to_string)) && !args.iter().any(|arg| arg.starts_with("--net=") || arg.contains("abc")));
    assert_eq!(word(&via), ("WASMER_NET_VIA_AUTH", "Bearer abc"));
}

fn opened(root: &Scratch, secrets: &[(&str, &str)], json: &str, has_engine: bool) -> Result<(Keeper, Values, Vec<String>), String> {
    let store = Store::open_at(root.join("store")).unwrap();
    let mut facts = Facts::default();
    facts.set("repository", "acme/site".to_string());
    let ask = Opening { store: &store, root, clone: root, facts: &facts, workflow: "ci.yml", job: "build", work: Work::File("ci.yml"), permissions: crate::github_rights::Rights::Unsaid, no_login: false, has_engine, away: false, seconds: 60, native: false };
    let file = crate::azci_json::read(json).unwrap();
    let rules = rules(&file, Some(&file));
    let mut values: Values = secrets.iter().map(|(name, value)| ((*name).to_string(), Zeroizing::new((*value).to_string()))).collect();
    Keeper::with(&ask, &mut values, Loaded { file: HasFile::Yes, rules, ..Loaded::default() }.of_job(&build()), false).map(|(keeper, packed, names)| (keeper, secrets::unpack(&packed).unwrap(), names))
}

#[test]
fn a_job_has_a_token_for_the_door_and_the_values_that_azci_json_leaves_it() {
    let root = scratch("open");
    let json = r#"{"version": 1, "secrets": {"may_go_to": {"NPM_TOKEN": ["registry.npmjs.org"]}, "in_job": ["GPG_KEY"]}}"#;
    let secrets = [("NPM_TOKEN", "npm_0123456789abcdefghij"), ("GPG_KEY", "gpg-0123456789"), ("OTHER", "other-0123456789")];
    let (keeper, job, names) = opened(&root, &secrets, json, true).unwrap();
    assert!(keeper.answers() && keeper.has_a_door() && keeper.is_strict("OTHER") && names == ["GITHUB_TOKEN", "GPG_KEY", "NPM_TOKEN", "OTHER"]);
    assert!(job["GITHUB_TOKEN"].starts_with("ghs_") && *job["NPM_TOKEN"] != "npm_0123456789abcdefghij" && *job["GPG_KEY"] == "gpg-0123456789" && *job["OTHER"] == "other-0123456789");
    let names = |list: &[&str]| list.iter().map(|name| (*name).to_string()).collect::<BTreeSet<_>>();
    assert!(keeper.let_in(1, "signs", false, &names(&["GPG_KEY", "NPM_TOKEN"])).unwrap().is_none(), "a step with the key has no network");
    let (via, pass) = keeper.let_in(2, "publishes", false, &names(&["NPM_TOKEN"])).unwrap().unwrap();
    assert!(via.word.starts_with("Bearer ") && via.authority.starts_with("-----BEGIN CERTIFICATE-----"));
    assert!(keeper.end(&pass).is_empty());
}

#[test]
fn an_engine_without_a_way_to_a_door_runs_the_job_as_before() {
    let root = scratch("old");
    let json = r#"{"version": 1, "network": {"jobs": {"ci.yml": {"build": ["a.example"]}}}, "secrets": {"may_go_to": {"NPM_TOKEN": ["registry.npmjs.org"]}}}"#;
    let (keeper, job, names) = opened(&root, &[("GITHUB_TOKEN", "ghp_real0123456789"), ("NPM_TOKEN", "npm_0123456789abcdefghij")], json, false).unwrap();
    assert!(!keeper.answers() && !keeper.has_a_door() && names == ["GITHUB_TOKEN", "NPM_TOKEN"] && *job["GITHUB_TOKEN"] == "ghp_real0123456789");
    assert!(*job["NPM_TOKEN"] != "npm_0123456789abcdefghij", "what azci.json closes is closed with every engine");
    assert!(keeper.notes.iter().any(|note| note.contains("no way to the hosts")), "{:?}", keeper.notes);
    let (_, job, _) = opened(&root, &[], r#"{"version": 1}"#, false).unwrap();
    assert!(job.is_empty(), "no token that is worth nothing");
}

#[test]
fn the_token_of_the_user_stays_outside() {
    let root = scratch("real");
    let (keeper, job, _) = opened(&root, &[("GITHUB_TOKEN", "ghp_real0123456789")], r#"{"version": 1}"#, true).unwrap();
    assert!(job["GITHUB_TOKEN"].starts_with("ghp_") && *job["GITHUB_TOKEN"] != "ghp_real0123456789");
    assert_eq!(keeper.vault.hosts().collect::<Vec<_>>(), ["api.github.com", "uploads.github.com"]);
    assert!(keeper.has_a_door() && !keeper.answers(), "a script does not write to GitHub itself because the user gave a token");
    let why = opened(&root, &[], r#"{"version": 1, "network": {"github": "github"}}"#, true).err().unwrap();
    assert!(why.contains("--secret GITHUB_TOKEN"), "{why}");
}

#[test]
fn a_step_with_a_secret_that_waits_for_approval_does_not_run_with_its_stand_in() {
    let root = scratch("waits");
    let store = Store::open_at(root.join("store")).unwrap();
    let mut facts = Facts::default();
    facts.set("repository", "acme/site".to_string());
    let ask = Opening { store: &store, root: &root, clone: &root, facts: &facts, workflow: "ci.yml", job: "build", work: Work::File("ci.yml"), permissions: crate::github_rights::Rights::Unsaid, no_login: false, has_engine: true, away: false, seconds: 60, native: false };
    let file = crate::azci_json::read(r#"{"version": 1, "secrets": {"may_go_to": {"A": ["a.example"], "NOWHERE": []}, "in_job": ["KEY"]}}"#).unwrap();
    let mut values: Values = ["A", "NOWHERE", "KEY"].iter().map(|name| ((*name).to_string(), Zeroizing::new("0123456789abcdef".to_string()))).collect();
    let waiting = unapproved(Some(&file));
    let (keeper, ..) = Keeper::with(&ask, &mut values, Loaded { file: HasFile::Yes, rules: waiting, ..Loaded::default() }.of_job(&build()), false).unwrap();
    let refuses = |name: &str| keeper.refuses(&BTreeSet::from([name.to_string()]));
    assert!(refuses("KEY").unwrap().contains("azci config approve") && refuses("A").is_some());
    assert!(refuses("NOWHERE").is_none(), "its owner has said that it goes nowhere");
    // a commit that takes the line out again changes nothing for the secret
    let approved = crate::azci_json::read(r#"{"version": 1, "secrets": {"in_job": ["KEY"]}}"#).unwrap();
    assert_eq!(rules(&approved, None).unspoken, BTreeSet::from(["KEY".to_string()]));
}

#[test]
fn an_ordinary_word_of_the_repository_is_not_searched_for() {
    let root = scratch("words");
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap().status.success());
    git(&["init", "-q"]);
    fs::write(repo.join("deploy.yml"), "region: us-east-1\n").unwrap();
    git(&["add", "."]);
    let values: Values = [("REGION", "us-east-1"), ("OWNER", "acme"), ("PASSWORD", "correct-horse"), ("TOKEN", "Us-East-1")].iter().map(|(name, value)| ((*name).to_string(), Zeroizing::new((*value).to_string()))).collect();
    assert_eq!(words_of_the_repository(&repo, "github.com/acme/site", &values).into_iter().collect::<Vec<_>>(), ["OWNER", "REGION"]);
}

#[test]
fn a_native_step_finds_the_door_in_its_variables() {
    // a machine without a list of roots has no door for a native job
    if roots_of_the_machine().is_none() {
        assert!(!native_has_one());
        return;
    }
    let root = scratch("native");
    let (store, mut facts) = (Store::open_at(root.join("store")).unwrap(), Facts::default());
    facts.set("repository", "acme/site".to_string());
    let ask = Opening { store: &store, root: &root, clone: &root, facts: &facts, workflow: "ci.yml", job: "build", work: Work::File("ci.yml"), permissions: crate::github_rights::Rights::Unsaid, no_login: false, has_engine: true, away: false, seconds: 60, native: true };
    let (keeper, packed, names) = Keeper::with(&ask, &mut Values::new(), Loaded::<crate::azci_json::Rules>::default().of_job(&build()), false).unwrap();
    assert!(keeper.answers() && names == ["GITHUB_TOKEN"] && !packed.is_empty());
    let folder = root.join("job");
    fs::create_dir_all(&folder).unwrap();
    let (variables, pass) = keeper.let_native_in(&folder, Path::new(crate::own_box::SEEN), 2, "a step").unwrap().unwrap();
    let of = |name: &str| variables.iter().find(|(there, _)| there == name).map(|(_, value)| value.clone()).unwrap();
    assert!(of("https_proxy").starts_with("http://azci:") && of("https_proxy").contains("@127.0.0.1:") && of("NO_PROXY").contains("localhost"));
    let trusted = fs::read_to_string(of("SSL_CERT_FILE")).unwrap();
    assert!(trusted.matches("BEGIN CERTIFICATE").count() > 1, "the roots of the machine and the one of the run");
    assert!(Path::new(&of("GH_CONFIG_DIR")).starts_with(&folder) && Path::new(&of("GIT_CONFIG_GLOBAL")).starts_with(&folder), "a login of the job is not one of the owner");
    assert!(!variables.iter().any(|(name, _)| name == "GIT_SSL_CAINFO"));
    // whatever a push to GitHub names, the door gets it; what is fetched comes from where it came
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(&folder).args(args).env("GIT_CONFIG_GLOBAL", of("GIT_CONFIG_GLOBAL")).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&["init", "-q"]);
    for (at, address) in ["https://github.com/Acme/Site", "git@github.com:Acme/Site", "ssh://git@github.com/Acme/Site"].into_iter().enumerate() {
        let name = format!("r{at}");
        git(&["remote", "add", &name, address]);
        assert_eq!((git(&["remote", "get-url", "--push", &name]).as_str(), git(&["remote", "get-url", &name]).as_str()), ("https://azci.invalid/Acme/Site", address));
    }
    assert!(keeper.end(&pass).is_empty());
}

#[test]
fn a_job_without_a_line_about_github_has_the_door_that_it_had() {
    // no azci.json, and one that says nothing about GitHub, and one that says what is so without it
    let root = scratch("default");
    let of = |json: &str| {
        let (keeper, job, names) = opened(&root, &[("NPM_TOKEN", "npm_0123456789abcdefghij")], json, true).unwrap();
        (keeper.answers(), keeper.has_a_door(), keeper.notes.clone(), names, job["GITHUB_TOKEN"].len(), *job["NPM_TOKEN"] == "npm_0123456789abcdefghij")
    };
    let plain = of(r#"{"version": 1}"#);
    assert!(plain.0 && plain.1);
    assert_eq!((of(r#"{"version": 1, "network": {"jobs": {"ci.yml": {"build": []}}}}"#), of(r#"{"version": 1, "network": {"github": "local"}}"#), of(r#"{"version": 1, "network": {"github": {"comments": "local"}}}"#)), (plain.clone(), plain.clone(), plain));
}

#[test]
fn a_computer_without_an_engine_is_judged_by_the_one_that_a_run_fetches() {
    let root = scratch("no-engine");
    let store = Store { root: root.join("no-store") };
    let pinned = std::env::var_os("AZCI_WASMER").is_none() && crate::runtime::target(std::env::consts::OS, std::env::consts::ARCH).is_some();
    if pinned {
        for feature in [Feature::Door, Feature::Loopback] {
            assert_eq!(machine_has(&store, feature, false), Has::WithTheRun, "{feature:?}");
        }
    }
    assert!(!store.root.exists(), "a look makes no store");
    assert!([Has::Here, Has::WithTheRun].iter().all(Has::in_a_run) && ![Has::No, Has::NotKnown(String::new())].iter().any(Has::in_a_run));
}
