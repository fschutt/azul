//! `azci cache ...`: what the owner of a cache machine asks of it, and `__cache`, the end that the other
//! machines talk to over ssh.
//!
//!   azci cache --help                        the commands in the order of use, with examples; `azci cache COMMAND --help` shows one
//!
//! The table of the commands, their flags and their examples is `cache_help.rs`; the arguments of a command are checked against it
//! before the command runs. Each command has one effect: `store` is the only one that sends entries to cache.azlin.io, and
//! `init-schema`, `init-hits-db`, `set-capacity`, `set-pool-list`, `evict` and `remove-entries` (all in `cache_store.rs`) never do.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::{
    cache::{self, Copied, LocalStore, Place, RemoteStore, Rule, SshTransport},
    cache_goprog, cache_helper, cache_help, cache_http, cache_meta, cache_pull, cache_seed, cache_signer, cache_step, cache_store,
    cache_trust::{self, Trust},
    job::Store,
    node::Node,
    rustc_cache::{self, Config},
    say,
    shell::{self, Shell},
    workflow::{self, Os, Step, What, Workflow},
};

/// Crates `cache stats` lists without `--crates N`.
const CRATES_SHOWN: usize = 12;

/// A request is never read past this many bytes.
const MOST_REQUEST_BYTES: u64 = cache::MOST_BLOB_BYTES + (2 << 20);

/// A way of saving a folder: which commands fill it and what its key is made of.
struct Profile {
    name: &'static str,
    /// The programs that fill it, by name without a path.
    programs: &'static [&'static str],
    /// The first word after the program; `""` stands for none. Empty: any.
    subs: &'static [&'static str],
    dirs: &'static [&'static str],
    /// The files whose content is the key. A `*` stands for any text.
    keys: &'static [&'static str],
}

static PROFILES: [Profile; 21] = [
    Profile { name: "npm", programs: &["npm"], subs: &["ci", "install", "i", "add"], dirs: &["~/.npm"], keys: &["package-lock.json", "npm-shrinkwrap.json"] },
    Profile { name: "yarn", programs: &["yarn"], subs: &["", "install", "add"], dirs: &["~/.cache/yarn", ".yarn/cache"], keys: &["yarn.lock"] },
    Profile { name: "pnpm", programs: &["pnpm"], subs: &["install", "i", "add", "fetch"], dirs: &["~/.local/share/pnpm/store"], keys: &["pnpm-lock.yaml"] },
    Profile { name: "bun", programs: &["bun"], subs: &["install", "i", "add"], dirs: &["~/.bun/install/cache"], keys: &["bun.lock", "bun.lockb"] },
    Profile { name: "pip", programs: &["pip", "pip3"], subs: &["install", "download", "wheel"], dirs: &["~/.cache/pip"], keys: &["requirements*.txt", "pyproject.toml", "setup.py"] },
    Profile { name: "uv", programs: &["uv"], subs: &["sync", "pip", "add", "run"], dirs: &["~/.cache/uv"], keys: &["uv.lock"] },
    Profile { name: "poetry", programs: &["poetry"], subs: &["install", "add"], dirs: &["~/.cache/pypoetry"], keys: &["poetry.lock"] },
    // git: a folder of cargo, which holds clones
    Profile { name: "cargo", programs: &["cargo"], subs: &["build", "b", "test", "t", "check", "c", "clippy", "doc", "fetch", "install", "run", "r", "bench", "fuzz", "miri"], dirs: &["~/.cargo/registry", "~/.cargo/git"], keys: &["Cargo.lock"] },
    Profile { name: "rustup", programs: &["rustup"], subs: &["toolchain", "target", "component", "update", "install"], dirs: &["~/.rustup/toolchains"], keys: &["rust-toolchain.toml", "rust-toolchain"] },
    Profile { name: "go", programs: &["go"], subs: &["build", "test", "mod", "get", "install", "run", "vet"], dirs: &["~/go/pkg/mod", "~/.cache/go-build"], keys: &["go.sum"] },
    Profile { name: "gradle", programs: &["gradle", "gradlew"], subs: &[], dirs: &["~/.gradle/caches", "~/.gradle/wrapper"], keys: &["gradle/wrapper/gradle-wrapper.properties", "*.gradle", "*.gradle.kts", "gradle.lockfile"] },
    Profile { name: "maven", programs: &["mvn", "mvnw"], subs: &[], dirs: &["~/.m2/repository"], keys: &["pom.xml"] },
    Profile { name: "bundler", programs: &["bundle"], subs: &["install", "", "update"], dirs: &["vendor/bundle", "~/.bundle"], keys: &["Gemfile.lock"] },
    Profile { name: "cabal", programs: &["cabal"], subs: &["build", "update", "install", "test", "v2-build"], dirs: &["~/.cabal/packages", "~/.cabal/store", "dist-newstyle"], keys: &["cabal.project.freeze", "cabal.project", "*.cabal"] },
    Profile { name: "stack", programs: &["stack"], subs: &["build", "setup", "test", "install"], dirs: &["~/.stack", ".stack-work"], keys: &["stack.yaml.lock", "stack.yaml"] },
    Profile { name: "opam", programs: &["opam", "dune"], subs: &["install", "init", "switch", "build", "pin"], dirs: &["~/.opam", "_build"], keys: &["*.opam", "dune-project"] },
    Profile { name: "cocoapods", programs: &["pod"], subs: &["install", "update"], dirs: &["Pods", "~/.cocoapods"], keys: &["Podfile.lock"] },
    Profile { name: "swiftpm", programs: &["swift"], subs: &["build", "test", "package"], dirs: &[".build", "~/.swiftpm"], keys: &["Package.resolved"] },
    Profile { name: "nuget", programs: &["dotnet", "nuget"], subs: &["restore", "build", "test", "publish", "add"], dirs: &["~/.nuget/packages"], keys: &["packages.lock.json", "*.csproj", "Directory.Packages.props"] },
    Profile { name: "composer", programs: &["composer"], subs: &["install", "update", "require"], dirs: &["~/.composer/cache"], keys: &["composer.lock"] },
    Profile { name: "homebrew", programs: &["brew"], subs: &["install", "bundle", "upgrade"], dirs: &["~/Library/Caches/Homebrew"], keys: &["Brewfile.lock.json", "Brewfile"] },
];

/// Actions that keep a folder themselves: the name of the action, and the profile it covers (`cache:`
/// of the setup actions is read from the step).
static COVERING_ACTIONS: [(&str, &str); 4] = [
    ("swatinem/rust-cache", "cargo"),
    ("mozilla-actions/sccache-action", "cargo"),
    ("hendrikmuhs/ccache-action", "cargo"),
    ("gradle/actions/setup-gradle", "gradle"),
];

/// What `cache suggest` found for one profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub profile: &'static str,
    pub dirs: Vec<String>,
    pub keys: Vec<String>,
    /// Of the key files, those that exist at the top of the checkout. Empty if there is no checkout.
    pub found_keys: Vec<String>,
    pub checkout: bool,
    pub jobs: Vec<String>,
    /// Jobs of `jobs` that the workflow already caches (an action, or `cache:` of a setup action).
    pub covered: Vec<String>,
    pub steps: usize,
    pub example: String,
}

impl Suggestion {
    pub fn text(&self) -> String {
        let mut out = format!(
            "{}: {} jobs, {} steps. Folders: {}. The key is the content of {}",
            self.profile,
            self.jobs.len(),
            self.steps,
            self.dirs.join(", "),
            self.keys.join(" or "),
        );
        if self.checkout {
            if self.found_keys.is_empty() {
                out.push_str(" (none of them is at the top of the checkout: the key is the command line alone)");
            } else {
                out.push_str(&format!(" (found: {})", self.found_keys.join(", ")));
            }
        }
        out.push('.');
        if !self.covered.is_empty() {
            out.push_str(&format!(" The workflow already caches it in {} of them.", self.covered.len()));
        }
        out.push_str(&format!("\n  for example: {}\n  jobs: {}", self.example, self.jobs.join(", ")));
        out
    }

    pub fn json(&self) -> Value {
        json!({
            "profile": self.profile, "dirs": self.dirs, "keys": self.keys, "found_keys": self.found_keys,
            "jobs": self.jobs, "covered": self.covered, "steps": self.steps, "example": self.example,
        })
    }
}

fn program_name(program: &str) -> String {
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let lower = base.to_ascii_lowercase();
    for suffix in [".exe", ".cmd", ".bat", ".sh"] {
        if let Some(name) = lower.strip_suffix(suffix) {
            return name.to_string();
        }
    }
    lower
}

fn first_word(args: &[String]) -> Option<&str> {
    args.iter().map(String::as_str).find(|a| !a.starts_with('-') && !a.starts_with('+'))
}

/// The profile a command fills, and the command as it was written.
fn profile_of(command: &shell::Command) -> Option<&'static Profile> {
    let mut program = program_name(&command.program);
    let mut args: &[String] = &command.args;
    // `python -m pip install`
    if matches!(program.as_str(), "python" | "python3" | "py") {
        let at = args.iter().position(|a| a == "-m")?;
        let module = args.get(at + 1)?;
        program = module.to_ascii_lowercase();
        args = &args[at + 2..];
    }
    let sub = first_word(args);
    PROFILES.iter().find(|profile| {
        profile.programs.contains(&program.as_str())
            && (profile.subs.is_empty() || profile.subs.contains(&sub.unwrap_or("")))
    })
}

fn steps_of<'a>(workflow: &'a Workflow, steps: &'a [Step], depth: usize, out: &mut Vec<&'a Step>) {
    for step in steps {
        out.push(step);
        if let What::Uses { action, .. } = &step.what {
            if depth < 4 {
                if let Some(local) = workflow.action(action) {
                    steps_of(workflow, &local.steps, depth + 1, out);
                }
            }
        }
    }
}

fn plain_path(path: &str) -> String {
    let path = path.trim().trim_start_matches("./");
    let path = path.strip_prefix("~/").or_else(|| path.strip_prefix("$HOME/")).unwrap_or(path);
    path.trim_end_matches('/').to_string()
}

/// The profiles a step keeps in a cache itself.
fn covered_by(step: &Step) -> Vec<String> {
    let What::Uses { action, with, .. } = &step.what else { return Vec::new() };
    let name = action.to_ascii_lowercase();
    let mut covered = Vec::new();
    for (covering, profile) in COVERING_ACTIONS.iter() {
        if name.starts_with(covering) {
            covered.push((*profile).to_string());
        }
    }
    if name.starts_with("actions/cache") {
        for line in with.get("path").map(String::as_str).unwrap_or("").lines() {
            let wanted = plain_path(line);
            for profile in PROFILES.iter() {
                if profile.dirs.iter().any(|d| plain_path(d) == wanted || wanted.starts_with(&plain_path(d))) {
                    covered.push(profile.name.to_string());
                }
            }
        }
    }
    // `cache: npm` of setup-node, `cache: pip` of setup-python, `cache: gradle` of setup-java;
    // setup-go keeps its folders unless told not to
    if name.starts_with("actions/setup-") || name.starts_with("ruby/setup-ruby") {
        if let Some(kind) = with.get("cache") {
            if kind != "false" {
                covered.push(kind.to_string());
                if kind == "true" && name.contains("setup-go") {
                    covered.push("go".to_string());
                }
            }
        } else if name.contains("setup-go") && with.get("cache").is_none() {
            covered.push("go".to_string());
        }
        if with.get("bundler-cache").is_some_and(|v| v == "true") {
            covered.push("bundler".to_string());
        }
    }
    covered
}

fn exists_like(root: &Path, pattern: &str) -> bool {
    match pattern.split_once('*') {
        None => root.join(pattern).exists(),
        Some((head, tail)) => fs::read_dir(root)
            .map(|dir| {
                dir.flatten().any(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    name.len() >= head.len() + tail.len() && name.starts_with(head) && name.ends_with(tail)
                })
            })
            .unwrap_or(false),
    }
}

/// The folders of a workflow worth a cache, by profile. Each job is read once: the first cell of a
/// matrix stands for the job.
pub fn suggest(workflow: &Workflow, root: Option<&Path>) -> Vec<Suggestion> {
    let mut found: BTreeMap<&'static str, Suggestion> = BTreeMap::new();
    for job in workflow.defined() {
        let mut steps = Vec::new();
        steps_of(workflow, &job.steps, 0, &mut steps);
        let covered: Vec<String> = steps.iter().flat_map(|s| covered_by(s)).collect();
        let windows = job.platform.os == Os::Windows;
        for step in steps {
            let What::Run { script, shell } = &step.what else { continue };
            let kind = Shell::of(shell.as_deref(), windows);
            for command in shell::commands(script, kind) {
                let Some(profile) = profile_of(&command) else { continue };
                let entry = found.entry(profile.name).or_insert_with(|| Suggestion {
                    profile: profile.name,
                    dirs: profile.dirs.iter().map(|d| (*d).to_string()).collect(),
                    keys: profile.keys.iter().map(|k| (*k).to_string()).collect(),
                    found_keys: root
                        .map(|r| profile.keys.iter().filter(|k| exists_like(r, k)).map(|k| (*k).to_string()).collect())
                        .unwrap_or_default(),
                    checkout: root.is_some(),
                    jobs: Vec::new(),
                    covered: Vec::new(),
                    steps: 0,
                    example: command.text().chars().take(120).collect(),
                });
                entry.steps += 1;
                if !entry.jobs.contains(&job.key) {
                    entry.jobs.push(job.key.clone());
                    if covered.iter().any(|c| c == profile.name) {
                        entry.covered.push(job.key.clone());
                    }
                }
            }
        }
    }
    let mut list: Vec<Suggestion> = found.into_values().collect();
    list.sort_by(|a, b| b.jobs.len().cmp(&a.jobs.len()).then(a.profile.cmp(b.profile)));
    list
}

fn option_value(args: &[String], name: &str) -> Result<Option<String>, String> {
    match args.iter().position(|a| a == name) {
        None => Ok(None),
        Some(at) => args.get(at + 1).cloned().map(Some).ok_or_else(|| format!("{name} needs a value")),
    }
}

fn config_of(args: &[String]) -> Result<Config, String> {
    let mut config = Config::from_env()?;
    if let Some(dir) = option_value(args, "--dir")? {
        config.dir = PathBuf::from(dir);
        config.limit_bytes = cache::default_limit(&config.dir);
        if std::env::var("AZCI_CACHE_LOG").is_err() {
            config.log = config.dir.join("events.log");
        }
    }
    Ok(config)
}

fn stats(args: &[String]) -> Result<u8, String> {
    let config = config_of(args)?;
    let local = LocalStore::open(&config.dir, config.limit_bytes)?;
    let usage = local.usage();
    let log = fs::read_to_string(&config.log).unwrap_or_default();
    let tally = rustc_cache::tally(&log);
    let looked = tally.hits + tally.misses;
    let rate = if looked == 0 { 0.0 } else { tally.hits as f64 * 100.0 / looked as f64 };
    let rows = config.meta_log().read(crate::clock::now_s());
    let crates = cache_meta::aggregate(&rows, &local.read_entries());
    let shown = match option_value(args, "--crates")? {
        Some(n) => n.parse::<usize>().map_err(|_| format!("--crates {n:?} is no number"))?.min(cache_meta::MOST_CRATES),
        None => CRATES_SHOWN,
    };
    if args.iter().any(|a| a == "--json") {
        let skips: Value = tally.skip_reasons.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>().into();
        crate::say_json(&json!({
            "dir": config.dir.display().to_string(),
            "release_key": cache_trust::release_key_line(),
            "pool_list": pool_line(&config),
            "shared_cache": remote_line(&config),
            "shared_cache_requests": cache_http::requests_line(&config.dir),
            "refused_uploads": cache_store::refused_lines(&config.dir),
            "last_store": cache_store::last_store_line(&config.dir),
            "entries": usage.entries, "blobs": usage.blobs, "bytes": usage.bytes, "bad": usage.bad,
            "limit_bytes": local.limit_bytes(),
            "hits": tally.hits, "misses": tally.misses, "skips": tally.skips, "errors": tally.errors, "slow_fetches": tally.slow_fetches,
            "hit_rate_percent": rate,
            "saved_ms": tally.saved_ms.to_string(), "compile_ms": tally.compile_ms.to_string(),
            "verified_ok": tally.verified_ok, "verified_bad": tally.verified_bad, "bad_keys": tally.bad_keys,
            "skip_reasons": skips,
            "crates": cache_meta::crates_json(&crates),
        }));
        return Ok(0);
    }
    say(&format!("cache folder {}", config.dir.display()));
    say(&cache_trust::release_key_line());
    say(&pool_line(&config));
    say(&remote_line(&config));
    if let Some(line) = cache_http::requests_line(&config.dir) {
        say(&line);
    }
    let refused = cache_store::refused_lines(&config.dir);
    if !refused.is_empty() {
        say(&format!("uploads refused by the last cache store ({}):", refused.len()));
        for line in refused.iter().take(CRATES_SHOWN) {
            say(&format!("  {line}"));
        }
    }
    if let Some(line) = cache_store::last_store_line(&config.dir) {
        say(&line);
    }
    say(&format!(
        "{} entries, {} files, {} plain used of {} ({} bad entries; this folder keeps files as they are, the shared cache stores them zstd per part)",
        usage.entries,
        usage.blobs,
        crate::textfmt::size(usage.bytes),
        crate::textfmt::size(local.limit_bytes()),
        usage.bad
    ));
    say(&format!(
        "compiles looked up: {} hits, {} misses ({rate:.1} percent hits), {} passed through, {} errors",
        tally.hits, tally.misses, tally.skips, tally.errors
    ));
    if tally.slow_fetches > 0 {
        say(&format!(
            "{} entries of the shared cache skipped, slower to fetch than to compile",
            tally.slow_fetches
        ));
    }
    say(&format!(
        "time: misses compiled for {:.1} s; hits saved {:.1} s (compile time of the entry minus the time the hit took)",
        tally.compile_ms as f64 / 1000.0,
        tally.saved_ms as f64 / 1000.0
    ));
    say(&format!(
        "checked by compiling again: {} equal, {} different; {} entries marked bad",
        tally.verified_ok, tally.verified_bad, tally.bad_keys
    ));
    for (reason, count) in tally.skip_reasons.iter().take(8) {
        say(&format!("  passed through {count}x: {reason}"));
    }
    if crates.is_empty() {
        say("crates: no sample yet");
    } else {
        say(&format!("crates (measured compile times, slowest first; {} of {} shown):", shown.min(crates.len()), crates.len()));
        for line in cache_meta::crate_lines(&crates, shown) {
            say(&line);
        }
    }
    Ok(if tally.verified_bad > 0 { 3 } else { 0 })
}

/// `azci cache summary [--since 2h]`: the one line a build ends with, from the rows of the time asked for (an hour by default).
fn summary(args: &[String]) -> Result<u8, String> {
    let config = config_of(args)?;
    let ago_s = match option_value(args, "--since")? {
        Some(text) => crate::logs::parse_since(&text)? / 1000,
        None => 3600,
    };
    let now = crate::clock::now_s();
    let found = cache_meta::summarize(&config.meta_log().read(now), now.saturating_sub(ago_s));
    match cache_meta::summary_line(&found) {
        Some(line) => say(&line),
        None => say(&format!("AzCI compile cache: no compile or hit in the last {ago_s} s")),
    }
    Ok(0)
}

/// The pool list this machine reads: its epoch and signers, or why there is none.
fn pool_line(config: &Config) -> String {
    let get = |name: &str| config.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let trust = Trust::from_get(&get, &config.dir);
    match trust.pool() {
        Ok(pool) => format!(
            "pool list: epoch {} (issued at {}{}), {} signers, {} of them must agree: {}",
            pool.epoch,
            pool.issued_s,
            pool.age_note(crate::clock::now_s()).map_or_else(String::new, |note| format!(", {note}")),
            pool.ids().len(),
            trust.quorum_for(&pool),
            pool.ids().join(" ")
        ),
        Err(why) => format!("pool list: {why}"),
    }
}

/// `azci cache pool-key [--create]`: the id and the public keys of the key this machine signs entries with, for the person who
/// writes the pool list. The secret is never printed. `--create` makes the key file when there is none (a file of its own,
/// apart from the `node.key` of the mesh); no other command makes it.
fn pool_key(args: &[String]) -> Result<u8, String> {
    let path = cache_trust::sign_key_path(&|name| std::env::var(name).ok()).ok_or("no folder for the key: set AZCI_HOME")?;
    if args.iter().any(|a| a == "--serve") {
        let at = args.iter().position(|a| a == "--socket").and_then(|i| args.get(i + 1)).ok_or("--serve needs --socket PATH")?;
        let signing = cache_trust::load_signing(&path)?.ok_or_else(|| format!("no key at {}: azci cache pool-key --create makes one", path.display()))?;
        say(&format!("signer {} on {at}", signing.key_id()));
        let askers = if args.iter().any(|a| a == "--group") { cache_signer::Askers::Group } else { cache_signer::Askers::SameUser };
        cache_signer::serve(Path::new(at), &signing, askers)?;
        return Ok(0);
    }
    let signing = match cache_trust::load_signing(&path)? {
        Some(signing) => signing,
        None if args.iter().any(|a| a == "--create") => cache_trust::create_sign_key(&path)?,
        None => return Err(format!("no key at {}: azci cache pool-key --create makes one", path.display())),
    };
    let public = signing.public_hex();
    if args.iter().any(|a| a == "--public") {
        say(&public);
        return Ok(0);
    }
    say(&format!("signing key {}: suite {}, key {}", path.display(), cache_trust::SUITE.0, signing.key_id()));
    say(&format!("public keys ({} hex digits), for the pool list:", public.len()));
    say(&public);
    Ok(0)
}

/// The public keys in a file: the hex line `azci cache pool-key --public` prints, and no other line.
fn public_keys_of(path: &str) -> Result<azul_crypto::sig::VerifyKeys, String> {
    let meta = fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    if meta.len() > 32 << 10 {
        return Err(format!("{path}: {} bytes, a file of public keys is smaller", meta.len()));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    cache_trust::release_key_from(Some(text.trim())).map_err(|why| format!("{path}: {}", why.replace("the release key of this build", "the key")))
}

/// `azci cache pool-list text|verify`: the text of a pool list for the person who signs it with the release key, and the check of
/// the signed pair. No secret is read or written; the release key signs outside of this program (`tools/release_sign.sh FILE`).
fn pool_list(args: &[String]) -> Result<u8, String> {
    match args.split_first() {
        Some((word, rest)) if word == "text" => {
            let mut serial = None;
            let mut issued = crate::clock::now_s();
            let mut files: Vec<(String, Option<String>)> = Vec::new();
            let mut host: Option<String> = None;
            let mut lane_required = false;
            let mut quorum = None;
            let mut at = 0;
            while at < rest.len() {
                match rest[at].as_str() {
                    "--host" => {
                        at += 1;
                        host = Some(rest.get(at).cloned().ok_or("--host needs a name")?);
                    }
                    "--lane-required" => lane_required = true,
                    "--quorum" => {
                        at += 1;
                        quorum = Some(rest.get(at).and_then(|v| v.parse::<usize>().ok()).ok_or("--quorum needs a number")?);
                    }
                    "--serial" => {
                        at += 1;
                        serial = Some(rest.get(at).and_then(|v| v.parse::<u64>().ok()).ok_or("--serial needs a number")?);
                    }
                    "--issued" => {
                        at += 1;
                        issued = rest.get(at).and_then(|v| v.parse::<u64>().ok()).ok_or("--issued needs a number of seconds")?;
                    }
                    file => files.push((file.to_string(), host.take())),
                }
                at += 1;
            }
            let serial = serial.ok_or("--serial N is needed: the number of this list (a higher one replaces a lower)")?;
            let keys: Vec<_> = files.iter().map(|(f, host)| public_keys_of(f).map(|k| (k, host.clone()))).collect::<Result<_, _>>()?;
            let text = cache_trust::pool_list_text_full(serial, issued, &keys, lane_required, quorum)?;
            io::stdout().write_all(text.as_bytes()).map_err(|e| format!("stdout: {e}"))?;
            Ok(0)
        }
        Some((word, rest)) if word == "verify" && rest.len() == 2 => {
            let release = cache_trust::release_key()?;
            let text = fs::read(&rest[0]).map_err(|e| format!("{}: {e}", rest[0]))?;
            let signature = fs::read(&rest[1]).map_err(|e| format!("{}: {e}", rest[1]))?;
            let pool = cache_trust::verify_pool_list(&text, &signature, &release, 0)?;
            say(&format!(
                "pool list verified: serial {}, issued {}, {} signers ({}), hosts {}, {}, signed by the release key {}",
                pool.epoch,
                pool.issued_s,
                pool.ids().len(),
                pool.ids().join(" "),
                Some(pool.host_names().join(" ")).filter(|names| !names.is_empty()).unwrap_or_else(|| "not named".to_string()),
                pool.quorum.map_or_else(|| format!("no quorum line ({} must agree)", if pool.groups() >= 2 { 2 } else { 1 }), |n| format!("quorum {n}")),
                release.bundle_id().to_hex()
            ));
            Ok(0)
        }
        _ => Err(cache_help::usage_lines(cache_help::find("pool-list").expect("the row of pool-list"))),
    }
}

/// The line of `azci cache stats` for the shared cache: where it is, how long a request may take, and whether it is marked down.
fn remote_line(config: &Config) -> String {
    let get = |name: &str| config.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let Some(remote) = cache_http::remote_from(&get, cache_trust::release_key().is_ok()) else {
        return "shared cache: off (AZCI_CACHE_REMOTE names its address)".to_string();
    };
    let down = fs::read_to_string(config.dir.join("remote-down")).ok().and_then(|t| t.trim().parse::<u64>().ok()).filter(|until| *until > crate::clock::now_s());
    let state = match down {
        Some(until) => format!("marked not reachable for {} more seconds", until - crate::clock::now_s()),
        None => "no failure in the last minute".to_string(),
    };
    format!("shared cache: {}, a request waits at most {} s (the first request of a process {} s), {state}; the host counts the hits of each entry (azci cache evict reads them)", remote.url, remote.seconds, remote.seconds * cache_http::FIRST_WAIT_FACTOR)
}

/// `azci cache helper`: serves the builds of this cache folder until it has been idle for the time given.
fn helper_command(args: &[String]) -> Result<u8, String> {
    let config = config_of(args)?;
    let idle = match option_value(args, "--idle-s")? {
        Some(text) => Some(text.parse::<u64>().map_err(|_| format!("--idle-s {text:?} is no number of seconds"))?),
        None => None,
    };
    let get = |name: &str| config.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    cache_helper::run(&get, &config.dir, idle, cache_trust::release_key().is_ok())
}

fn pull_command(args: &[String]) -> Result<u8, String> {
    let config = config_of(args)?;
    cache_pull::command(&config.dir, config.limit_bytes, &config.env, args)
}

fn step_command(store: &Store, args: &[String]) -> Result<u8, String> {
    let config = config_of(args)?;
    cache_step::command(&crate::file_worker::Worker::of(store), &config.dir, &config.env, args)
}

/// A line that a person pastes into a shell, or gives to `eval`: it sets the variable, whatever the value holds.
fn export_line(name: &str, value: &str) -> String {
    let is_plain = !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || "_./:=+,@%-".contains(c));
    let word = if is_plain { value.to_string() } else { crate::shell::quote(value) };
    format!("export {name}={word}")
}

fn env_lines(args: &[String]) -> Result<u8, String> {
    let config = config_of(args)?;
    // the helper of the folder is started before the build, so that the first crates find it
    let get = |name: &str| config.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    if let Some(remote) = cache_http::remote_from(&get, cache_trust::release_key().is_ok()) {
        let _ = cache_helper::sender_for(&get, &config.dir, &remote);
    }
    let exe = std::env::current_exe().map_err(|e| format!("no path of AzCI: {e}"))?;
    say(&export_line("RUSTC_WRAPPER", &exe.display().to_string()));
    say(&export_line("AZCI_CACHE_DIR", &config.dir.display().to_string()));
    if let Some(peers) = option_value(args, "--peers")? {
        say(&export_line("AZCI_CACHE_PEERS", &peers));
    }
    say("# CARGO_INCREMENTAL=0 is the usual setting for a cache: only full compiles are cached");
    say("# The crate you build is compiled directly; its dependencies come from the cache, and so does its test binary in a step of azci that runs cargo test.");
    Ok(0)
}

fn sync(store: &Store, args: &[String]) -> Result<u8, String> {
    let name = args.first().filter(|a| !a.starts_with('-')).ok_or("cache sync: which node?")?;
    let config = config_of(args)?;
    let local = LocalStore::open(&config.dir, config.limit_bytes)?;
    let control = config.dir.join("ssh");
    fs::create_dir_all(&control).map_err(|e| format!("{}: {e}", control.display()))?;
    let node = Node::load(store, name)?;
    let remote = RemoteStore::new(Box::new(SshTransport { node, control }));
    let trust = trust_of(&config);
    let (push, pull) = (args.iter().any(|a| a == "--push"), args.iter().any(|a| a == "--pull"));
    let (push, pull) = if push || pull { (push, pull) } else { (true, true) };
    let mut refused = 0;
    if pull {
        if trust.rule_for(Place::Machine) == Rule::Files {
            say(&format!("the entries of {name} count without a signature here: ci.toml says [cache] peer_trust = \"owner\""));
        }
        let keys = remote.keys()?;
        let copied = cache::pull_missing(&remote, &keys, &local, &trust, &config.scope)?;
        say(&format!("pulled {} of {} entries from {name}", copied.moved, keys.len()));
        refused += say_refused(&copied);
    }
    if push {
        let keys = local.keys();
        let copied = cache::push_missing(&local, &keys, &remote, &config.scope)?;
        say(&format!("pushed {} of {} entries to {name}", copied.moved, keys.len()));
        refused += say_refused(&copied);
    }
    Ok(u8::from(refused > 0))
}

/// One line for each entry that did not pass the check, with the crate's key and the reason. Returns how many there are.
fn say_refused(copied: &Copied) -> usize {
    for (key, why) in &copied.refused {
        say(&format!("  {key}: {why}"));
    }
    copied.refused.len()
}

/// The rules of this machine for the entries of others.
fn trust_of(config: &Config) -> Trust {
    let get = |name: &str| config.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    Trust::from_get(&get, &config.dir)
}

fn suggest_command(args: &[String]) -> Result<u8, String> {
    let json_out = args.iter().any(|a| a == "--json");
    let called = args.iter().any(|a| a == "--called");
    let mut files: Vec<PathBuf> = args.iter().filter(|a| !a.starts_with("--")).map(PathBuf::from).collect();
    if files.is_empty() {
        let root = crate::check::repo_root().ok_or("no .github/workflows here; name a workflow file")?;
        files = workflow::find(&root);
    }
    if files.is_empty() {
        return Err("no workflow files".to_string());
    }
    let mut documents = Vec::new();
    for file in &files {
        let options = workflow::options_near(file);
        let mut flow = workflow::read_file(file, &options)?;
        if called {
            flow.include_called(&options);
        }
        let list = suggest(&flow, options.root.as_deref());
        if json_out {
            documents.push(json!({"file": file.display().to_string(), "suggestions": list.iter().map(Suggestion::json).collect::<Vec<_>>()}));
            continue;
        }
        say(&format!("{}: {} folders worth a cache", file.display(), list.len()));
        for suggestion in &list {
            say(&suggestion.text());
        }
    }
    if json_out {
        crate::say_json(&Value::Array(documents));
    }
    Ok(0)
}

/// `azci cache ...`: the help, or the command, after its arguments were checked against the table of `cache_help.rs`.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let Some((name, rest)) = args.split_first() else {
        for line in cache_help::overview() {
            say(&line);
        }
        return Err("azci cache: which command? The list above is in the order of use".to_string());
    };
    if matches!(name.as_str(), "--help" | "-h" | "help") {
        for line in cache_help::overview() {
            say(&line);
        }
        return Ok(0);
    }
    if name == "step" {
        if let Some(why) = crate::step_plan::refusal(rest, &|var| std::env::var(var).ok()) {
            return Err(why);
        }
    }
    let Some(entry) = cache_help::find(name) else {
        return Err(format!("azci cache {name}: not a command (azci cache --help lists them in the order of use)"));
    };
    if rest.iter().any(|a| a == "--help" || a == "-h") {
        for line in cache_help::command_help(entry) {
            say(&line);
        }
        return Ok(0);
    }
    cache_help::validate(name, rest)?;
    dispatch(store, name, rest)
}

/// The commands, one arm each; `cache_help::COMMANDS` has the same names (a test compares the two).
fn dispatch(store: &Store, name: &str, rest: &[String]) -> Result<u8, String> {
    match name {
        "stats" => stats(rest),
        "summary" => summary(rest),
        "env" => env_lines(rest),
        "init-schema" => cache_store::command(cache_store::Verb::InitSchema, rest),
        "init-hits-db" => cache_store::command(cache_store::Verb::InitHits, rest),
        "set-capacity" => cache_store::command(cache_store::Verb::SetCapacity, rest),
        "set-pool-list" => cache_store::command(cache_store::Verb::SetPoolList, rest),
        "pool-key" => pool_key(rest),
        "pool-list" => pool_list(rest),
        "store" => cache_store::command(cache_store::Verb::Store, rest),
        "evict" => cache_store::command(cache_store::Verb::Evict, rest),
        "remove-entries" => cache_store::command(cache_store::Verb::RemoveEntries, rest),
        "suggest" => suggest_command(rest),
        "go-prog" => cache_goprog::command(rest),
        "seed" => cache_seed::seed_command(rest),
        "materialize" => cache_seed::materialize_command(rest),
        "sync" => sync(store, rest),
        "helper" => helper_command(rest),
        "step" => step_command(store, rest),
        "pull" => pull_command(rest),
        "gc" => {
            let config = config_of(rest)?;
            let local = LocalStore::open(&config.dir, config.limit_bytes)?;
            let removed = local.enforce() + config.meta_log().prune(crate::clock::now_s());
            say(&format!("removed {removed} files; {} used of {}", crate::textfmt::size(local.usage().bytes), crate::textfmt::size(local.limit_bytes())));
            Ok(0)
        }
        "purge" => {
            if !rest.iter().any(|a| a == "--yes") {
                return Err("cache purge deletes every entry of the cache: add --yes".to_string());
            }
            let config = config_of(rest)?;
            let local = LocalStore::open(&config.dir, config.limit_bytes)?;
            say(&format!("removed {} files", local.purge()));
            Ok(0)
        }
        other => Err(format!("azci cache {other}: not a command (azci cache --help lists them in the order of use)")),
    }
}

/// `AzCI __cache <op> <args>`: the request is on stdin, the answer on stdout (see `cache::serve`).
pub fn serve_stdio(args: &[String]) -> Result<(), String> {
    let Some((op, rest)) = args.split_first() else { return Err("__cache: which request?".to_string()) };
    let config = Config::from_env()?;
    let local = LocalStore::open(&config.dir, config.limit_bytes)?;
    let mut input = Vec::new();
    io::stdin().take(MOST_REQUEST_BYTES).read_to_end(&mut input).map_err(|e| format!("stdin: {e}"))?;
    let answer = cache::serve(&local, &trust_of(&config), op, rest, &input)?;
    let mut out = io::stdout().lock();
    out.write_all(&answer).map_err(|e| format!("stdout: {e}"))?;
    out.flush().map_err(|e| format!("stdout: {e}"))
}

#[cfg(test)]
#[path = "cache_cmd_test.rs"]
mod tests;
