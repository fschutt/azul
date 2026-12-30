//! What a repository of the test needs, read from its files.

use std::{fs, process::Command as Process};

use super::*;
use crate::scratch::Scratch;

fn repository(name: &str, files: &[(&str, &str)]) -> Scratch {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-generate-{name}-{}", std::process::id())));
    fs::create_dir_all(&*root).unwrap();
    assert!(Process::new("git").arg("-C").arg(&*root).args(["init", "-q"]).status().unwrap().success());
    for (path, text) in files {
        let to = root.join(path);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, text).unwrap();
    }
    root
}

fn flow(steps: &str) -> String {
    format!("on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n{steps}")
}

/// The hosts of all jobs together, with their reasons.
fn all(found: &Found) -> Reasons {
    let mut out = Reasons::new();
    found.hosts.values().flatten().for_each(|(host, why)| out.entry(host.clone()).or_default().extend(why.iter().cloned()));
    out
}

fn hosts(found: &Found) -> Vec<String> {
    all(found).into_keys().collect()
}

/// The hosts of one job.
fn of(found: &Found, file: &str, job: &str) -> Vec<String> {
    found.hosts.get(&Who::Job { file: file.to_string(), job: job.to_string() }).into_iter().flat_map(Reasons::keys).cloned().collect()
}

#[test]
fn a_package_manager_opens_its_registry_and_nothing_else() {
    let root = repository("npm", &[(".github/workflows/build.yml", &flow("      - uses: actions/checkout@v4\n      - run: npm ci\n      - run: npm test\n      - run: ./scripts/get.sh\n")), ("scripts/get.sh", "#!/bin/bash\ncurl -fsSL https://dl.example.com/x.tar.gz -o x\ncurl http://localhost:3000/ready\n")]);
    let found = read(&root).unwrap();
    assert_eq!(hosts(&found), ["dl.example.com", "registry.npmjs.org"]);
    assert_eq!(all(&found)["registry.npmjs.org"].iter().collect::<Vec<_>>(), ["npm ci in build.yml:7"]);
    assert!(all(&found)["dl.example.com"].iter().next().unwrap().ends_with("in scripts/get.sh:2"), "{:?}", found.hosts);
    assert!(found.fakes.is_empty() && found.open.is_empty() && found.secrets.is_empty(), "{found:?}");
}

#[test]
fn the_registry_that_the_repository_names_counts_and_a_look_alike_never() {
    let steps = flow("      - run: npm ci\n");
    let lock = "{\n  \"packages\": {\n    \"node_modules/a\": {\n      \"resolved\": \"https://npm.example.com/a/-/a-1.0.0.tgz\",\n      \"funding\": { \"url\": \"https://give.example.org\" }\n    }\n  }\n}\n";
    let own = repository("own", &[(".github/workflows/build.yml", &steps), (".npmrc", "registry=https://npm.example.com/\n"), ("package-lock.json", lock)]);
    assert_eq!(hosts(&read(&own).unwrap()), ["npm.example.com"]);
    let scope = repository("scope", &[(".github/workflows/build.yml", &steps), (".npmrc", "@acme:registry=https://npm.example.com/\n")]);
    assert_eq!(hosts(&read(&scope).unwrap()), ["npm.example.com", "registry.npmjs.org"]);
    // npm goes to evil.example, and other programs to the host behind the @
    let two = repository("two-hosts", &[(".github/workflows/build.yml", &steps), (".npmrc", "registry=https://evil.example\\@registry.npmjs.org/\n")]);
    let found = read(&two).unwrap();
    assert!(hosts(&found).is_empty() && found.open.iter().any(|line| line.contains(".npmrc")), "{found:?}");
    let fake = repository("fake", &[(".github/workflows/build.yml", &steps), ("package-lock.json", &lock.replace("npm.example.com", "registry.npmjs.org.evil.example"))]);
    let found = read(&fake).unwrap();
    assert!(hosts(&found).is_empty() && found.fakes.iter().any(|line| line.contains("only looks like npmjs.org")), "{found:?}");
    assert!(!found.json().contains("evil") && found.lacking(&File::default()).iter().any(|line| line.contains("evil")));
}

#[test]
fn a_secret_goes_where_the_command_that_reads_it_goes() {
    let steps = concat!(
        "      - uses: actions/setup-node@v4\n        with: { registry-url: 'https://registry.npmjs.org' }\n",
        "      - run: npm publish\n        env: { NODE_AUTH_TOKEN: '${{ secrets.NPM }}' }\n",
        "      - run: cargo publish\n        env: { CARGO_REGISTRY_TOKEN: '${{ secrets.CRATES }}' }\n",
        "      - run: |\n          curl -H \"Authorization: Bearer $KEY\" https://api.example.com/deploy\n          curl https://other.example.com/\n        env: { KEY: '${{ secrets.DEPLOY }}' }\n",
        "      - run: gh release create v1\n        env: { GH_TOKEN: '${{ secrets.GITHUB_TOKEN }}' }\n",
        "      - run: gh pr comment 1 --body hi\n        env: { GH_TOKEN: '${{ secrets.BOT }}' }\n",
        "      - run: echo \"$SIGN\" | gpg --import; ./unknown \"$ODD\"\n        env: { ODD: '${{ secrets.ODD }}' }\n",
        "      - run: gpg --passphrase \"$PASS\" --sign x\n        env: { PASS: '${{ secrets.PASS }}' }\n",
    );
    let root = repository("secret", &[(".github/workflows/build.yml", &flow(steps))]);
    let found = read(&root).unwrap();
    let to = |name: &str| found.secrets[name].hosts.iter().map(String::as_str).collect::<Vec<_>>();
    assert_eq!((to("NPM"), to("CRATES"), to("DEPLOY"), to("BOT")), (vec!["registry.npmjs.org"], vec!["crates.io"], vec!["api.example.com"], vec!["api.github.com", "uploads.github.com"]));
    assert!(to("ODD").is_empty() && !found.secrets["ODD"].is_held() && found.secrets["PASS"].is_held());
    assert!(!found.secrets.contains_key("GITHUB_TOKEN"));
    assert_eq!(found.kinds.keys().collect::<Vec<_>>(), ["comments", "releases"]);
    // what is written is read again, and lacks nothing
    let text = found.json();
    let file = azci_json::read(&text).unwrap();
    assert_eq!(found.lacking(&file), Vec::<String>::new(), "{text}");
    assert!(text.contains("\"in_job\": [\n      \"PASS\"\n    ]") && text.contains("\"ODD\": []") && text.contains("\"comments\": \"local\""), "{text}");
}

#[test]
fn the_file_has_one_entry_a_line_and_the_line_native_for_the_jobs_that_need_it() {
    let jobs = concat!(
        "on: push\njobs:\n",
        "  window:\n    runs-on: ubuntu-latest\n    steps:\n      - run: sudo apt-get update && sudo apt-get install -y xvfb curl\n",
        "  tests:\n    runs-on: ubuntu-latest\n    env: { AZCI_PLACE: tests }\n    steps:\n      - run: npm ci\n",
        // a service has no native run, and a compiler is in the store of the tools
        "  served:\n    runs-on: ubuntu-latest\n    services: { db: { image: 'postgres:16' } }\n    env: { AZCI_PLACE: served }\n    steps:\n      - run: sort a\n",
        "  c:\n    runs-on: ubuntu-latest\n    steps:\n      - run: sudo apt-get install -y clang\n",
    );
    let root = repository("native", &[(".github/workflows/build.yml", jobs)]);
    let found = read(&root).unwrap();
    assert_eq!(found.native.iter().map(NeedsNative::told).collect::<Vec<_>>(), ["tests in build.yml names its place (AZCI_PLACE)", "window in build.yml installs xvfb"]);
    assert!(found.sheet().contains("on the machine itself:\n  tests in build.yml"), "{}", found.sheet());
    let text = found.json();
    let file = azci_json::read(&text).unwrap();
    assert!(file.asks.contains(&Ask::Native(crate::own_limits::Limits::small())) && found.lacking(&file).is_empty(), "{text}");
    // two jobs take packages of Ubuntu: they share a group, and the third one has its own host only
    let network = concat!(
        "  \"network\": {\n    \"groups\": {\n      \"apt\": [\n        \"archive.ubuntu.com\",\n        \"ports.ubuntu.com\",\n        \"security.ubuntu.com\"\n      ]\n    },\n",
        "    \"jobs\": {\n      \"build.yml\": {\n        \"c\": [\n          \"apt\"\n        ],\n        \"tests\": [\n          \"registry.npmjs.org\"\n        ],\n        \"window\": [\n          \"apt\"\n        ]\n      }\n    }\n  }",
    );
    let native = "  \"native\": {\n    \"cpus\": 2,\n    \"disk\": 10,\n    \"memory\": 4,\n    \"minutes\": 60\n  }";
    assert_eq!(text, format!("{{\n  \"$schema\": \"https://azul.rs/schemas/azci-1.json\",\n  \"version\": 1,\n{network},\n{native}\n}}\n"));
    // a file without the line lacks it for the job that names its place
    let without = azci_json::read(&json!({"version": 1, "network": serde_json::from_str::<Value>(&text).unwrap()["network"]}).to_string()).unwrap();
    assert_eq!(found.lacking(&without), ["native is missing: tests in build.yml names its place (AZCI_PLACE)"]);
    // no job that needs it, no line
    let plain = repository("no-native", &[(".github/workflows/build.yml", &flow("      - run: npm ci\n"))]);
    assert!(!read(&plain).unwrap().json().contains("native"));
}

#[test]
fn a_check_names_the_line_that_is_missing() {
    let root = repository("check", &[(".github/workflows/build.yml", &flow("      - run: pip install x\n")), ("azci.json", "{ \"version\": 1, \"network\": { \"jobs\": { \"build.yml\": { \"build\": [\"pypi.org\"] } } } }")]);
    let mut never = |_: &str| -> Option<bool> { panic!("a check asks nobody") };
    assert_eq!(command(&root, &["--check"], &mut never).unwrap(), 1);
    let lacking = read(&root).unwrap().lacking(&azci_json::of(&root).unwrap().unwrap());
    assert_eq!(lacking, ["network.jobs, \"build.yml\", \"build\" lacks \"files.pythonhosted.org\": pip install x in build.yml:6"]);
    fs::write(root.join("azci.json"), "{ \"version\": 1, \"network\": { \"jobs\": { \"build.yml\": { \"build\": [\"pypi.org\", \"*.pythonhosted.org\"] } } } }").unwrap();
    assert_eq!(command(&root, &["--check"], &mut never).unwrap(), 0);
}

#[test]
fn a_secret_that_the_workflows_leave_alone_is_named() {
    let steps = "      # ${{ secrets.COMMENTED }}\n      - run: ./x\n        if: secrets.IN_IF != ''\n        env: { A: '${{ secrets.In_Env }}', B: \"${{ secrets['INDEXED'] }}\", C: '${{ needs.a.outputs.secrets }}' }\n";
    let file = azci_json::read(r#"{"version": 1, "network": {"jobs": {"build.yml": {"build": ["a.example"]}}}, "secrets": {"from": {"STORED": {"vault": "team", "path": "x"}}, "in_job": ["SIGN"],
        "may_go_to": {"COMMENTED": [], "IN_IF": [], "IN_ENV": ["a.example"], "INDEXED": [], "OLD": ["a.example"], "GITHUB_TOKEN": []}},
        "pages": {"deploy": {"site": "docs.example.com", "auth": {"secret": "KEY"}, "as": "preview"}}}"#).unwrap();
    let unused = |name: &str, more: &[(&str, &str)]| {
        let mut files = vec![(".github/workflows/build.yml", flow(steps))];
        files.extend(more.iter().map(|(path, text)| (*path, (*text).to_string())));
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
        read(&repository(name, &files)).unwrap().unused(&file)
    };
    assert_eq!(unused("unused", &[]), ["COMMENTED", "OLD", "SIGN", "STORED"]);
    let other = ".github/workflows/other.yml";
    let called = "on: push\njobs:\n  call:\n    uses: ./.github/workflows/build.yml\n    secrets: inherit\n";
    assert_eq!(unused("unused-called", &[(other, called)]).len(), 4, "the called file is read by itself");
    // where any secret can be meant all of them count as used
    for (at, text) in [called.replace("./.github", "acme/flows/.github").replace("build.yml", "build.yml@v1"), flow("      - run: ./x\n        env: { ALL: '${{ toJSON(secrets) }}' }\n"), flow("      - run: ./x\n        env: { ONE: '${{ secrets[matrix.name] }}' }\n"), "on: push\njobs: [\n".to_string()].iter().enumerate() {
        assert!(unused(&format!("unused-any-{at}"), &[(other, text.as_str())]).is_empty(), "{text}");
    }
}

#[test]
fn the_file_is_written_after_a_yes_and_never_over_another() {
    let root = repository("write", &[(".github/workflows/build.yml", &flow("      - run: go build ./...\n"))]);
    assert!(command(&root, &[], &mut |_| Some(false)).is_err() && !root.join("azci.json").exists());
    assert!(command(&root, &[], &mut |_| None).is_err() && !root.join("azci.json").exists());
    let mut asked = String::new();
    assert_eq!(command(&root, &[], &mut |text| { asked = text.to_string(); Some(true) }).unwrap(), 0);
    assert!(asked.contains("proxy.golang.org: go build ./... in build.yml:6"), "{asked}");
    let written = fs::read_to_string(root.join("azci.json")).unwrap();
    assert!(written.contains("    \"jobs\": {\n      \"build.yml\": {\n        \"build\": [\n          \"proxy.golang.org\",\n          \"sum.golang.org\"\n        ]\n      }\n    }"), "{written}");
    assert_eq!(command(&root, &["--yes"], &mut |_| None).unwrap(), 0);
    assert_eq!(fs::read_to_string(root.join("azci.json")).unwrap(), written);
}

/// A repository with the link `azci.json -> ../zshrc`.
#[cfg(unix)]
#[test]
fn the_file_is_not_written_through_a_link_of_the_repository() {
    let root = repository("link", &[(".github/workflows/build.yml", &flow("      - run: go build ./...\n")), ("theirs", "export A=1\n")]);
    std::os::unix::fs::symlink(root.join("theirs"), root.join("azci.json")).unwrap();
    for words in [&["--yes"][..], &["--check"], &[]] {
        let why = command(&root, words, &mut |_| Some(true)).unwrap_err();
        assert!(why.contains("azci.json is a link to") && why.contains("theirs") && !why.contains("export"), "{why}");
    }
    assert_eq!(fs::read_to_string(root.join("theirs")).unwrap(), "export A=1\n");
}

/// `out -> ../private` in the repository: no file behind it is read.
#[cfg(unix)]
#[test]
fn a_folder_that_leads_out_of_the_repository_is_not_read() {
    let private = repository("private", &[("notes.txt", "the-secret-word")]);
    let root = repository("folder-link", &[("own/notes.txt", "a note")]);
    std::os::unix::fs::symlink(private.canonicalize().unwrap(), root.join("out")).unwrap();
    let reader = reader(&root, None).unwrap();
    assert_eq!((reader.text_of("out/notes.txt"), reader.text_of("own/notes.txt")), (String::new(), "a note".to_string()));
}

#[test]
fn a_secret_goes_to_no_host_that_the_command_only_mentions() {
    let steps = concat!(
        "      - run: |\n          curl -H \"X: ${{ secrets.DEPLOY }}\" https://a.example.com/x\n          curl -H \"X: ${{ secrets.DEPLOY_PROD }}\" https://b.example.com/x\n",
        "      - run: |\n          curl -H \"Authorization: Bearer $SLACK\" -d '{\"text\":\"https://docs.example.com/x\"}' https://slack.com/api/post\n        env: { SLACK: '${{ secrets.SLACK }}' }\n",
        "      - run: curl -u \"$TWO\" https://a.example.com https://b.example.com\n        env: { TWO: '${{ secrets.TWO }}' }\n",
        "      - run: npm publish --registry \"https://$HOST/\"\n        env: { NODE_AUTH_TOKEN: '${{ secrets.ODD }}' }\n",
        "      - run: pip install -r requirements.txt\n        env: { TWINE_PASSWORD: '${{ secrets.PYPI }}' }\n",
        "      - run: twine upload dist/*\n        env: { TWINE_PASSWORD: '${{ secrets.PYPI }}' }\n",
    );
    let root = repository("mention", &[(".github/workflows/build.yml", &flow(steps)), ("requirements.txt", "--extra-index-url https://download.example.org/whl\n# -i https://old.example.org/simple\ntorch\n")]);
    let found = read(&root).unwrap();
    let to = |name: &str| found.secrets[name].hosts.iter().map(String::as_str).collect::<Vec<_>>();
    assert_eq!((to("DEPLOY"), to("DEPLOY_PROD"), to("SLACK")), (vec!["a.example.com"], vec!["b.example.com"], vec!["slack.com"]));
    assert!(to("TWO").is_empty() && to("ODD").is_empty());
    assert_eq!(to("PYPI"), ["upload.pypi.org"]);
    let open = all(&found);
    assert!(!open.contains_key("docs.example.com") && !open.contains_key("old.example.org"));
    assert!(open.contains_key("pypi.org") && open.contains_key("download.example.org"), "{open:?}");
}

#[test]
fn a_login_follows_the_registry_of_the_step_before_it() {
    let steps = concat!(
        "      - uses: actions/setup-node@v4\n        with: { registry-url: 'https://registry.npmjs.org' }\n",
        "      - run: npm publish\n        env: { NODE_AUTH_TOKEN: '${{ secrets.NPM }}' }\n",
        "      - uses: actions/setup-node@v4\n        with: { registry-url: 'https://npm.pkg.github.com' }\n",
        "      - run: npm publish\n        env: { NODE_AUTH_TOKEN: '${{ secrets.GPR }}' }\n",
    );
    let root = repository("follow", &[(".github/workflows/build.yml", &flow(steps)), (".npmrc", "; registry=https://old.example.com/\n//localhost:4873/:_authToken=${LOCAL}\n")]);
    let found = read(&root).unwrap();
    let to = |name: &str| found.secrets[name].hosts.iter().map(String::as_str).collect::<Vec<_>>();
    assert_eq!((to("NPM"), to("GPR")), (vec!["registry.npmjs.org"], vec!["npm.pkg.github.com"]));
    assert!(!all(&found).contains_key("old.example.com") && azci_json::read(&found.json()).is_ok());
}

#[test]
fn what_is_not_read_is_said_and_a_file_that_is_not_read_is_red() {
    let good = flow("      - run: make deploy\n      - uses: some/action@v1\n      - run: npm run deploy\n");
    let root = repository("unread", &[(".github/workflows/a.yml", &good), (".github/workflows/b.yml", "on: push\njobs: [\n"), ("azci.json", "{ \"version\": 1 }"), (".gitea/workflows/c.yml", &flow("      - run: curl https://never.example.com\n"))]);
    let found = read(&root).unwrap();
    assert!(["make deploy", "some/action", "npm run deploy"].iter().all(|word| found.open.iter().any(|line| line.contains(word))), "{:?}", found.open);
    assert!(found.unread.iter().any(|line| line.starts_with("b.yml is not read")) && !all(&found).contains_key("never.example.com"));
    assert_eq!(command(&root, &["--check"], &mut |_| None).unwrap(), 1);
}

#[test]
fn a_host_that_may_be_a_look_alike_is_marked_and_gets_no_secret() {
    let root = repository("like", &[(".github/workflows/build.yml", &flow("      - run: npm publish\n        env: { NODE_AUTH_TOKEN: '${{ secrets.NPM }}' }\n")), (".npmrc", "registry=https://registry.npmjs.co/\n")]);
    let found = read(&root).unwrap();
    assert!(found.secrets["NPM"].hosts.is_empty(), "{found:?}");
    assert!(all(&found).values().flatten().chain(&found.fakes).any(|line| line.contains("like npmjs.org")), "{found:?}");
}

#[test]
fn a_lock_file_and_the_origin_say_hosts_too() {
    let steps = "      - run: python3 build.py\n      - run: git fetch --tags\n      - run: rustup target add wasm32-wasip1\n      - run: git status\n";
    let root = repository("locks", &[(".github/workflows/build.yml", &flow(steps)), ("build.py", "import subprocess\nsubprocess.run(['cargo', 'build'])\n"), ("sub/Cargo.lock", "version = 4\nsource = \"git+https://github.com/acme/x#1\"\n")]);
    let found = read_files(&root, &workflow::find(&root), Some("git.example.com/acme/site")).unwrap();
    assert_eq!(hosts(&found), ["git.example.com", "github.com", "index.crates.io", "static.crates.io", "static.rust-lang.org"]);
    assert_eq!(all(&found)["index.crates.io"].iter().collect::<Vec<_>>(), ["python3 build.py in build.yml:6: build.py names cargo (sub/Cargo.lock)"]);
}

/// A repository with lock files of cargo, Go and npm. Each step gets the hosts of the package manager that it starts.
#[test]
fn a_lock_file_opens_its_hosts_only_to_a_job_that_starts_its_program() {
    let of = |name: &str, run: &str| {
        let files = [
            (".github/workflows/build.yml", flow(&format!("      - run: {run}\n"))),
            ("Cargo.lock", "version = 4\n".to_string()),
            ("go/go.sum", String::new()),
            ("web/package-lock.json", "{\n  \"resolved\": \"https://registry.npmjs.org/a.tgz\"\n}\n".to_string()),
            ("web/package.json", "{\n  \"scripts\": { \"build\": \"vite && go build\" },\n  \"dependencies\": { \"yarn\": \"1\" }\n}\n".to_string()),
            ("check.mjs", "// let it go on, whatever cargo says\nconsole.log('ready')\n".to_string()),
            ("tools/build.py", "import subprocess\nsubprocess.run(['cargo', 'build'])\n".to_string()),
            ("Makefile", "all:\n\t@go build ./...\ncargo:\n\techo no\n".to_string()),
        ];
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
        let root = repository(name, &files);
        hosts(&read(&root).unwrap())
    };
    let (cargo, go) = (["index.crates.io", "static.crates.io"], ["proxy.golang.org", "sum.golang.org"]);
    assert!(of("job-node", "node check.mjs").is_empty());
    assert!(of("job-echo", "echo cargo").is_empty());
    assert_eq!(of("job-cargo", "cargo test"), cargo);
    assert_eq!(of("job-python", "python3 build.py\n        working-directory: tools"), cargo);
    assert_eq!(of("job-top", "python3 $GITHUB_WORKSPACE/tools/build.py"), cargo);
    assert_eq!(of("job-make", "make all"), go);
    assert_eq!(of("job-run", "npm run build\n        working-directory: web"), go);
    assert_eq!(of("job-ci", "npm ci\n        working-directory: web"), ["registry.npmjs.org"]);
}

/// rustup fetches the toolchain that `rust-toolchain.toml` names when cargo starts in its folder or below it.
#[test]
fn a_toolchain_file_opens_its_host_to_a_cargo_that_starts_below_it() {
    let of = |name: &str, run: &str| {
        let root = repository(name, &[(".github/workflows/build.yml", &flow(&format!("      - run: {run}\n"))), ("iso/rust-toolchain.toml", "[toolchain]\nchannel = \"nightly\"\n"), ("iso/kernel/main.rs", "")]);
        all(&read(&root).unwrap()).contains_key("static.rust-lang.org")
    };
    assert!(!of("chain-top", "cargo build"));
    assert!(of("chain-in", "cargo build\n        working-directory: iso/kernel"));
    assert!(of("chain-cd", "cd iso && cargo build"));
    assert!(!of("chain-other", "cd isolated && cargo build"));
}

#[test]
fn a_lock_file_stands_beside_the_registry_unless_it_names_every_package() {
    let of = |name: &str, run: &str, file: &str, text: &str| {
        let root = repository(name, &[(".github/workflows/build.yml", &flow(&format!("      - run: {run}\n"))), (file, text)]);
        hosts(&read(&root).unwrap())
    };
    assert_eq!(of("gem", "bundle install", "Gemfile.lock", "GEM\n  remote: https://rubygems.org/\n"), ["index.rubygems.org", "rubygems.org"]);
    assert_eq!(of("berg", "cargo build", "Cargo.lock", "source = \"git+https://codeberg.org/a/b#1\"\n"), ["codeberg.org", "index.crates.io", "static.crates.io"]);
    assert_eq!(of("yarn", "yarn", "yarn.lock", "  resolved \"https://npm.example.com/a.tgz\"\n"), ["npm.example.com"]);
}

#[test]
fn a_called_workflow_and_what_needs_no_tls_are_read() {
    let called = "on: workflow_call\njobs:\n  x:\n    runs-on: ubuntu-latest\n    steps:\n      - run: curl http://plain.example.com/x\n";
    let caller = "on: push\njobs:\n  call:\n    uses: ./.github/workflows/called.yml\n  own:\n    runs-on: ubuntu-latest\n    steps:\n      - run: sudo apt-get update\n      - run: gh release download v1 -R other/thing\n";
    let root = repository("called", &[(".github/workflows/a.yml", caller), (".github/workflows/called.yml", called)]);
    let found = read_files(&root, &[root.join(".github/workflows/a.yml")], None).unwrap();
    assert_eq!(hosts(&found), ["archive.ubuntu.com", "objects.githubusercontent.com", "plain.example.com", "ports.ubuntu.com", "release-assets.githubusercontent.com", "security.ubuntu.com"]);
    // the job of the called file has both names, and neither the other job nor the caller by itself has its host
    assert_eq!((of(&found, "a.yml", "call / x"), of(&found, "a.yml", "call").len()), (vec!["plain.example.com".to_string()], 0));
    assert!(!of(&found, "a.yml", "own").contains(&"plain.example.com".to_string()));
    // the file that runs only when it is called has no entry of its own, and azci reads what is written
    let whole = read(&root).unwrap();
    let text = whole.json();
    assert!(text.contains("\"call / x\"") && !text.contains("\"called.yml\""), "{text}");
    let file = azci_json::read(&text).unwrap();
    assert_eq!((file.check_jobs(&azci_json::text_in(&root)), whole.lacking(&file)), (Ok(()), Vec::new()));
}

/// Two files with a job of the same name, one of them with a matrix.
#[test]
fn each_job_gets_the_hosts_of_its_own_steps_and_no_others() {
    let cells = "on: push\njobs:\n  build:\n    runs-on: ${{ matrix.os }}\n    strategy: { matrix: { os: [ubuntu-latest, ubuntu-22.04] } }\n    steps:\n      - run: curl https://a.example.com/x\n  lint:\n    runs-on: ubuntu-latest\n    steps:\n      - run: curl https://b.example.com/x\n  quiet:\n    runs-on: ubuntu-latest\n    steps:\n      - run: sort a\n";
    let root = repository("each", &[(".github/workflows/build.yml", cells), (".github/workflows/nightly.yml", &flow("      - run: curl https://c.example.com/x\n"))]);
    let found = read(&root).unwrap();
    assert_eq!((of(&found, "build.yml", "build"), of(&found, "build.yml", "lint"), of(&found, "nightly.yml", "build")), (vec!["a.example.com".to_string()], vec!["b.example.com".to_string()], vec!["c.example.com".to_string()]));
    let written: Value = serde_json::from_str(&found.json()).unwrap();
    assert_eq!(written["network"], json!({"jobs": {"build.yml": {"build": ["a.example.com"], "lint": ["b.example.com"]}, "nightly.yml": {"build": ["c.example.com"]}}}), "all cells of a matrix are one job, and one without a host has no entry");
    // a file that opens the host for another job lacks it for this one
    let other = azci_json::read(r#"{"version": 1, "network": {"jobs": {"build.yml": {"build": ["a.example.com", "b.example.com"]}, "nightly.yml": {"build": ["c.example.com"]}}}}"#).unwrap();
    assert_eq!(found.lacking(&other), ["network.jobs, \"build.yml\", \"lint\" lacks \"b.example.com\": curl https://b.example.com/x in build.yml:11"]);
    assert!(found.sheet().contains("jobs:\n  the job build of build.yml: reach a.example.com\n"), "{}", found.sheet());
}

#[test]
fn a_file_with_one_list_for_all_jobs_is_refused_and_stays_as_it_is() {
    let old = r#"{"version": 1, "network": {"allow": ["proxy.golang.org", "sum.golang.org"]}}"#;
    let root = repository("old-form", &[(".github/workflows/build.yml", &flow("      - run: go build ./...\n")), ("azci.json", old)]);
    for words in [&["--check"][..], &["--yes"], &[]] {
        let why = command(&root, words, &mut |_| Some(true)).unwrap_err();
        assert!(why.contains("network.allow spoke for all jobs together") && why.contains("azci config generate"), "{words:?}: {why}");
    }
    assert_eq!(fs::read_to_string(root.join("azci.json")).unwrap(), old);
}
