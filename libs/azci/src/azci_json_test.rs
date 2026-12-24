use super::*;

static WHOLE: &str = r#"{
  "$schema": "https://azul.rs/schemas/azci-1.json",
  "version": 1,
  "network": {
    "default": "deny",
    "allow": ["registry.npmjs.org", "*.Example.com", {"host": "old.example", "tls": "classical"}],
    "redirects": {"githubstorage.com": "https://worker.example.com/gh/"},
    "github": {"comments": "local", "default": "local"},
    "providers": {"work": {"url": "https://gitlab.example.com/team/app", "secret": "GITLAB_TOKEN", "kind": "gitlab"}}
  },
  "pages": {"artifact": "sdt", "deploy": {"network": "team", "site": "docs.example.com", "auth": {"secret": "AZPROXY_DEPLOY"}, "as": "preview"}},
  "secrets": {
    "from": {"NPM_TOKEN": {"vault": "team", "path": "CI_NPM"}},
    "may_go_to": {"NPM_TOKEN": ["registry.npmjs.org"], "NOWHERE": []},
    "in_job": ["GPG_KEY"]
  },
  "images": {"node:20": ["node", "npm"]},
  "hooks": {"on_finish": "scripts/after-ci.sh", "on_fail": "scripts/after-ci.sh"}
}"#;

fn lines(file: &File) -> Vec<String> {
    file.asks.iter().map(Ask::to_string).collect()
}

#[test]
fn the_whole_file_is_read_and_each_line_that_opens_something_is_one_a_person_can_read() {
    let file = read(WHOLE).unwrap();
    assert_eq!(
        lines(&file),
        [
            "reach *.example.com",
            "reach old.example, also without a post-quantum key exchange",
            "reach registry.npmjs.org",
            "send githubstorage.com to https://worker.example.com/gh",
            "send the secret NPM_TOKEN to registry.npmjs.org",
            "take the secret NPM_TOKEN from the store team, where it is CI_NPM",
            "give the job the value of the secret GPG_KEY; its steps have no network",
            "publish the pages to docs.example.com on team, signed with AZPROXY_DEPLOY, as a preview",
        ]
    );
    assert_eq!(file.stand_ins.iter().map(String::as_str).collect::<Vec<_>>(), ["NOWHERE", "NPM_TOKEN"]);
    assert_eq!((file.images.len(), file.pages_folder), (1, false));
    assert_eq!(file.hooks, BTreeMap::from([("fail".to_string(), "scripts/after-ci.sh".to_string()), ("finish".to_string(), "scripts/after-ci.sh".to_string())]));
    assert_eq!(read(r#"{"version": 1}"#).unwrap(), File::default());
    assert_eq!(lines(&read(r#"{"version": 1, "network": {"github": "github"}}"#).unwrap()), ["GitHub itself answers, with your token"]);
}

#[test]
fn without_a_line_about_github_azci_answers_as_with_local() {
    for text in [r#"{"version": 1}"#, r#"{"version": 1, "network": {}}"#, r#"{"version": 1, "network": {"github": "local"}}"#, r#"{"version": 1, "network": {"github": {}}}"#, r#"{"version": 1, "network": {"github": {"comments": "local", "runs": "local"}}}"#] {
        let file = read(text).unwrap();
        assert_eq!(file, File::default(), "{text}");
        let rules = Rules::of(Some(&file), &BTreeSet::new());
        assert_eq!((rules.github(), rules), (Answer::Local, Rules::of(None, &BTreeSet::new())), "{text}: nothing to approve, and nothing is open");
    }
}

#[test]
fn a_key_that_is_not_known_names_the_nearest_and_nothing_is_guessed() {
    for (text, says) in [
        (r#"{"version": 1, "netwrok": {}}"#, r#"the file has no "netwrok": is it "network"?"#),
        (r#"{"version": 1, "network": {"alow": []}}"#, r#"network has no "alow": is it "allow"?"#),
        (r#"{"version": 1, "secrets": {"may_go": {}}}"#, r#"secrets has no "may_go""#),
        (r#"{"version": 1, "zzzzzzzz": 1}"#, "known are "),
        (r#"{"version": 1, "version": 1}"#, r#""version" is there twice"#),
        (r#"{"version": 1, "network": {"allow": [], "allow": ["a.example"]}}"#, "there twice"),
        (r#"{"version": 2}"#, "reads version 1"),
        ("{}", r#"needs "version": 1"#),
        ("[]", "is an object"),
        (r#"{"version": 1,}"#, "azci.json: "),
        (r#"{"version": 1, "network": {"default": "open"}}"#, r#"network.default is "deny" or "allow""#),
        (r#"{"version": 1, "network": {"github": {"answer": "local"}}}"#, r#"network.github has no "answer""#),
        (r#"{"version": 1, "github": "local"}"#, r#"the file has no "github""#),
        (r#"{"version": 1, "network": {"github": "locl"}}"#, r#"network.github: "locl" is no place for these calls: is it "local"?"#),
        (r#"{"version": 1, "network": {"github": {"coments": "local"}}}"#, r#"network.github has no "coments": is it "comments"?"#),
        (r#"{"version": 1, "network": {"github": {"comments": "somewhere-else"}}}"#, "network.github.comments: \"somewhere-else\" is no place for these calls: known are"),
        (r#"{"version": 1, "network": {"github": "gitlab"}}"#, r#"network.github: "gitlab" is not built yet: "local" is"#),
        (r#"{"version": 1, "network": {"github": {"comments": "gitlab"}}}"#, r#"network.github.comments: "gitlab" is not built yet"#),
        (r#"{"version": 1, "network": {"github": {"releases": "github"}}}"#, r#"network.github.releases: "github" is not built yet"#),
        (r#"{"version": 1, "network": {"github": {"issues": "work"}, "providers": {"work": {"url": "https://git.example.com/a/b", "secret": "T"}}}}"#, r#"network.github.issues: "work" is not built yet"#),
        (r#"{"version": 1, "network": {"github": {"default": "https://git.example.com/api/v3"}}}"#, r#""https://git.example.com/api/v3" is not built yet"#),
        (r#"{"version": 1, "network": {"github": "https://localhost/api"}}"#, "network.github is an address like"),
        (r#"{"version": 1, "network": {"providers": {"github": {"url": "https://a.example/b", "secret": "T"}}}}"#, "other than local and github"),
        (r#"{"version": 1, "network": {"providers": {"work": {"url": "https://a.example/b"}}}}"#, r#"network.providers.work needs "secret""#),
        (r#"{"version": 1, "network": {"providers": {"work": {"url": "http://a.example/b", "secret": "T"}}}}"#, "network.providers.work.url is an address"),
        (r#"{"version": 1, "network": {"providers": {"work": {"url": "https://a.example/b", "secret": "T", "kind": "svn"}}}}"#, r#"network.providers.work.kind is "gitlab""#),
        (r#"{"version": 1, "pages": {"deploy": {"site": "a.example", "network": "n"}}}"#, r#"needs "auth""#),
        (r#"{"version": 1, "secrets": {"may_go_to": {"A-B": []}}}"#, "is not the name of a secret"),
        (r#"{"version": 1, "secrets": {"may_go_to": {"A": ["a.example"]}, "in_job": ["A"]}}"#, "goes to no host"),
        (r#"{"version": 1, "images": {"node": []}}"#, "names no tool"),
        (r#"{"version": 1, "hooks": {"on_finsh": "x.sh"}}"#, r#"hooks has no "on_finsh": is it "on_finish"?"#),
        (r#"{"version": 1, "hooks": {"on_fail": "../x.sh"}}"#, "hooks.on_fail is a path of the repository"),
        (r#"{"version": 1, "hooks": {"on_fail": "/etc/x.sh"}}"#, "hooks.on_fail is a path of the repository"),
        (r#"{"version": 1, "images": {"node": {"match": ["x"]}}}"#, "has no match"),
    ] {
        let why = read(text).unwrap_err();
        assert!(why.starts_with("azci.json: ") && why.contains(says), "{text}: {why}");
    }
}

#[test]
fn only_the_name_of_a_public_host_is_a_host() {
    let allow = |host: &str| read(&serde_json::json!({"version": 1, "network": {"allow": [host]}}).to_string());
    for good in ["registry.npmjs.org", "*.s3.amazonaws.com", "xn--bcher-kva.example", "a_b.example"] {
        assert!(allow(good).is_ok(), "{good}");
    }
    for bad in ["localhost", "127.0.0.1", "10.0.0.1", "0x7f.1", "*", "*.com", "*.*.com", "a.example:80", "https://a.example", "a.example/", "[::1]", "a..example", ".a.example", "a.example.", "b\u{fc}cher.example", "a b.example", ""] {
        assert!(allow(bad).is_err(), "{bad}");
    }
    let redirect = |to: &str| read(&serde_json::json!({"version": 1, "network": {"redirects": {"a.example": to}}}).to_string());
    assert!(redirect("https://b.example:8443/x/y").is_ok());
    for bad in ["http://b.example", "https://192.168.1.1/x", "https://localhost/", "https://u:p@b.example/", "https://b.example/../x", "https://b.example/x?y", "https://b.example:0", "https://b.example:x/", "b.example"] {
        assert!(redirect(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_pattern_means_the_names_under_it_and_no_other() {
    for (pattern, host, is) in [
        ("a.example", "a.example", true),
        ("a.example", "b.a.example", false),
        ("*.a.example", "b.a.example", true),
        ("*.a.example", "c.b.a.example", true),
        ("*.a.example", "a.example", false),
        ("*.a.example", "bada.example", false),
        ("*.a.example", ".a.example", false),
    ] {
        assert_eq!(fits(pattern, host), is, "{pattern} {host}");
    }
}

#[test]
fn a_line_counts_only_when_it_was_approved_word_for_word() {
    let file = read(WHOLE).unwrap();
    let nothing = Rules::of(Some(&file), &BTreeSet::new());
    assert_eq!((nothing.asks.len(), nothing.waiting.len()), (0, 8));
    // closing needs nobody: also the secret that the file wants to have in the job stays out until that is approved
    assert_eq!(nothing.stand_ins, BTreeMap::from([("GPG_KEY".to_string(), vec![]), ("NOWHERE".to_string(), vec![]), ("NPM_TOKEN".to_string(), vec![])]));
    let approved: BTreeSet<String> = lines(&file).into_iter().collect();
    let all = Rules::of(Some(&file), &approved);
    assert!(all.waiting.is_empty());
    assert_eq!(all.stand_ins, BTreeMap::from([("NOWHERE".to_string(), vec![]), ("NPM_TOKEN".to_string(), vec!["registry.npmjs.org".to_string()])]));
    assert_eq!(all.from_stores(), [("NPM_TOKEN".to_string(), "team".to_string(), "CI_NPM".to_string())]);
    // another target of an approved redirect is a new question
    let other = read(&WHOLE.replace("worker.example.com", "worker.evil.example")).unwrap();
    let rules = Rules::of(Some(&other), &approved);
    assert_eq!(rules.waiting.iter().map(Ask::to_string).collect::<Vec<_>>(), ["send githubstorage.com to https://worker.evil.example/gh"]);
    // a file that is gone, or no longer speaks of the secret, does not put the secret back into the job
    let gone = Rules::of(None, &approved);
    assert_eq!(gone.stand_ins, BTreeMap::from([("GPG_KEY".to_string(), vec![]), ("NPM_TOKEN".to_string(), vec![])]));
    assert_eq!(gone.unspoken.len(), 2, "and a step that names one does not run with a stand-in");
    assert_eq!(Rules::of(None, &BTreeSet::new()), Rules::default());
}

#[test]
fn the_schema_knows_the_keys_that_the_reader_knows() {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let keys = |value: &Value| value["properties"].as_object().unwrap().keys().cloned().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    assert_eq!(keys(&schema), ["$schema", "commit_status", "hooks", "images", "native", "network", "pages", "pass_without", "secrets", "version"]);
    assert_eq!(keys(&schema["properties"]["network"]), ["allow", "default", "github", "providers", "redirects"]);
    let network = &schema["properties"]["network"]["properties"];
    assert_eq!(keys(&network["github"]["oneOf"][1]), KINDS.iter().map(|kind| (*kind).to_string()).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>());
    assert_eq!(keys(&schema["properties"]["hooks"]), HOOKS.iter().map(|key| (*key).to_string()).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>());
    assert_eq!(keys(&network["providers"]["additionalProperties"]), ["kind", "secret", "url"]);
    assert_eq!(keys(&schema["properties"]["pages"]["properties"]["deploy"]), ["as", "auth", "network", "site"]);
    assert_eq!(keys(&schema["properties"]["secrets"]), ["from", "in_job", "may_go_to"]);
}

#[test]
fn the_distance_of_two_words_is_the_number_of_letters_to_change() {
    for (one, other, far) in [("", "", 0), ("a", "", 1), ("npmjs", "npmsj", 2), ("allow", "alow", 1), ("kitten", "sitting", 3)] {
        assert_eq!((distance(one, other), distance(other, one)), (far, far), "{one} {other}");
    }
}

#[test]
fn the_image_that_says_the_most_comes_first() {
    let file = read(r#"{"version": 1, "images": {"acme/*": ["git"], "node": ["git"], "acme/ci": ["python"], "node:20": ["node"]}}"#).unwrap();
    assert_eq!(file.images.iter().map(|row| format!("{}:{}", row.names[0], row.tag)).collect::<Vec<_>>(), ["node:20", "acme/ci:", "node:", "acme/*:"]);
}

#[test]
fn the_key_of_the_pages_is_known_also_when_its_line_does_not_count() {
    let file = |how: &str| read(&format!(r#"{{"version": 1, "secrets": {{"from": {{"KEY": {{"vault": "team", "path": "KEY"}}}}}}, "pages": {{"deploy": {{"site": "a.example", "auth": {{"secret": "KEY"}}, "as": "{how}"}}}}}}"#)).unwrap();
    let approved: BTreeSet<String> = file("preview").asks.iter().map(Ask::to_string).collect();
    let counts = Rules::of(Some(&file("preview")), &approved);
    assert_eq!(counts.deploy().map(|to| (to.how, to.network.clone())), Some((How::Preview, None)));
    // a later commit asks for more, or says nothing about the pages: the value is still for azci alone
    let more = Rules::of(Some(&file("live")), &approved);
    assert!(more.deploy().is_none() && !more.waiting.is_empty() && more.keys.contains("KEY"));
    let gone = Rules::of(Some(&read(r#"{"version": 1, "secrets": {"from": {"KEY": {"vault": "team", "path": "KEY"}}}}"#).unwrap()), &approved);
    assert!(gone.deploy().is_none() && gone.keys.contains("KEY"));
    assert!(Rules::of(None, &BTreeSet::new()).keys.is_empty());
}

#[test]
fn more_of_the_machine_is_a_line_that_waits_for_a_yes() {
    let file = read(r#"{"version": 1, "native": {"cpus": 6, "memory": 7, "disk": 25, "minutes": 240}}"#).unwrap();
    let line = file.asks.iter().next().unwrap().to_string();
    assert_eq!(line, "give a native job 6 processors, 7168 MB of memory, 25600 MB of disk and 240 minutes");
    let limits = |file: &File, approved: &BTreeSet<String>| Rules::of(Some(file), approved).asks.iter().find_map(|ask| if let Ask::Native(limits) = ask { Some(*limits) } else { None });
    assert_eq!(limits(&file, &BTreeSet::new()), None);
    let got = limits(&file, &BTreeSet::from([line])).unwrap();
    assert_eq!((got.cpus, got.memory, got.disk, got.minutes, got.processes), (6, 7168, 25_600, 240, 1536));
    for wrong in [r#"{"cpus": 0}"#, r#"{"memory": "7 GB"}"#, r#"{"ram": 7}"#, r#"{"minutes": 5000}"#] {
        assert!(read(&format!(r#"{{"version": 1, "native": {wrong}}}"#)).is_err(), "{wrong}");
    }
}

#[test]
fn the_results_go_beside_the_commits_only_after_the_line_was_approved() {
    let file = read(r#"{"version": 1, "commit_status": true}"#).unwrap();
    assert!(!Rules::of(Some(&file), &BTreeSet::new()).tells_commits());
    let approved: BTreeSet<String> = lines(&file).into_iter().collect();
    assert!(Rules::of(Some(&file), &approved).tells_commits());
    // the line is gone, or says no: what was approved once does not count for it
    for quiet in [r#"{"version": 1}"#, r#"{"version": 1, "commit_status": false}"#] {
        let file = read(quiet).unwrap();
        assert!(file.asks.is_empty() && !Rules::of(Some(&file), &approved).tells_commits(), "{quiet}");
    }
    assert!(read(r#"{"version": 1, "commit_status": "yes"}"#).is_err());
}

#[test]
fn a_job_passes_without_a_step_only_after_the_line_was_approved_and_only_where_the_line_says() {
    let file = read(r#"{"version": 1, "pass_without": [{"file": "release.yml", "job": "publish", "step": "Publish to npm"}, {"step": "Sign"}]}"#).unwrap();
    assert_eq!(
        lines(&file),
        [
            "pass although the step \"Publish to npm\" of the job publish in release.yml is left out here, when it only sends something away",
            "pass although the step \"Sign\" of any job is left out here, when it only sends something away",
        ]
    );
    // whoever commits can change the file: nothing counts before the owner of this machine said yes
    let waiting = Rules::of(Some(&file), &BTreeSet::new());
    assert_eq!((waiting.waiting.len(), waiting.passes_without(".github/workflows/release.yml", "publish")), (2, Vec::new()));
    let approved: BTreeSet<String> = lines(&file).into_iter().collect();
    let rules = Rules::of(Some(&file), &approved);
    let mut both = rules.passes_without(".github/workflows/release.yml", "publish");
    both.sort();
    assert_eq!(both, ["Publish to npm", "Sign"]);
    assert_eq!(rules.passes_without("release.yml", "build"), ["Sign"]);
    assert_eq!(rules.passes_without("other.yml", "publish"), ["Sign"]);
    for bad in [r#"[{"job": "publish"}]"#, r#"[{"step": "x", "file": "../release.yml"}]"#, r#"[{"step": "x", "why": "y"}]"#, r#"{"step": "x"}"#] {
        assert!(read(&format!(r#"{{"version": 1, "pass_without": {bad}}}"#)).is_err(), "{bad}");
    }
}
