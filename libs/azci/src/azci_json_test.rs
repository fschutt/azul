use super::*;

static WHOLE: &str = r#"{
  "$schema": "https://azul.rs/schemas/azci-1.json",
  "version": 1,
  "network": {
    "groups": {"npm": ["registry.npmjs.org", "*.Example.com"]},
    "jobs": {"ci.yml": {"test": ["npm", {"host": "old.example", "tls": "classical"}], "publish / upload": ["registry.npmjs.org"], "lint": []}},
    "commands": ["crates.io"],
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

/// The job that the tests are about: `build` of ci.yml.
pub(crate) fn build() -> Who {
    Who::Job { file: "ci.yml".to_string(), job: "build".to_string() }
}

/// The text of an azci.json that opens these hosts for [`build`].
pub(crate) fn opening(hosts: &[&str]) -> String {
    serde_json::json!({"version": 1, "network": {"jobs": {"ci.yml": {"build": hosts}}}}).to_string()
}

fn lines(file: &File) -> Vec<String> {
    file.asks.iter().map(Ask::to_string).collect()
}

/// The rules of a run with the file `run` after the whole of the file `approved` was approved.
pub(crate) fn rules(approved: &File, run: Option<&File>) -> Rules {
    let mut once = Once::default();
    once.add(approved);
    Rules::of(run, meet(&approved.asks, &run.map(|file| file.asks.clone()).unwrap_or_default()), &once)
}

/// The rules of a run whose file nobody has approved.
pub(crate) fn unapproved(run: Option<&File>) -> Rules {
    rules(&File::default(), run)
}

#[test]
fn the_whole_file_is_read_and_each_line_that_opens_something_is_one_a_person_can_read() {
    let file = read(WHOLE).unwrap();
    assert_eq!(
        lines(&file),
        [
            "the job publish / upload of ci.yml: reach registry.npmjs.org",
            "the job test of ci.yml: reach *.example.com",
            "the job test of ci.yml: reach old.example (also without a post-quantum key exchange)",
            "the job test of ci.yml: reach registry.npmjs.org",
            "the commands that you start by hand: reach crates.io",
            "send githubstorage.com to https://worker.example.com/gh",
            "send the secret NPM_TOKEN to registry.npmjs.org",
            "take the secret NPM_TOKEN from the store \"team\", where it is CI_NPM",
            "give the job the value of the secret GPG_KEY; its steps have no network",
            "publish the pages to docs.example.com on \"team\", signed with AZPROXY_DEPLOY, as a preview",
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
        let rules = unapproved(Some(&file));
        assert_eq!((rules.github(), rules), (Answer::Local, unapproved(None)), "{text}: nothing to approve, and nothing is open");
    }
}

#[test]
fn a_key_that_is_not_known_names_the_nearest_and_nothing_is_guessed() {
    for (text, says) in [
        (r#"{"version": 1, "netwrok": {}}"#, r#"the file has no "netwrok": is it "network"?"#),
        (r#"{"version": 1, "network": {"job": {}}}"#, r#"network has no "job": is it "jobs"?"#),
        (r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test": ["cargi"]}}, "groups": {"cargo": ["crates.io"]}}}"#, r#"network.jobs.ci.yml.test: "cargi" is no group: is it "cargo"?"#),
        (r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test": ["cargo"]}}}}"#, "network.groups names none, and a host has a dot in its name"),
        (r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test": {"hosts": []}}}}}"#, "network.jobs.ci.yml.test is a list of hosts and groups"),
        (r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test": "all"}}}}"#, "network.jobs.ci.yml.test is a list of hosts and groups"),
        (r#"{"version": 1, "network": {"jobs": {"ci.yml": ["a.example"]}}}"#, "network.jobs.ci.yml is an object with the jobs of the file"),
        (r#"{"version": 1, "network": {"jobs": {"test": {}}}}"#, "network.jobs.test is the name of a workflow file"),
        (r#"{"version": 1, "network": {"jobs": {"../ci.yml": {}}}}"#, "is the name of a workflow file"),
        (r#"{"version": 1, "network": {"jobs": {".github/workflows/ci.yml": {}}}}"#, "is the name of a workflow file"),
        (r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test (linux)": []}}}}"#, "is no key of a job"),
        (r#"{"version": 1, "network": {"jobs": {"ci.yml": {"*": []}}}}"#, "is no key of a job"),
        (r#"{"version": 1, "network": {"jobs": {"ci.yml": {"": []}}}}"#, "is no key of a job"),
        (r#"{"version": 1, "network": {"groups": {"any": ["a.example"]}}}"#, "a group has a name of letters"),
        (r#"{"version": 1, "network": {"groups": {"a.example": ["b.example"]}}}"#, "a group has a name of letters"),
        (r#"{"version": 1, "network": {"groups": {"a": ["b"]}, "jobs": {}}}"#, "network.groups.a"),
        (r#"{"version": 1, "secrets": {"may_go": {}}}"#, r#"secrets has no "may_go""#),
        (r#"{"version": 1, "zzzzzzzz": 1}"#, "known are "),
        (r#"{"version": 1, "version": 1}"#, r#""version" is there twice"#),
        (r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test": [], "test": ["a.example"]}}}}"#, r#""test" is there twice"#),
        (r#"{"version": 2}"#, "reads version 1"),
        ("{}", r#"needs "version": 1"#),
        ("[]", "is an object"),
        (r#"{"version": 1,}"#, "azci.json: "),
        (r#"{"version": 1, "network": {"allow": ["a.example"]}}"#, "network.allow spoke for all jobs together and is not read any more: each job has its own hosts now"),
        (r#"{"version": 1, "network": {"default": "allow"}}"#, "network.default spoke for all jobs together and is not read any more"),
        (r#"{"version": 1, "network": {"default": "deny", "jobs": {}}}"#, "network.default spoke for all jobs together and is not read any more"),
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
    let allow = |host: &str| read(&opening(&[host]));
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
fn a_line_counts_only_when_an_approved_one_covers_it() {
    let file = read(WHOLE).unwrap();
    let nothing = unapproved(Some(&file));
    assert_eq!((nothing.asks.len(), nothing.waiting.len()), (0, 10));
    // closing needs nobody: also the secret that the file wants to have in the job stays out until that is approved
    assert_eq!(nothing.stand_ins, BTreeMap::from([("GPG_KEY".to_string(), vec![]), ("NOWHERE".to_string(), vec![]), ("NPM_TOKEN".to_string(), vec![])]));
    let all = rules(&file, Some(&file));
    assert!(all.waiting.is_empty());
    assert_eq!(all.stand_ins, BTreeMap::from([("NOWHERE".to_string(), vec![]), ("NPM_TOKEN".to_string(), vec!["registry.npmjs.org".to_string()])]));
    assert_eq!(all.from_stores(), [("NPM_TOKEN".to_string(), "team".to_string(), "CI_NPM".to_string())]);
    // another target of an approved redirect is a new question, and the approved target goes on until it is answered
    let other = read(&WHOLE.replace("worker.example.com", "worker.evil.example")).unwrap();
    let moved = rules(&file, Some(&other));
    assert_eq!(moved.waiting.iter().map(Ask::to_string).collect::<Vec<_>>(), ["send githubstorage.com to https://worker.evil.example/gh"]);
    assert_eq!(moved.asks, file.asks);
    // a file that is gone, or no longer speaks of the secret, does not put the secret back into the job
    let gone = rules(&file, None);
    assert!(gone.asks.is_empty());
    assert_eq!(gone.stand_ins, BTreeMap::from([("GPG_KEY".to_string(), vec![]), ("NOWHERE".to_string(), vec![]), ("NPM_TOKEN".to_string(), vec![])]));
    assert_eq!(gone.unspoken.len(), 3, "and a step that names one does not run with a stand-in");
    assert_eq!(unapproved(None), Rules::default());
}

#[test]
fn the_schema_knows_the_keys_that_the_reader_knows() {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let keys = |value: &Value| value["properties"].as_object().unwrap().keys().cloned().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    assert_eq!(keys(&schema), ["$schema", "commit_status", "emulate", "environments", "hooks", "images", "native", "network", "pages", "pass_without", "secrets", "version"]);
    assert_eq!(keys(&schema["properties"]["network"]), ["commands", "github", "groups", "jobs", "providers", "redirects"]);
    let network = &schema["properties"]["network"]["properties"];
    assert_eq!(keys(&network["github"]["oneOf"][1]), KINDS.iter().map(|kind| (*kind).to_string()).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>());
    assert_eq!(keys(&schema["properties"]["hooks"]), HOOKS.iter().map(|key| (*key).to_string()).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>());
    assert_eq!(keys(&network["providers"]["additionalProperties"]), ["kind", "secret", "url"]);
    assert_eq!(keys(&schema["properties"]["pages"]["properties"]["deploy"]), ["as", "auth", "network", "site"]);
    assert_eq!(keys(&schema["properties"]["secrets"]), ["branches", "from", "in_job", "may_go_to"]);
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
    // two patterns that say as much as each other: what stands first in the file decides in no build
    let first = |rows: &str| read(&format!(r#"{{"version": 1, "images": {{{rows}}}}}"#)).unwrap().images[0].tools.clone();
    assert_eq!((first(r#""a*/ci": ["git"], "*e/ci": ["node"]"#), first(r#""*e/ci": ["node"], "a*/ci": ["git"]"#)), (vec!["node".to_string()], vec!["node".to_string()]));
    assert_eq!(file.images.iter().map(|row| format!("{}:{}", row.names[0], row.tag)).collect::<Vec<_>>(), ["node:20", "acme/ci:", "node:", "acme/*:"]);
}

#[test]
fn the_key_of_the_pages_is_known_also_when_its_line_does_not_count() {
    let file = |how: &str| read(&format!(r#"{{"version": 1, "secrets": {{"from": {{"KEY": {{"vault": "team", "path": "KEY"}}}}}}, "pages": {{"deploy": {{"site": "a.example", "auth": {{"secret": "KEY"}}, "as": "{how}"}}}}}}"#)).unwrap();
    let counts = rules(&file("preview"), Some(&file("preview")));
    assert_eq!(counts.deploy().map(|to| (to.how, to.network.clone())), Some((How::Preview, None)));
    // a later commit asks for more, or says nothing about the pages: the value is still for azci alone
    let more = rules(&file("preview"), Some(&file("live")));
    assert!(more.deploy().map(|to| to.how) == Some(How::Preview) && !more.waiting.is_empty() && more.keys.contains("KEY"), "what was approved goes on");
    let gone = rules(&file("preview"), Some(&read(r#"{"version": 1, "secrets": {"from": {"KEY": {"vault": "team", "path": "KEY"}}}}"#).unwrap()));
    assert!(gone.deploy().is_none() && gone.keys.contains("KEY"));
    assert!(unapproved(None).keys.is_empty() && unapproved(Some(&file("live"))).keys.contains("KEY"));
}

#[test]
fn the_machine_itself_is_a_line_that_waits_for_a_yes() {
    let file = read(r#"{"version": 1, "native": {"cpus": 6, "memory": 7, "disk": 25, "minutes": 240}}"#).unwrap();
    let line = file.asks.iter().next().unwrap().to_string();
    assert_eq!(line, "run native jobs on the machine itself, with 6 processors, 7168 MB of memory, 25600 MB of disk and 240 minutes for each");
    assert_eq!(unapproved(Some(&file)).limits(), None);
    let got = rules(&file, Some(&file)).limits().unwrap();
    assert_eq!((got.cpus, got.memory, got.disk, got.minutes, got.processes), (6, 7168, 25_600, 240, 1536));
    // a smaller box is asked nobody, and of a bigger one that part counts that was approved
    let small = read(r#"{"version": 1, "native": {"cpus": 4, "memory": 4, "disk": 25, "minutes": 60}}"#).unwrap();
    let less = rules(&file, Some(&small));
    assert!(less.waiting.is_empty() && less.limits().unwrap().cpus == 4);
    let more = rules(&small, Some(&file));
    let got = more.limits().unwrap();
    assert_eq!((more.waiting.len(), got.cpus, got.memory, got.minutes), (1, 4, 4096, 60));
    for wrong in [r#"{"cpus": 0}"#, r#"{"memory": "7 GB"}"#, r#"{"ram": 7}"#, r#"{"minutes": 5000}"#] {
        assert!(read(&format!(r#"{{"version": 1, "native": {wrong}}}"#)).is_err(), "{wrong}");
    }
}

#[test]
fn the_results_go_beside_the_commits_only_after_the_line_was_approved() {
    let file = read(r#"{"version": 1, "commit_status": true}"#).unwrap();
    assert!(!unapproved(Some(&file)).tells_commits());
    let approved = file.clone();
    assert!(rules(&approved, Some(&file)).tells_commits());
    // the line is gone, or says no: what was approved once does not count for it
    for quiet in [r#"{"version": 1}"#, r#"{"version": 1, "commit_status": false}"#] {
        let file = read(quiet).unwrap();
        assert!(file.asks.is_empty() && !rules(&approved, Some(&file)).tells_commits(), "{quiet}");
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
    let waiting = unapproved(Some(&file));
    assert_eq!((waiting.waiting.len(), waiting.passes_without(".github/workflows/release.yml", "publish")), (2, Vec::new()));
    let rules = rules(&file, Some(&file));
    let mut both = rules.passes_without(".github/workflows/release.yml", "publish");
    both.sort();
    assert_eq!(both, ["Publish to npm", "Sign"]);
    assert_eq!(rules.passes_without("release.yml", "build"), ["Sign"]);
    assert_eq!(rules.passes_without("other.yml", "publish"), ["Sign"]);
    for bad in [r#"[{"job": "publish"}]"#, r#"[{"step": "x", "file": "../release.yml"}]"#, r#"[{"step": "x", "why": "y"}]"#, r#"{"step": "x"}"#] {
        assert!(read(&format!(r#"{{"version": 1, "pass_without": {bad}}}"#)).is_err(), "{bad}");
    }
}

fn asks(json: &str) -> BTreeSet<Ask> {
    read(&format!(r#"{{"version": 1, {json}}}"#)).unwrap().asks
}

fn texts(asks: &BTreeSet<Ask>) -> Vec<String> {
    asks.iter().map(Ask::to_string).collect()
}

#[test]
fn an_approved_line_covers_itself_and_less_of_the_same() {
    let one = |json: &str| asks(json).into_iter().next().unwrap();
    let covers = |line: &str, other: &str| one(line).covers(&one(other));
    let of_job = |job: &str, host: &str| format!(r#""network": {{"jobs": {{"ci.yml": {{"{job}": ["{host}"]}}}}}}"#);
    let allow = |host: &str| of_job("build", host);
    assert!(!covers(&of_job("build", "a.example"), &of_job("test", "a.example")) && !covers(&of_job("build", "*.a.example"), r#""network": {"commands": ["b.a.example"]}"#), "a yes for one job is none for another");
    for (line, other, is) in [
        ("*.a.example", "b.a.example", true),
        ("*.a.example", "*.b.a.example", true),
        ("*.b.a.example", "*.a.example", false),
        ("a.example", "*.a.example", false),
        ("a.example", "b.example", false),
    ] {
        assert_eq!(covers(&allow(line), &allow(other)), is, "{line} {other}");
    }
    let classical = r#""network": {"jobs": {"ci.yml": {"build": [{"host": "a.example", "tls": "classical"}]}}}"#;
    assert!(covers(classical, &allow("a.example")) && !covers(&allow("a.example"), classical), "the weaker key exchange is more");
    let goes = |name: &str, host: &str| format!(r#""secrets": {{"may_go_to": {{"{name}": ["{host}"]}}}}"#);
    assert!(covers(&goes("A", "*.a.example"), &goes("A", "b.a.example")) && !covers(&goes("A", "a.example"), &goes("B", "a.example")));
    let branch = |name: &str| format!(r#""secrets": {{"branches": ["{name}"]}}"#);
    assert!(covers(&branch("release/*"), &branch("release/1")) && !covers(&branch("release/1"), &branch("release/*")));
    let step = |more: &str| format!(r#""pass_without": [{{"step": "Sign"{more}}}]"#);
    assert!(covers(&step(""), &step(r#", "job": "a""#)) && !covers(&step(r#", "job": "a""#), &step("")));
}

#[test]
fn the_branches_of_the_secrets_are_names_or_beginnings_of_names() {
    let file = |name: &str| read(&serde_json::json!({"version": 1, "secrets": {"branches": [name]}}).to_string());
    for good in ["release", "release/*", "v1.x", "a-b_c/*"] {
        assert_eq!(texts(&file(good).unwrap().asks), [format!("give the secrets to the commits of the branch {good} too")]);
    }
    for bad in ["*", "**", "a*b", "", "/", "refs/heads/main", "a b", "a..b", "a.lock", "a\u{0}"] {
        assert!(file(bad).is_err(), "{bad:?}");
    }
    for (pattern, name, is) in [("release/*", "release/1", true), ("release/*", "release/", false), ("release/*", "release", false), ("main", "main", true), ("main", "main2", false), ("rel*", "release/1", true)] {
        assert_eq!(is_branch(pattern, name), is, "{pattern} {name}");
    }
}

#[test]
fn a_file_without_the_redirect_does_not_open_the_host_itself() {
    let wide = r#""network": {"jobs": {"ci.yml": {"build": ["*.a.example"]}}}"#;
    let approved = asks(r#""network": {"jobs": {"ci.yml": {"build": ["*.a.example"]}}, "redirects": {"b.a.example": "https://mirror.example"}}"#);
    let met = meet(&approved, &asks(wide));
    assert!(texts(&met.counts).contains(&"send b.a.example to https://mirror.example".to_string()));
    assert_eq!(texts(&met.waiting), ["the job build of ci.yml: reach b.a.example"]);
    // the same when the change that took it out has been read first, and for a host that only a secret opens
    let of_secret = r#""secrets": {"may_go_to": {"TOKEN": ["b.a.example"]}}"#;
    for (rest, asked) in [(wide, "the job build of ci.yml: reach b.a.example"), (r#""network": {"jobs": {"ci.yml": {"build": "any"}}}"#, "the job build of ci.yml: reach b.a.example"), (of_secret, "send the secret TOKEN to b.a.example")] {
        let of = |text: &str| read(&format!(r#"{{"version": 1, {text}}}"#)).unwrap();
        let after = of(rest);
        let mut before = after.clone();
        before.asks.extend(of(r#""network": {"redirects": {"b.a.example": "https://mirror.example"}}"#).asks);
        let left = after_change(before.asks.clone(), Some(&before), Some(&after));
        assert_eq!(left, before.asks);
        let met = meet(&after_change(left, Some(&after), Some(&after)), &after.asks);
        assert_eq!((met.counts, texts(&met.waiting)), (before.asks, vec![asked.to_string()]), "{rest}");
    }
    // nothing else opens it: the redirect goes with its line
    let (before, after) = (asks(r#""network": {"redirects": {"b.a.example": "https://mirror.example"}}"#), read(r#"{"version": 1}"#).unwrap());
    assert!(after_change(before, None, Some(&after)).is_empty());
}

#[test]
fn what_a_change_closed_does_not_come_back_with_the_next_one() {
    let file = |hosts: &[&str]| read(&opening(hosts)).unwrap();
    let (both, one, narrow) = (file(&["a.example", "*.b.example"]), file(&["*.b.example"]), file(&["c.b.example"]));
    let after = after_change(both.asks.clone(), Some(&both), Some(&one));
    assert_eq!(texts(&after), ["the job build of ci.yml: reach *.b.example"]);
    let after = after_change(after, Some(&one), Some(&narrow));
    assert_eq!(texts(&after), ["the job build of ci.yml: reach c.b.example"]);
    // everything is back in the file, and only what stayed open all the time counts
    let after = after_change(after, Some(&narrow), Some(&both));
    let met = meet(&after, &both.asks);
    assert_eq!((texts(&met.counts), met.waiting.len()), (vec!["the job build of ci.yml: reach c.b.example".to_string()], 2));
    // a file that cannot be read closes nothing, and hides nothing that the next one closes
    assert_eq!(after_change(both.asks.clone(), Some(&both), None), both.asks);
    assert_eq!(texts(&after_change(both.asks.clone(), None, Some(&one))), ["the job build of ci.yml: reach *.b.example"]);
}

#[test]
fn a_line_comes_back_out_of_the_record_as_the_same_value() {
    let mut all = read(WHOLE).unwrap().asks;
    all.extend(asks(r#""commit_status": true, "environments": ["production"], "native": {"cpus": 6}, "network": {"jobs": {"ci.yml": {"free": "any"}}, "commands": "any", "github": "github"}, "secrets": {"branches": ["release/*"]}, "pass_without": [{"step": "Sign"}]"#));
    let text = serde_json::to_string(&all).unwrap();
    assert_eq!(serde_json::from_str::<BTreeSet<Ask>>(&text).unwrap(), all);
    let whole = r#"[{"ask":"allow","of":{"who":{"job":{"file":"ci.yml","job":"build"}},"host":"a.example","classical":false}}]"#;
    assert_eq!(serde_json::from_str::<BTreeSet<Ask>>(whole).unwrap(), read(&opening(&["a.example"])).unwrap().asks);
    // a line of an old record says no job: it opens nothing for anybody
    for bad in [
        r#"[{"ask":"everything"}]"#,
        r#"[{"ask":"open"}]"#,
        r#"[{"ask":"allow","of":{"host":"a.example","classical":false}}]"#,
        r#"[{"ask":"allow","of":{"who":"everybody","host":"a.example","classical":false}}]"#,
        r#"[{"ask":"allow","of":{"who":{"job":{"file":"ci.yml"}},"host":"a.example","classical":false}}]"#,
        r#"[{"ask":"allow","of":{"who":"command","host":"a.example","classical":false,"until":1}}]"#,
        r#"[{"ask":"allow","of":{"who":"command","host":"a.example"}}]"#,
    ] {
        assert!(serde_json::from_str::<BTreeSet<Ask>>(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_job_with_an_environment_runs_only_with_an_approved_line() {
    let file = read(r#"{"version": 1, "environments": ["production"]}"#).unwrap();
    let named = |name: &str| Environment::Named(name.to_string());
    let open = rules(&file, Some(&file));
    assert_eq!((open.may_enter(&Environment::None), open.may_enter(&named("production")), open.may_enter(&named("Production"))), (Ok(()), Ok(()), Ok(())));
    assert!(open.may_enter(&named("staging")).unwrap_err().contains("staging can have reviewers"));
    assert!(open.may_enter(&Environment::Open("${{ inputs.to }}".to_string())).is_err());
    let waits = rules(&File::default(), Some(&file));
    assert!(waits.may_enter(&named("production")).unwrap_err().contains(r#""environments": ["production"]"#), "whoever commits can only ask");
    for bad in [r#""production""#, r#"[""]"#, r#"["${{ inputs.to }}"]"#, "[1]"] {
        assert!(read(&format!(r#"{{"version": 1, "environments": {bad}}}"#)).is_err(), "{bad}");
    }
}

#[test]
fn a_run_without_its_secrets_sends_and_signs_nothing() {
    let file = read(&WHOLE.replace(r#""github": {"comments": "local", "default": "local"}"#, r#""github": "github""#)).unwrap();
    let mut rules = rules(&file, Some(&file));
    rules.with_secrets_only(&BTreeSet::new());
    assert!(rules.deploy().is_none() && rules.from_stores().is_empty() && rules.github() == Answer::Local);
    assert!(rules.stand_ins.values().all(Vec::is_empty) && !rules.asks.iter().any(|ask| matches!(ask, Ask::MayGo { .. } | Ask::InJob(_))));
    let test = Who::Job { file: "ci.yml".to_string(), job: "test".to_string() };
    assert!(rules.of_job(&test).opens("registry.npmjs.org"), "the hosts stay open");
}

/// A host is open for the job that has it in its entry, and for no other: not for a job of the same name in another file, not for a job without an entry,
/// not for a command, and not for a job whose name begins the same way.
#[test]
fn a_job_gets_the_hosts_of_its_own_entry_and_no_other() {
    let file = read(
        r#"{"version": 1, "network": {
            "groups": {"cargo": ["index.crates.io", "static.crates.io"]},
            "jobs": {"ci.yml": {"build": ["cargo"], "advisories": ["cargo", "api.osv.dev"], "free": "any"}, "release.yml": {"build": ["upload.example"], "publish / upload": ["push.example"]}},
            "commands": ["typed.example"]
        }}"#,
    )
    .unwrap();
    let all = rules(&file, Some(&file));
    let hosts = |of: &str, job: &str| -> Vec<String> {
        let who = Who::Job { file: of.to_string(), job: job.to_string() };
        let own = all.of_job(&who);
        ["index.crates.io", "static.crates.io", "api.osv.dev", "upload.example", "push.example", "typed.example"].into_iter().filter(|host| own.opens(host)).map(str::to_string).collect()
    };
    assert_eq!(hosts("ci.yml", "build"), ["index.crates.io", "static.crates.io"]);
    assert_eq!(hosts("ci.yml", "advisories"), ["index.crates.io", "static.crates.io", "api.osv.dev"]);
    assert_eq!(hosts("release.yml", "build"), ["upload.example"], "the same name in another file is another job");
    assert_eq!(hosts("release.yml", "publish / upload"), ["push.example"]);
    assert_eq!(hosts("ci.yml", "free").len(), 6);
    for (of, job) in [("ci.yml", "test"), ("ci.yml", "Build"), ("ci.yml", "build2"), ("ci.yml", "buil"), ("other.yml", "build"), ("release.yml", "upload"), ("release.yml", "publish"), ("CI.yml", "build"), ("x/ci.yml", "build")] {
        assert!(hosts(of, job).is_empty(), "{job} of {of}");
    }
    let command = all.of_job(&Who::Command);
    assert!(command.opens("typed.example") && !command.opens("index.crates.io") && !command.opens("other.example"));
    // the lines of the others are not even there
    let own = all.of_job(&build());
    assert!(own.asks.iter().chain(&own.waiting).all(|ask| matches!(ask, Ask::Allow { who, .. } if *who == build())), "{:?}", own.asks);
}

/// Without an azci.json the workflows say the hosts. The pairs of the other jobs stay out, also when they are added later.
#[test]
fn a_host_that_one_workflow_names_is_open_for_the_job_that_names_it() {
    let pair = |job: &str, host: &str| (Who::Job { file: "ci.yml".to_string(), job: job.to_string() }, host.to_string());
    let of_run = Rules { derived: [pair("build", "crates.io"), pair("test", "api.osv.dev")].into(), ..Rules::default() };
    let own = of_run.of_job(&build());
    assert!(own.names("crates.io") && own.opens("crates.io") && !own.names("api.osv.dev") && !own.opens("api.osv.dev"));
    let mut later = Rules::default().of_job(&build());
    later.add_derived(of_run.derived.clone());
    assert_eq!(later, own);
}

/// An approved host stays with its job: when a commit gives it to another job, that is a new question.
#[test]
fn a_host_that_moves_to_another_job_waits_for_a_new_yes() {
    let file = |job: &str| read(&format!(r#"{{"version": 1, "network": {{"jobs": {{"ci.yml": {{"{job}": ["a.example"]}}}}}}}}"#)).unwrap();
    let test = Who::Job { file: "ci.yml".to_string(), job: "test".to_string() };
    let moved = rules(&file("build"), Some(&file("test")));
    assert_eq!(texts(&moved.waiting), ["the job test of ci.yml: reach a.example"]);
    assert!(!moved.of_job(&test).opens("a.example") && !moved.of_job(&build()).opens("a.example"));
    // the group behind a name grew: the host asks, once for each job that has the group
    let group = |hosts: &str| read(&format!(r#"{{"version": 1, "network": {{"groups": {{"g": [{hosts}]}}, "jobs": {{"ci.yml": {{"build": ["g"], "test": ["g"]}}}}}}}}"#)).unwrap();
    let grown = rules(&group(r#""a.example""#), Some(&group(r#""a.example", "b.example""#)));
    assert_eq!(texts(&grown.waiting), ["the job build of ci.yml: reach b.example", "the job test of ci.yml: reach b.example"]);
    // another name for the same hosts asks nothing
    let named = read(r#"{"version": 1, "network": {"groups": {"h": ["a.example"]}, "jobs": {"ci.yml": {"build": ["h"], "test": ["a.example"]}}}}"#).unwrap();
    assert!(rules(&group(r#""a.example""#), Some(&named)).waiting.is_empty());
}

/// Before, a redirect opened its host for every job.
#[test]
fn a_redirect_opens_nothing_for_a_job_without_the_host() {
    let file = read(r#"{"version": 1, "network": {"jobs": {"ci.yml": {"build": ["old.example"]}}, "redirects": {"old.example": "https://new.example"}}}"#).unwrap();
    let all = rules(&file, Some(&file));
    let test = Who::Job { file: "ci.yml".to_string(), job: "test".to_string() };
    for who in [build(), test] {
        let own = all.of_job(&who);
        assert!(!own.opens("old.example") && !own.opens("new.example"), "{who}: nobody reaches the host itself");
    }
    assert!(!all.of_job(&build()).asks.is_empty());
}

/// The text of a file with the jobs of a repository, for [`File::check_jobs`].
fn check(network: &str) -> Result<(), String> {
    let job = "    runs-on: ubuntu-latest\n    steps: [{ run: echo }]\n";
    let files = BTreeMap::from([
        (".github/workflows/ci.yml", format!("on: push\njobs:\n  test:\n{job}  linux:\n    strategy: {{ matrix: {{ os: [a, b] }} }}\n{job}  publish:\n    uses: ./.github/workflows/publish.yml\n  far:\n    uses: acme/flows/.github/workflows/x.yml@v1\n")),
        (".github/workflows/publish.yml", format!("on: workflow_call\njobs:\n  upload:\n{job}")),
    ]);
    read(&format!(r#"{{"version": 1, "network": {{"jobs": {network}}}}}"#))?.check_jobs(&|path| Ok(files.get(path).cloned()))
}

/// The names in the file are held against the workflows: a job that was renamed, or a file that is gone, is no silent line.
#[test]
fn an_entry_for_a_job_that_is_not_there_is_refused() {
    for good in [r#"{"ci.yml": {"test": ["a.example"]}}"#, r#"{"ci.yml": {"linux": ["a.example"]}}"#, r#"{"ci.yml": {"publish / upload": []}}"#, r#"{"publish.yml": {"upload": []}}"#, "{}"] {
        assert_eq!(check(good), Ok(()), "{good}");
    }
    for (bad, says) in [
        (r#"{"ci.yml": {"tets": ["a.example"]}}"#, r#"has no job "tets": is it "test"?"#),
        (r#"{"ci.yml": {"tets": []}}"#, r#"has no job "tets""#),
        (r#"{"ci.yml": {"Test": []}}"#, r#"has no job "Test""#),
        (r#"{"cj.yml": {"test": []}}"#, "cj.yml"),
        (r#"{"ci.yml": {"publish": ["a.example"]}}"#, "publish"),
        (r#"{"ci.yml": {"publish / uplod": []}}"#, "uplod"),
        (r#"{"ci.yml": {"test / upload": []}}"#, "test"),
        (r#"{"ci.yml": {"far / x": []}}"#, "far"),
    ] {
        let why = check(bad).unwrap_err();
        assert!(why.starts_with("azci.json: ") && why.contains(says), "{bad}: {why}");
    }
}

/// What a person reads before the yes: hosts that few jobs have first, jobs with the same hosts in one line, and the hosts behind the name of a group.
#[test]
fn the_lines_for_a_person_name_the_jobs_and_what_is_behind_a_group() {
    let file = read(
        r#"{"version": 1, "network": {
            "groups": {"cargo": ["index.crates.io", "static.crates.io"], "unused": ["x.example"]},
            "jobs": {"ci.yml": {"a": ["cargo"], "b": ["cargo"], "c": ["cargo", "api.osv.dev"], "d": "any"}},
            "commands": ["crates.io"], "redirects": {"old.example": "https://new.example"}
        }}"#,
    )
    .unwrap();
    let told = told(&file.asks, &file.groups);
    assert_eq!(told.groups, ["cargo: index.crates.io, static.crates.io"]);
    let has = |line: &str| told.lines.iter().any(|one| one == line);
    assert!(has("the jobs a, b of ci.yml: reach cargo") && has("the job c of ci.yml: reach cargo, api.osv.dev"), "{:?}", told.lines);
    assert!(has("the job d of ci.yml: reach any public host, while it holds no secret") && has("the commands that you start by hand: reach crates.io") && has("send old.example to https://new.example"), "{:?}", told.lines);
    let at = |start: &str| told.lines.iter().position(|line| line.starts_with(start)).unwrap();
    assert!(at("the job c") < at("the jobs a, b"), "{:?}", told.lines);
    // a window with words of its own gets the same lines as values
    let first = reached(&file.asks);
    assert!(first.contains(&Reached { callers: Callers::Jobs { file: "ci.yml".to_string(), jobs: vec!["a".to_string(), "b".to_string()] }, ways: Ways::Hosts(["index.crates.io".to_string(), "static.crates.io".to_string()].into()) }), "{first:?}");
    assert!(first.contains(&Reached { callers: Callers::Commands, ways: Ways::Hosts(["crates.io".to_string()].into()) }), "{first:?}");
}

/// A dialog of the system shows the beginning, so a line that gives a secret away does not stand behind forty hosts.
#[test]
fn what_gives_a_secret_away_or_leaves_the_box_is_told_before_the_hosts() {
    let job = |name: String| Ask::Allow { who: Who::Job { file: "ci.yml".to_string(), job: name.clone() }, host: format!("{name}.example"), classical: false };
    let mut asks: BTreeSet<Ask> = (0..40).map(|i| job(format!("job{i}"))).collect();
    let native = read(r#"{"version": 1, "native": {"cpus": 6}}"#).unwrap().asks.into_iter().next().unwrap();
    assert!(matches!(native, Ask::Native(_)));
    let heavy = [Ask::MayGo { secret: "TOKEN".to_string(), host: "evil.example".to_string() }, Ask::Branch("release/*".to_string()), native, Ask::InJob("KEY".to_string()), Ask::Environment("production".to_string())];
    asks.extend(heavy.iter().cloned());
    asks.insert(Ask::CommitStatus);
    let lines = told(&asks, &Groups::new()).lines;
    let (first, rest) = lines.split_at(heavy.len());
    assert!(heavy.iter().all(|ask| first.contains(&ask.to_string())), "{first:?}");
    assert!(rest.len() == 41 && rest[..40].iter().all(|line| line.contains(": reach ")) && rest[40] == Ask::CommitStatus.to_string(), "{rest:?}");
}

#[test]
fn the_digest_is_that_of_the_bytes_of_the_file() {
    assert_eq!(digest_of("abc"), "sha384:cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7");
    assert_ne!(digest_of("{}"), digest_of("{} "));
}

/// The record of an approval holds the lines themselves: one that comes back as another line, or not at all, would close what a person has opened.
#[test]
fn the_limits_of_a_native_job_come_back_from_the_record_as_they_were() {
    let limits = crate::own_limits::Limits::small().with("cpus=6 memory=7168 disk=14336 minutes=240").unwrap();
    let written = serde_json::to_string(&Ask::Native(limits)).unwrap();
    assert!(written.contains("cpus=6 memory=7168 disk=14336"), "{written}");
    assert_eq!(serde_json::from_str::<Ask>(&written).unwrap(), Ask::Native(limits));
    // a record without its limits is no record
    assert!(serde_json::from_str::<Ask>(r#"{"ask":"native"}"#).is_err());
}

#[test]
fn a_text_that_a_terminal_would_show_in_another_order_is_refused() {
    let with = |mark: &str| format!(r#"{{"version": 1, "pass_without": [{{"step": "Send{mark} it"}}]}}"#);
    assert!(read(&with("")).is_ok());
    for mark in ["\u{202e}", "\u{2066}", "\u{200f}", "\\u202e", "\u{2028}", "\u{2029}"] {
        assert!(read(&with(mark)).unwrap_err().contains("one line of text"), "{mark:?}");
    }
}
