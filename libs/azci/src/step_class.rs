//! The class of every step of a workflow: does it only make data, build a native file, run a native
//! program, or send something out? (ci-mesh-learnings-2026-12-12.md, section 8.)
//!
//! | class | what it does | where it can run |
//! |---|---|---|
//! | generator | writes data and starts only portable tools | WASM |
//! | builder | writes a native binary or library, does not run it | WASM with a cross toolchain |
//! | runner | starts a native file or a third-party native program | a lockdown, the Linux guest, or WASM if the code is portable |
//! | publisher | sends data out: upload, deploy, sign, notarize | opt-in network and secrets |
//!
//! The reading is static, from the command words. A command it cannot class is `unknown` with the
//! reason; it is never guessed. A job is the highest class of its steps. Whether a tested crate is
//! portable is not decided here: a `cargo test` is marked `maybe WASM` and the portability map of the
//! crates decides.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use crate::shell::{Command, Kind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    Generator,
    Builder,
    Runner,
    Publisher,
}

impl Class {
    pub const ALL: [Class; 4] = [Class::Generator, Class::Builder, Class::Runner, Class::Publisher];

    pub fn name(self) -> &'static str {
        match self {
            Class::Generator => "generator",
            Class::Builder => "builder",
            Class::Runner => "runner",
            Class::Publisher => "publisher",
        }
    }
}

/// What one command is, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judgement {
    /// `None`: it cannot be said.
    pub class: Option<Class>,
    pub why: String,
    /// The class rests on a rule of thumb (a script whose own calls are not read).
    pub weak: bool,
    /// A runner of Rust code that may be portable: the map of the crates decides.
    pub maybe_wasm: bool,
    pub crates: Vec<String>,
}

impl Judgement {
    pub fn known(class: Class, why: impl Into<String>) -> Judgement {
        Judgement { class: Some(class), why: why.into(), weak: false, maybe_wasm: false, crates: Vec::new() }
    }

    pub fn unknown(why: impl Into<String>) -> Judgement {
        Judgement { class: None, why: why.into(), weak: false, maybe_wasm: false, crates: Vec::new() }
    }

    fn weak(mut self) -> Judgement {
        self.weak = true;
        self
    }

    fn maybe(mut self, crates: Vec<String>) -> Judgement {
        self.maybe_wasm = true;
        self.crates = crates;
        self
    }
}

/// What a path of a command is in the checkout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathState {
    /// A text file: a script, read by the checker.
    Script,
    /// A file that is not text.
    Binary,
    /// Not in the checkout (an earlier step may make it, or the checkout is not known).
    Missing,
}

/// What the judge needs to know about the place of a command.
pub struct Context<'a> {
    pub path_state: &'a dyn Fn(&str) -> PathState,
    /// The text of a file of the checkout.
    pub read_text: &'a dyn Fn(&str) -> Option<String>,
    /// The commands of the earlier steps of the job: step, text, class.
    pub earlier: &'a [(usize, String, Option<Class>)],
    /// Functions the script defines.
    pub functions: &'a BTreeSet<String>,
    /// The job downloads artifacts of earlier jobs.
    pub artifacts: bool,
    /// The checkout is known.
    pub checkout: bool,
}

/// What a step with one or more commands came to, kept by the checker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub job: String,
    pub cell: String,
    pub step: Option<usize>,
    pub via: Option<String>,
    pub text: String,
    pub judgement: Judgement,
}

fn base(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// Programs that write or read data and are portable: the shell's own tools, archives, text tools.
static GENERATOR_PROGRAMS: &[&str] = &[
    "ls", "cat", "cp", "mv", "rm", "mkdir", "rmdir", "touch", "chmod", "chown", "ln", "tar", "gzip", "gunzip",
    "zip", "unzip", "bzip2", "xz", "zstd", "7z", "7za", "sed", "awk", "gawk", "grep", "egrep", "fgrep", "rg", "find",
    "head", "tail", "tee", "tr", "wc", "cut", "sort", "uniq", "paste", "diff", "cmp", "patch", "basename", "dirname",
    "readlink", "realpath", "date", "env", "sleep", "expr", "seq", "yes", "which", "stat", "du", "df", "free",
    "uname", "id", "whoami", "hostname", "nproc", "sha256sum", "shasum", "sha1sum", "sha512sum", "md5sum", "md5",
    "base64", "xxd", "od", "hexdump", "file", "strings", "readelf", "nm", "objdump", "ldd", "jq", "yq", "tree",
    "column", "fold", "rev", "nl", "split", "join", "comm", "printenv", "mktemp", "install", "tput", "less", "more",
    "openssl", "ssh-keygen", "sqlite3", "convert", "magick", "identify", "fc-cache", "fc-list", "kill", "pkill",
    "killall", "pgrep", "ps", "lsof", "wait", "nfpm", "createrepo_c", "dpkg-deb", "dpkg-scanpackages", "tr",
    "iconv", "envsubst", "gettext", "realpath", "truncate", "dd", "sync", "mount", "umount", "sysctl", "fallocate",
    "mkswap", "swapon", "swapoff", "chronyc", "otool", "plutil", "defaults", "sw_vers", "iconutil", "sips", "ditto",
    "spctl", "security", "vswhere", "reg", "nuget", "diskutil", "xattr", "mdls", "pbcopy", "pbpaste", "getconf",
    "locale", "ulimit", "groups", "users", "who", "uptime", "xargs", "set", "unset", "export", "git-lfs",
    "fc-match", "xcode-select", "vm_stat", "numfmt", "sw_vers", "system_profiler", "grcov", "lcov", "genhtml", "llvm-cov", "llvm-profdata",
];

/// Programs that install packages or a toolchain: setup, not a product.
static INSTALLER_PROGRAMS: &[&str] = &[
    "apt-get", "apt", "apt-cache", "dpkg", "dnf", "yum", "apk", "pacman", "snap", "brew", "choco", "winget", "scoop",
    "rustup", "rustup-init", "opam", "conda", "mamba", "asdf", "nvm", "sdkmanager", "update-alternatives",
    "pipx", "uv", "ghcup", "shards", "cpanm", "cpan", "luarocks-admin", "dotnet-install",
];

/// Repository tools that write data.
static GENERATOR_TOOLS: &[&str] = &["azul-doc", "xtask", "cargo-xtask"];

/// Programs that run a native program or a test on their own.
static RUNNER_PROGRAMS: &[&str] = &[
    "pytest", "py.test", "tox", "nox", "ctest", "xvfb-run", "xvfb-run.sh", "Xvfb", "xvfb", "adb", "emulator",
    "wine", "wine64", "gdb", "lldb", "valgrind", "rr", "strace", "ltrace", "perf", "jest", "vitest", "mocha",
    "playwright", "cypress", "phpunit", "rspec", "bats", "busted", "java", "open", "xdg-open", "dbus-run-session",
    "systemctl", "service", "ufw", "launchctl", "osascript", "Rscript", "dotnet-test", "hyperfine", "criterion",
    "qemu-system-x86_64", "qemu-system-aarch64", "qemu-x86_64", "qemu-aarch64", "wasmtime", "wasmer", "ssh",
    "qemu-kvm", "kvm", "firecracker", "cloud-hypervisor", "crosvm", "virsh", "virt-install",
];

/// Programs that write a native binary or library.
static BUILDER_PROGRAMS: &[&str] = &[
    "gcc", "g++", "cc", "c++", "clang", "clang++", "ld", "ld.lld", "lld", "ar", "ranlib", "strip", "objcopy",
    "lipo", "install_name_tool", "dsymutil", "nasm", "yasm", "rustc", "ocamlfind", "ocamlopt", "ocamlc", "ghc",
    "ldc2", "dmd", "gdc", "swiftc", "javac", "kotlinc", "scalac", "fpc", "gfortran", "gnatmake", "ninja", "msbuild",
    "hdiutil", "pkgbuild", "productbuild", "wasm-pack", "wasm-bindgen", "maturin", "cbindgen", "bindgen",
    "emcc", "em++", "ndk-build", "aarch64-linux-android21-clang", "xcodebuild-build", "rc", "windres", "cl", "link",
];

/// Programs that send data out or sign it.
static PUBLISHER_PROGRAMS: &[&str] = &[
    "productsign", "notarytool", "stapler", "altool", "cosign", "minisign", "twine", "scp", "sftp", "gsutil",
    "wrangler", "netlify", "vercel", "firebase", "flyctl", "fly", "kubectl", "helm", "terraform", "pulumi",
    "heroku", "s3cmd", "rclone", "az", "doctl", "gcloud",
];

/// The tests of Rust code that can be portable: the map of the crates decides.
static CARGO_RUNNERS: &[&str] = &["test", "t", "bench", "nextest", "llvm-cov", "tarpaulin", "mutants", "careful", "criterion"];

/// Subcommands of cargo that write only data: metadata, reports, sources, documents.
static CARGO_GENERATORS: &[&str] = &[
    "check", "c", "clippy", "doc", "d", "fmt", "metadata", "tree", "fetch", "update", "vendor", "package", "deny",
    "audit", "vet", "machete", "udeps", "outdated", "add", "remove", "new", "init", "clean", "fix", "rustdoc",
    "config", "version", "help", "generate-lockfile", "report", "search", "locate-project", "pkgid", "expand",
    "semver-checks", "public-api", "sort", "about", "cyclonedx", "binstall", "login", "logout", "geiger", "bloat-check",
];

/// Subcommands of cargo that write a native file.
static CARGO_BUILDERS: &[&str] = &["build", "b", "rustc", "install", "ndk", "zigbuild", "xwin", "bloat", "bundle", "apk", "cross"];

fn first_word<'a>(args: &'a [String], skip_values: &[&str]) -> Option<&'a str> {
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        if skip_values.contains(&arg) {
            it.next();
        } else if !arg.starts_with('-') && !arg.starts_with('+') {
            return Some(arg);
        }
    }
    None
}

fn has(args: &[String], names: &[&str]) -> bool {
    args.iter().any(|a| names.contains(&a.as_str()))
}

/// The crates a cargo command names: `-p x`, `--package x`, `--workspace`, `--manifest-path d/Cargo.toml`.
fn crates_of(args: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        if arg == "--" {
            break;
        }
        if arg == "-p" || arg == "--package" {
            if let Some(name) = it.next() {
                found.push(name.to_string());
            }
        } else if let Some(name) = arg.strip_prefix("--package=").or_else(|| arg.strip_prefix("-p=")) {
            found.push(name.to_string());
        } else if arg == "--workspace" || arg == "--all" {
            found.push("workspace".to_string());
        } else if arg == "--manifest-path" {
            if let Some(path) = it.next() {
                found.push(path.trim_end_matches("/Cargo.toml").to_string());
            }
        }
    }
    if found.is_empty() {
        found.push("(the package of the folder)".to_string());
    }
    found
}

fn cargo(command: &Command) -> Judgement {
    let takes_value = ["-Z", "-C", "--config", "--color", "--manifest-path"];
    let args = &command.args;
    let sub_index = {
        let mut it = args.iter().enumerate();
        let mut found = None;
        while let Some((i, arg)) = it.next() {
            if takes_value.contains(&arg.as_str()) {
                it.next();
            } else if !arg.starts_with('-') && !arg.starts_with('+') {
                found = Some(i);
                break;
            }
        }
        found
    };
    let Some(index) = sub_index else {
        return Judgement::known(Class::Generator, "cargo without a subcommand prints help");
    };
    let sub = args[index].as_str();
    let rest = &args[index + 1..];
    let crates = crates_of(rest);
    let before_dashes: Vec<String> = rest.iter().take_while(|a| *a != "--").cloned().collect();
    let after_dashes: Vec<String> = rest.iter().skip_while(|a| *a != "--").skip(1).cloned().collect();
    if CARGO_RUNNERS.contains(&sub) || sub == "run" || sub == "r" {
        if has(&before_dashes, &["--no-run"]) {
            return Judgement::known(Class::Builder, format!("cargo {sub} --no-run builds the tests and does not run them"));
        }
        if matches!(sub, "run" | "r") {
            if let Some(tool) = crates.iter().find(|c| GENERATOR_TOOLS.contains(&c.as_str())) {
                if after_dashes.first().is_some_and(|a| a == "e2e") {
                    return Judgement::known(Class::Runner, format!("cargo run -p {tool} e2e runs the end-to-end tests"));
                }
                return Judgement::known(Class::Generator, format!("cargo run -p {tool}: {tool} is a generator, it writes data"));
            }
            return Judgement::known(Class::Runner, "cargo run builds a program and runs it").maybe(crates);
        }
        return Judgement::known(Class::Runner, format!("cargo {sub} builds the tests and runs them")).maybe(crates);
    }
    if matches!(sub, "miri" | "fuzz" | "valgrind") {
        return match first_word(rest, &[]) {
            Some("build") => Judgement::known(Class::Builder, format!("cargo {sub} build writes a native file")),
            _ => Judgement::known(Class::Runner, format!("cargo {sub} runs the program")),
        };
    }
    if matches!(sub, "publish" | "owner" | "yank") {
        return Judgement::known(Class::Publisher, format!("cargo {sub} sends to the registry"));
    }
    if sub == "hack" {
        return match first_word(rest, &["--feature-powerset", "--each-feature"]) {
            Some("test" | "t" | "bench") => Judgement::known(Class::Runner, "cargo hack test runs the tests").maybe(crates),
            Some("build" | "b") => Judgement::known(Class::Builder, "cargo hack build writes a native file"),
            Some(_) => Judgement::known(Class::Generator, "cargo hack check writes only metadata"),
            None => Judgement::unknown("cargo hack without a command"),
        };
    }
    if CARGO_BUILDERS.contains(&sub) {
        return Judgement::known(Class::Builder, format!("cargo {sub} writes a native binary or library and does not run it"));
    }
    if CARGO_GENERATORS.contains(&sub) {
        let why = match sub {
            "check" | "c" | "clippy" => format!("cargo {sub} writes only metadata and reports"),
            "doc" | "d" | "rustdoc" => "cargo doc writes documents".to_string(),
            _ => format!("cargo {sub} reads or writes sources, metadata or reports"),
        };
        return Judgement::known(Class::Generator, why);
    }
    Judgement::unknown(format!("cargo {sub}: a subcommand that is not classed"))
}

/// The words after the program, with the options that take a value skipped, for a build tool that has
/// goals (`mvn clean package`).
fn goals<'a>(args: &'a [String], with_value: &[&str]) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        if with_value.contains(&arg) {
            it.next();
        } else if !arg.starts_with('-') && !arg.starts_with('+') {
            found.push(arg);
        }
    }
    found
}

fn highest(goals: &[(Class, String)]) -> Option<&(Class, String)> {
    goals.iter().max_by_key(|(class, _)| *class)
}

fn from_goals(tool: &str, goals: Vec<(Class, String)>, nothing: Class) -> Judgement {
    match highest(&goals) {
        Some((class, goal)) => Judgement::known(*class, format!("{tool} {goal}")),
        None => Judgement::known(nothing, format!("{tool} with no goal")),
    }
}

/// Languages whose script can start programs: the words in the text that say so.
fn starts_programs(language: &str, text: &str) -> bool {
    let words: &[&str] = match language {
        "python" => &["subprocess", "os.system", "os.popen", "os.exec", "os.spawn", "Popen", "pty.spawn", "create_subprocess"],
        "node" => &["child_process", "execSync", "spawnSync", "execFile"],
        "perl" => &["system(", "system ", "exec(", "`", "qx(", "qx{", "open(", "IPC::"],
        "ruby" => &["system(", "system ", "`", "%x", "Open3", "exec(", "Kernel.spawn", "spawn("],
        "lua" => &["os.execute", "io.popen"],
        "php" => &["exec(", "shell_exec", "system(", "passthru", "proc_open", "popen("],
        _ => &[],
    };
    words.iter().any(|w| text.contains(w))
}

/// `python3 x.py`, `node x.js`, `ruby x.rb`, ...: portable interpreters, so the script decides.
fn interpreter(language: &str, name: &str, command: &Command, cx: &Context<'_>) -> Judgement {
    let args = &command.args;
    if language == "python" && has(args, &["-m"]) {
        let module = args.iter().position(|a| a == "-m").and_then(|i| args.get(i + 1)).map_or("", String::as_str);
        return match module {
            "pytest" | "unittest" | "nose" | "nose2" | "doctest" => {
                Judgement::known(Class::Runner, format!("{name} -m {module} runs the tests"))
            }
            "pip" => {
                let sub = args.iter().skip_while(|a| *a != "-m").nth(2).map_or("", String::as_str);
                if sub == "wheel" {
                    Judgement::known(Class::Builder, "pip wheel builds wheels")
                } else {
                    Judgement::known(Class::Generator, "pip installs packages (setup)").weak()
                }
            }
            "build" => Judgement::known(Class::Builder, "python -m build writes a package that may hold native code").weak(),
            "venv" | "json.tool" | "http.server" | "zipfile" | "tarfile" | "base64" | "ensurepip" => {
                Judgement::known(Class::Generator, format!("{name} -m {module}: a module of the standard library"))
            }
            other => Judgement::known(Class::Generator, format!("{name} -m {other}: its own calls are not read")).weak(),
        };
    }
    if matches!(language, "python") && has(args, &["setup.py"]) {
        return Judgement::known(Class::Builder, "setup.py builds a package that may hold native code").weak();
    }
    if has(args, &["-c", "-e", "-"]) || args.is_empty() {
        let inline = args.iter().position(|a| a == "-c" || a == "-e").and_then(|i| args.get(i + 1));
        if let Some(text) = inline {
            if starts_programs(language, text) {
                return Judgement::unknown(format!("an inline {name} script that starts programs: not read"));
            }
            return Judgement::known(Class::Generator, format!("an inline {name} script that starts no program"));
        }
        return Judgement::known(Class::Generator, format!("{name} reads its script from stdin: not read")).weak();
    }
    let script = args.iter().find(|a| !a.starts_with('-'));
    let Some(script) = script else { return Judgement::known(Class::Generator, format!("{name} without a script")).weak() };
    if script.contains('$') {
        return Judgement::unknown(format!("{name} runs a script whose name is made up when the job runs"));
    }
    match (cx.read_text)(script) {
        Some(text) if starts_programs(language, &text) => {
            Judgement::unknown(format!("{script} starts programs ({name}): its calls are not read"))
        }
        Some(_) => Judgement::known(Class::Generator, format!("{script} starts no program")),
        None if cx.checkout => Judgement::unknown(format!("{name} runs {script}, which is not in the checkout")),
        None => Judgement::unknown(format!("{name} runs {script}: the checkout is not known")),
    }
}

fn gh(command: &Command) -> Judgement {
    let args = &command.args;
    let sub = first_word(args, &["--repo", "-R"]).unwrap_or("");
    let rest: Vec<&str> = args.iter().map(String::as_str).skip_while(|a| *a != sub).skip(1).collect();
    let second = rest.iter().find(|a| !a.starts_with('-')).copied().unwrap_or("");
    match sub {
        "release" if matches!(second, "create" | "upload" | "edit" | "delete" | "delete-asset") => {
            Judgement::known(Class::Publisher, format!("gh release {second} sends to GitHub"))
        }
        "release" => Judgement::known(Class::Generator, format!("gh release {second} reads from GitHub")),
        "pr" | "issue" if !matches!(second, "view" | "list" | "status" | "diff" | "checks") => {
            Judgement::known(Class::Publisher, format!("gh {sub} {second} writes to GitHub"))
        }
        "pr" | "issue" => Judgement::known(Class::Generator, format!("gh {sub} {second} reads from GitHub")),
        "workflow" if second == "run" => Judgement::known(Class::Publisher, "gh workflow run starts a run"),
        "run" if matches!(second, "rerun" | "cancel" | "delete") => {
            Judgement::known(Class::Publisher, format!("gh run {second} changes a run"))
        }
        "api" => {
            let writes = args.windows(2).any(|w| matches!(w[0].as_str(), "-X" | "--method") && !w[1].eq_ignore_ascii_case("GET"))
                || has(args, &["-f", "-F", "--field", "--raw-field", "--input"]);
            if writes {
                Judgement::known(Class::Publisher, "gh api sends a change to GitHub")
            } else {
                Judgement::known(Class::Generator, "gh api reads from GitHub")
            }
        }
        "label" | "secret" | "variable" | "repo" | "cache" if !matches!(second, "list" | "view") => {
            Judgement::known(Class::Publisher, format!("gh {sub} {second} changes GitHub"))
        }
        "" => Judgement::known(Class::Generator, "gh without a command prints help"),
        other => Judgement::known(Class::Generator, format!("gh {other} reads from GitHub or from the machine")),
    }
}

fn curl(command: &Command, name: &str) -> Judgement {
    let args = &command.args;
    let sends = has(
        args,
        &["-T", "--upload-file", "-F", "--form", "-d", "--data", "--data-raw", "--data-binary", "--data-urlencode", "--json"],
    ) || args.windows(2).any(|w| matches!(w[0].as_str(), "-X" | "--request") && !w[1].eq_ignore_ascii_case("GET") && !w[1].eq_ignore_ascii_case("HEAD"))
        || (name == "wget" && has(args, &["--post-data", "--post-file", "--method"]));
    let loopback = args.iter().any(|a| ["localhost", "127.0.0.1", "[::1]", "0.0.0.0"].iter().any(|h| a.contains(h)));
    let variable_url = args.iter().any(|a| a.starts_with("\"$") || a.starts_with('$')) && !args.iter().any(|a| a.contains("://"));
    if sends && loopback {
        Judgement::known(Class::Generator, format!("{name} talks to a service on this machine"))
    } else if sends && variable_url {
        Judgement::known(Class::Publisher, format!("{name} sends data (a request that writes) to a URL that is a variable")).weak()
    } else if sends {
        Judgement::known(Class::Publisher, format!("{name} sends data (a request that writes)"))
    } else {
        Judgement::known(Class::Generator, format!("{name} downloads"))
    }
}

fn git(command: &Command) -> Judgement {
    let sub = first_word(&command.args, &["-C", "-c", "--git-dir", "--work-tree"]).unwrap_or("");
    let rest: Vec<&str> = command.args.iter().map(String::as_str).skip_while(|a| *a != sub).skip(1).collect();
    if sub == "push" || (sub == "lfs" && rest.first() == Some(&"push")) {
        return Judgement::known(Class::Publisher, "git push sends commits");
    }
    Judgement::known(Class::Generator, format!("git {sub}: reads or writes the repository"))
}

/// What a command of the build tools that have their own subcommands is.
fn build_tool(name: &str, command: &Command, cx: &Context<'_>) -> Option<Judgement> {
    let args = &command.args;
    let word = |skip: &[&str]| first_word(args, skip).unwrap_or("");
    let g = |class: Class, why: &str| Some(Judgement::known(class, why.to_string()));
    match name {
        "go" => match word(&[]) {
            "build" | "install" => g(Class::Builder, "go build writes a native binary"),
            "test" | "run" => g(Class::Runner, "go test and go run run a native program"),
            "" => g(Class::Generator, "go without a command prints help"),
            other => Some(Judgement::known(Class::Generator, format!("go {other} reads or writes sources"))),
        },
        "make" | "gmake" => {
            let targets = goals(args, &["-C", "-f", "-j", "-I", "-o", "-W", "-E"]);
            let targets: Vec<&str> = targets.into_iter().filter(|t| !t.contains('=')).collect();
            if targets.iter().any(|t| matches!(*t, "test" | "check" | "tests" | "run" | "e2e" | "bench" | "runtest")) {
                return g(Class::Runner, "make runs a test target");
            }
            Some(Judgement::known(Class::Builder, "make builds; what its targets start is not read").weak())
        }
        "cmake" => {
            if has(args, &["--build"]) {
                g(Class::Builder, "cmake --build writes native files")
            } else {
                Some(Judgement::known(Class::Generator, "cmake configures: it writes build files"))
            }
        }
        "meson" => match word(&[]) {
            "compile" => g(Class::Builder, "meson compile writes native files"),
            "test" => g(Class::Runner, "meson test runs the tests"),
            _ => g(Class::Generator, "meson configures"),
        },
        "dotnet" => match word(&[]) {
            "build" | "publish" | "pack" | "msbuild" => g(Class::Builder, "dotnet build writes assemblies"),
            "test" | "run" | "vstest" | "watch" => g(Class::Runner, "dotnet test and dotnet run run a program"),
            "nuget" if has(args, &["push"]) => g(Class::Publisher, "dotnet nuget push sends a package"),
            _ => g(Class::Generator, "dotnet restores or reports"),
        },
        "mvn" | "mvnw" => {
            let found: Vec<(Class, String)> = goals(args, &["-f", "-pl", "-P", "-s", "-T", "-rf", "-l", "-am"])
                .into_iter()
                .map(|goal| {
                    let class = match goal {
                        "deploy" => Class::Publisher,
                        "test" | "verify" | "integration-test" | "surefire:test" | "failsafe:integration-test" => Class::Runner,
                        "package" | "compile" | "install" | "jar:jar" | "assembly:single" => Class::Builder,
                        _ => Class::Generator,
                    };
                    (class, goal.to_string())
                })
                .collect();
            Some(from_goals("mvn", found, Class::Generator))
        }
        "gradle" | "gradlew" => {
            let found: Vec<(Class, String)> = goals(args, &["-p", "-c", "-g", "-I", "--project-dir", "--init-script"])
                .into_iter()
                .map(|goal| {
                    let lower = goal.to_ascii_lowercase();
                    let class = if lower.starts_with("publish") {
                        Class::Publisher
                    } else if lower.contains("test") || lower == "check" || lower == "build" || lower.contains("check") {
                        Class::Runner
                    } else if lower.starts_with("assemble") || lower.starts_with("bundle") || lower == "jar" || lower.starts_with("install") {
                        Class::Builder
                    } else {
                        Class::Generator
                    };
                    (class, goal.to_string())
                })
                .collect();
            Some(from_goals("gradle", found, Class::Generator))
        }
        "swift" => match word(&[]) {
            "build" => g(Class::Builder, "swift build writes native files"),
            "test" | "run" => g(Class::Runner, "swift test and swift run run a program"),
            _ => g(Class::Generator, "swift package reads or writes sources"),
        },
        "zig" => match word(&[]) {
            "build" => {
                if args.iter().any(|a| a.contains("test")) {
                    g(Class::Runner, "zig build test runs the tests")
                } else {
                    g(Class::Builder, "zig build writes native files")
                }
            }
            "test" | "run" => g(Class::Runner, "zig test and zig run run a program"),
            "cc" | "c++" | "build-exe" | "build-lib" | "build-obj" | "ar" | "ranlib" => g(Class::Builder, "zig cc writes native files"),
            _ => g(Class::Generator, "zig reads or writes sources"),
        },
        "dune" => match word(&[]) {
            "build" | "install" => g(Class::Builder, "dune build writes native files"),
            "test" | "runtest" | "exec" => g(Class::Runner, "dune test runs the tests"),
            _ => g(Class::Generator, "dune reads or writes sources"),
        },
        "cabal" | "stack" => match word(&[]) {
            "build" | "install" | "v2-build" => g(Class::Builder, "cabal build writes native files"),
            "test" | "run" | "exec" | "bench" | "v2-test" | "repl" => g(Class::Runner, "cabal test runs a program"),
            _ => g(Class::Generator, "cabal reads or writes sources"),
        },
        "crystal" => match word(&[]) {
            "build" => g(Class::Builder, "crystal build writes a native binary"),
            "spec" | "run" | "eval" | "play" => g(Class::Runner, "crystal spec and crystal run run a program"),
            _ => g(Class::Generator, "crystal reads or writes sources"),
        },
        "luarocks" => match word(&[]) {
            "test" => g(Class::Runner, "luarocks test runs the tests"),
            "make" | "build" | "install" => Some(Judgement::known(Class::Builder, "luarocks make may compile a C module").weak()),
            _ => g(Class::Generator, "luarocks reads rocks"),
        },
        "gem" => match word(&[]) {
            "push" => g(Class::Publisher, "gem push sends a gem"),
            _ => Some(Judgement::known(Class::Generator, "gem installs or builds gems (setup)").weak()),
        },
        "bundle" | "bundler" => match word(&[]) {
            "exec" => {
                let inner = args.iter().position(|a| a == "exec").map_or(&[][..], |i| &args[i + 1..]);
                match inner.split_first() {
                    Some((program, rest)) => {
                        let command = Command { program: program.clone(), kind: Kind::Program, args: rest.to_vec(), env: Vec::new(), wrappers: Vec::new() };
                        judge(&command, cx)
                    }
                    None => Some(Judgement::unknown("bundle exec without a program")),
                }
            }
            _ => Some(Judgement::known(Class::Generator, "bundle installs gems (setup)").weak()),
        },
        "rake" => {
            if goals(args, &["-f", "-C"]).iter().any(|t| t.contains("test") || t.contains("spec")) {
                g(Class::Runner, "rake runs a test task")
            } else {
                Some(Judgement::known(Class::Generator, "rake runs a task: not read").weak())
            }
        }
        "npm" | "yarn" | "pnpm" | "bun" => {
            let sub = word(&[]);
            let script = if sub == "run" || sub == "run-script" {
                goals(args, &[]).get(1).copied().unwrap_or("")
            } else {
                ""
            };
            match sub {
                "publish" => g(Class::Publisher, &format!("{name} publish sends a package")),
                "test" | "t" | "tst" => g(Class::Runner, &format!("{name} test runs the tests")),
                "install" | "i" | "ci" | "add" | "update" | "audit" | "ls" | "version" | "view" | "config" | "cache" | "prune" | "pack" | "link" | "init" | "pkg" | "root" | "prefix" | "bin" | "outdated" | "dedupe" => {
                    Some(Judgement::known(Class::Generator, format!("{name} {sub} installs packages (setup)")).weak())
                }
                "run" | "run-script" if script.starts_with("test") || script.starts_with("e2e") || script.starts_with("bench") || script.starts_with("spec") => {
                    g(Class::Runner, &format!("{name} run {script} runs the tests"))
                }
                "run" | "run-script" if script.starts_with("build") || script.starts_with("bundle") || script.starts_with("lint") || script.starts_with("format") || script.starts_with("docs") => {
                    Some(Judgement::known(Class::Generator, format!("{name} run {script} writes data; the script is not read")).weak())
                }
                "run" | "run-script" => Some(Judgement::unknown(format!("{name} run {script}: a script of package.json that is not read"))),
                other => Some(Judgement::unknown(format!("{name} {other}: not classed"))),
            }
        }
        "npx" => {
            let tool = word(&["-p", "--package"]);
            match tool {
                "jest" | "vitest" | "mocha" | "playwright" | "cypress" => g(Class::Runner, &format!("npx {tool} runs the tests")),
                "tsc" | "eslint" | "prettier" | "rollup" | "webpack" | "esbuild" | "vite" | "terser" | "sass" => {
                    Some(Judgement::known(Class::Generator, format!("npx {tool} writes data")).weak())
                }
                other => Some(Judgement::unknown(format!("npx {other}: not classed"))),
            }
        }
        "pip" | "pip3" => match word(&["--index-url", "-i", "-r", "--target", "-t", "-c"]) {
            "wheel" => g(Class::Builder, "pip wheel builds wheels"),
            _ => Some(Judgement::known(Class::Generator, "pip installs packages (setup)").weak()),
        },
        "xcodebuild" => {
            if has(args, &["test", "test-without-building"]) {
                g(Class::Runner, "xcodebuild test runs the tests")
            } else if has(args, &["-showsdks", "-version", "-list", "-showBuildSettings", "-checkFirstLaunchStatus", "-runFirstLaunch"]) {
                g(Class::Generator, "xcodebuild reports")
            } else {
                g(Class::Builder, "xcodebuild writes an app or library")
            }
        }
        "docker" | "podman" => match word(&[]) {
            "push" | "login" => g(Class::Publisher, "docker push sends an image"),
            "build" | "buildx" | "commit" => g(Class::Builder, "docker build writes an image"),
            "run" | "exec" | "compose" | "start" => g(Class::Runner, "docker run starts a program"),
            other => Some(Judgement::unknown(format!("docker {other}: not classed"))),
        },
        "codesign" => {
            if has(args, &["-v", "--verify", "-d", "--display", "-dv", "-dvv", "-vv", "-vvv", "-R"]) && !has(args, &["-s", "--sign"]) {
                g(Class::Generator, "codesign checks a signature")
            } else {
                g(Class::Publisher, "codesign signs")
            }
        }
        "signtool" => {
            if args.first().is_some_and(|a| a == "verify") {
                g(Class::Generator, "signtool verify checks a signature")
            } else {
                g(Class::Publisher, "signtool signs")
            }
        }
        "gpg" | "gpg2" => {
            if has(args, &["--sign", "-s", "--detach-sign", "-b", "--clearsign", "--local-user", "-u", "--armor-sign"]) {
                g(Class::Publisher, "gpg signs")
            } else {
                g(Class::Generator, "gpg reads or imports keys")
            }
        }
        "aws" => g(Class::Publisher, "aws sends data to a cloud account"),
        "rsync" => {
            if args.iter().any(|a| (a.contains(':') && !a.starts_with('-') && !a.starts_with('/') && !a.contains("://") || a.starts_with("rsync://")) && !a.contains('=')) {
                g(Class::Publisher, "rsync sends to another machine")
            } else {
                g(Class::Generator, "rsync copies files here")
            }
        }
        "pkgutil" => g(Class::Generator, "pkgutil reads packages"),
        "xcrun" => {
            let skip = ["--sdk", "-sdk", "--toolchain", "-toolchain", "--find", "-find"];
            let at = {
                let mut it = args.iter().enumerate();
                let mut found = None;
                while let Some((i, arg)) = it.next() {
                    if skip.contains(&arg.as_str()) {
                        it.next();
                    } else if !arg.starts_with('-') {
                        found = Some(i);
                        break;
                    }
                }
                found
            };
            match at {
                None => g(Class::Generator, "xcrun reports a path"),
                Some(i) => {
                    let program = args[i].as_str();
                    if program == "simctl" {
                        return g(Class::Runner, "xcrun simctl starts the simulator or an app in it");
                    }
                    let inner = Command { program: program.to_string(), kind: Kind::Program, args: args[i + 1..].to_vec(), env: Vec::new(), wrappers: Vec::new() };
                    judge(&inner, cx)
                }
            }
        }
        "python" | "python3" | "python2" | "py" => Some(interpreter("python", name, command, cx)),
        "node" | "nodejs" | "deno" => Some(interpreter("node", name, command, cx)),
        "perl" => Some(interpreter("perl", name, command, cx)),
        "ruby" => Some(interpreter("ruby", name, command, cx)),
        "lua" | "lua5.1" | "lua5.4" | "luajit" => Some(interpreter("lua", name, command, cx)),
        "php" | "php-cli" => Some(interpreter("php", name, command, cx)),
        "bash" | "sh" | "zsh" | "dash" => {
            let file = args.iter().find(|a| !a.starts_with('-'));
            match file {
                Some(f) if !has(args, &["-c"]) && !f.contains('$') && (f.ends_with(".sh") || f.contains('/')) => None,
                _ => Some(Judgement::unknown(format!("{name} given a script inline or on stdin: not read here"))),
            }
        }
        _ => None,
    }
}

/// A path that is started: it is an execute edge when no script of the checkout stands there.
fn execute_edge(command: &Command, cx: &Context<'_>) -> Judgement {
    let program = command.program.as_str();
    let path = program.trim_start_matches("./");
    let state = (cx.path_state)(program);
    if state == PathState::Binary {
        return Judgement::known(Class::Runner, format!("executes {path}, a binary of the checkout"));
    }
    let built = cx
        .earlier
        .iter()
        .rev()
        .find(|(_, text, class)| matches!(class, Some(Class::Builder | Class::Runner)) && (text.contains("cargo") || text.contains("rustc") || text.contains("make") || text.contains("cmake") || text.contains("build")));
    let written = cx.earlier.iter().rev().find(|(_, text, _)| {
        let dir = path.split('/').next().unwrap_or(path);
        text.contains(path) || (dir.len() > 2 && dir != "target" && text.contains(&format!("{dir}/")))
    });
    let under_target = path.starts_with("target/") || path.contains("/target/");
    if under_target {
        if let Some((step, text, _)) = built {
            let shown: String = text.chars().take(48).collect();
            return Judgement::known(Class::Runner, format!("executes {path}, built by step {} ({shown})", step + 1));
        }
    }
    if let Some((step, _, _)) = written {
        return Judgement::known(Class::Runner, format!("executes {path}, written by step {}", step + 1));
    }
    if cx.artifacts {
        return Judgement::known(Class::Runner, format!("executes {path}, from an artifact of an earlier job"));
    }
    if under_target {
        return Judgement::known(Class::Runner, format!("executes {path}, a build output; no earlier step of the job builds it"));
    }
    if cx.checkout {
        Judgement::unknown(format!("executes {path}: not in the checkout, and no earlier step is seen to make it"))
    } else {
        Judgement::unknown(format!("executes {path}: the checkout is not known"))
    }
}

/// The class of one command. `None`: it starts a script of the checkout (read in turn) or has no
/// class of its own (a shell function, a builtin).
pub fn judge(command: &Command, cx: &Context<'_>) -> Option<Judgement> {
    match command.kind {
        Kind::Dynamic => return Some(Judgement::unknown("the program is made up when the script runs")),
        Kind::Builtin => return None,
        Kind::Program => {}
    }
    let program = command.program.as_str();
    if cx.functions.contains(program) || is_redirect_word(program) {
        return None;
    }
    let name = base(program);
    let is_path = program.contains('/') && !program.starts_with(['/', '~']);
    if is_path && !GENERATOR_TOOLS.contains(&name) {
        return match (cx.path_state)(program) {
            PathState::Script => None,
            _ => Some(execute_edge(command, cx)),
        };
    }
    if GENERATOR_TOOLS.contains(&name) {
        let sub = first_word(&command.args, &[]).unwrap_or("");
        return Some(if sub == "e2e" {
            Judgement::known(Class::Runner, format!("{name} e2e runs the end-to-end tests"))
        } else {
            Judgement::known(Class::Generator, format!("{name} is a generator: it writes data"))
        });
    }
    if name == "cargo" {
        return Some(cargo(command));
    }
    if name == "cross" {
        // `cross` is cargo in a container for another target: tests run under an emulator
        let inner = Command { program: "cargo".to_string(), kind: Kind::Program, args: command.args.clone(), env: Vec::new(), wrappers: Vec::new() };
        let mut judgement = cargo(&inner);
        judgement.why = judgement.why.replacen("cargo", "cross", 1);
        judgement.maybe_wasm = false;
        return Some(judgement);
    }
    if name.starts_with("cargo-") {
        let inner = Command { program: "cargo".to_string(), kind: Kind::Program, args: std::iter::once(name[6..].to_string()).chain(command.args.iter().cloned()).collect(), env: Vec::new(), wrappers: Vec::new() };
        return Some(cargo(&inner));
    }
    match name {
        "git" => return Some(git(command)),
        "gh" => return Some(gh(command)),
        "curl" | "wget" => return Some(curl(command, name)),
        _ => {}
    }
    if let Some(judgement) = build_tool(name, command, cx) {
        return Some(judgement);
    }
    if name == "bash" || name == "sh" {
        return None;
    }
    if let Some(program) = PUBLISHER_PROGRAMS.iter().find(|p| **p == name) {
        return Some(Judgement::known(Class::Publisher, format!("{program} sends data out or signs")));
    }
    if RUNNER_PROGRAMS.contains(&name) || name.starts_with("qemu-") {
        return Some(Judgement::known(Class::Runner, format!("{name} starts a native program or a test")));
    }
    let cross = ["-gcc", "-g++", "-clang", "-clang++", "-ld", "-ar", "-strip", "-objcopy", "-ranlib", "-gfortran", "-cc", "-c++"];
    if BUILDER_PROGRAMS.contains(&name) || cross.iter().any(|suffix| name.ends_with(suffix)) {
        return Some(Judgement::known(Class::Builder, format!("{name} writes a native binary or library")));
    }
    if INSTALLER_PROGRAMS.contains(&name) {
        return Some(Judgement::known(Class::Generator, format!("{name} installs packages or a toolchain (setup)")).weak());
    }
    if GENERATOR_PROGRAMS.contains(&name) {
        return Some(Judgement::known(Class::Generator, format!("{name} is a portable tool")));
    }
    // PowerShell cmdlets: `Write-Host`, `Set-Location`
    if name.contains('-') && name.chars().next().is_some_and(char::is_uppercase) {
        return Some(match name {
            "Start-Process" | "Invoke-Item" => Judgement::known(Class::Runner, format!("{name} starts a program")),
            "Invoke-Expression" => Judgement::unknown("Invoke-Expression runs text made up at run time"),
            "Invoke-WebRequest" | "Invoke-RestMethod" => Judgement::known(Class::Generator, format!("{name} downloads")).weak(),
            _ => Judgement::known(Class::Generator, format!("{name} is a cmdlet")).weak(),
        });
    }
    Some(Judgement::unknown(format!("the program {name} is not classed")))
}

/// Actions of the marketplace: what they do.
static PUBLISHER_ACTIONS: &[&str] = &[
    "softprops/action-gh-release", "actions/create-release", "actions/upload-release-asset", "ncipollo/release-action",
    "actions/deploy-pages", "peaceiris/actions-gh-pages", "JamesIves/github-pages-deploy-action",
    "pypa/gh-action-pypi-publish", "codecov/codecov-action", "docker/build-push-action", "docker/login-action",
    "actions/attest-build-provenance", "actions/attest", "sigstore/", "aws-actions/", "google-github-actions/",
    "azure/", "cloudflare/", "slackapi/", "peter-evans/", "rtCamp/action-slack-notify", "EndBug/add-and-commit",
    "stefanzweifel/git-auto-commit-action", "ad-m/github-push-action", "actions/labeler", "actions/stale",
    "KSXGitHub/github-actions-deploy-aur", "softprops/", "marvinpinto/action-automatic-releases",
];

static RUNNER_ACTIONS: &[&str] = &["reactivecircus/android-emulator-runner", "GabrielBB/xvfb-action", "coactions/setup-xvfb"];

static GENERATOR_ACTIONS: &[&str] = &[
    "actions/checkout", "actions/cache", "Swatinem/rust-cache", "actions/upload-artifact", "actions/download-artifact",
    "actions/upload-pages-artifact", "actions/configure-pages", "dtolnay/rust-toolchain", "browser-actions/setup-chrome",
    "msys2/setup-msys2", "ruby/setup-ruby", "taiki-e/", "jetli/wasm-pack-action", "mymindstorm/setup-emsdk",
    "nttld/setup-ndk", "android-actions/setup-android", "gradle/actions/", "crystal-lang/install-crystal",
    "haskell-actions/setup", "ocaml/setup-ocaml", "mlugg/setup-zig", "goto-bus-stop/setup-zig", "dlang-community/setup-dlang",
    "fwilhe2/setup-kotlin", "actions-rust-lang/", "docker/setup-", "docker/metadata-action",
];

/// A word that is a redirection (`2>/dev/null`) and not a program.
fn is_redirect_word(word: &str) -> bool {
    let rest = word.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.starts_with('>') || rest.starts_with('<') || rest.starts_with("&>")
}

/// The class of a step that uses an action.
pub fn judge_action(action: &str) -> Judgement {
    let matches_name = |name: &&&str| {
        let name: &str = name;
        action == name || (name.ends_with('/') && action.starts_with(name)) || action.strip_prefix(name).is_some_and(|rest| rest.starts_with('/'))
    };
    if let Some(name) = PUBLISHER_ACTIONS.iter().find(matches_name) {
        return Judgement::known(Class::Publisher, format!("the action {name} sends data out"));
    }
    if let Some(name) = RUNNER_ACTIONS.iter().find(matches_name) {
        return Judgement::known(Class::Runner, format!("the action {name} runs a program"));
    }
    if let Some(name) = GENERATOR_ACTIONS.iter().find(matches_name) {
        return Judgement::known(Class::Generator, format!("the action {name} sets up or moves files"));
    }
    if action.contains("/setup-") || action.starts_with("setup-") || action.contains("/install-") {
        return Judgement::known(Class::Generator, format!("the action {action} installs a toolchain")).weak();
    }
    Judgement::unknown(format!("the action {action} is not classed"))
}

/// The functions a shell script defines: their bodies are part of the script.
pub fn functions_of(script: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for line in script.lines() {
        let line = line.trim_start();
        let rest = line.strip_prefix("function ").map(str::trim_start).unwrap_or(line);
        let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || "_:.-".contains(*c)).collect();
        if name.is_empty() {
            continue;
        }
        let after = rest[name.len()..].trim_start();
        let defined = after.starts_with("()") || (line.starts_with("function ") && (after.starts_with('{') || after.is_empty()));
        if defined {
            found.insert(name);
        }
    }
    found
}

/// One job, all its cells: its class, the reason in one line, and the steps it could not class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobClass {
    pub job: String,
    /// `None`: unknown.
    pub class: Option<Class>,
    pub reason: String,
    /// The class rests on a rule of thumb.
    pub weak: bool,
    /// Every step that makes it a runner is a Rust test that may be portable.
    pub maybe_wasm: bool,
    pub crates: BTreeSet<String>,
    /// The job runs on a Linux runner, of either architecture: a guest (a Linux machine of the architecture of its node) could run
    /// its native programs.
    pub guest_possible: bool,
    pub os: String,
    /// Steps by class (`None`: unknown).
    pub steps: Vec<(Option<Class>, usize)>,
    /// `(step number from 1, command, why)`
    pub unknown: Vec<(usize, String, String)>,
    /// The verdict of the tool check for the job: whether every program has a tool.
    pub tools_ok: bool,
}

impl JobClass {
    pub fn class_name(&self) -> &'static str {
        self.class.map_or("unknown", Class::name)
    }
}

/// Jobs and steps per class, and what the classes mean for where the jobs can run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    /// Generator, builder, runner, publisher.
    pub jobs: [usize; 4],
    pub unknown_jobs: usize,
    pub steps: [usize; 4],
    pub unknown_steps: usize,
    /// Generators whose programs all have a tool of the store: WASM today.
    pub wasm_today: usize,
    /// Generators for which a tool is missing, native or not sure.
    pub generator_needs_tools: usize,
    /// Builders: WASM with a cross toolchain.
    pub cross_toolchain: usize,
    /// Runners of Rust tests that may be portable: the portability map decides.
    pub runner_maybe_wasm: usize,
    /// Runners of a native program that is not Rust tests.
    pub runner_native: usize,
    /// Runner jobs that a Linux guest could take.
    pub runner_guest_possible: usize,
    /// The other runner jobs: they need a native lockdown if they do not become WASM.
    pub runner_lockdown: usize,
    pub publisher: usize,
    /// Jobs whose class rests on a rule of thumb.
    pub weak_jobs: usize,
}

fn slot(class: Class) -> usize {
    class as usize
}

pub fn totals(jobs: &[JobClass]) -> Totals {
    let mut t = Totals::default();
    for job in jobs {
        match job.class {
            None => t.unknown_jobs += 1,
            Some(class) => {
                t.jobs[slot(class)] += 1;
                if job.weak {
                    t.weak_jobs += 1;
                }
                match class {
                    Class::Generator if job.tools_ok => t.wasm_today += 1,
                    Class::Generator => t.generator_needs_tools += 1,
                    Class::Builder => t.cross_toolchain += 1,
                    Class::Runner => {
                        if job.maybe_wasm {
                            t.runner_maybe_wasm += 1;
                        } else {
                            t.runner_native += 1;
                        }
                        if job.guest_possible {
                            t.runner_guest_possible += 1;
                        } else {
                            t.runner_lockdown += 1;
                        }
                    }
                    Class::Publisher => t.publisher += 1,
                }
            }
        }
        for (class, count) in &job.steps {
            match class {
                Some(class) => t.steps[slot(*class)] += count,
                None => t.unknown_steps += count,
            }
        }
    }
    t
}

impl Totals {
    pub fn text(&self) -> String {
        let jobs: Vec<String> = Class::ALL.iter().map(|c| format!("{} {}", self.jobs[slot(*c)], c.name())).collect();
        let steps: Vec<String> = Class::ALL.iter().map(|c| format!("{} {}", self.steps[slot(*c)], c.name())).collect();
        let mut lines = vec![
            format!("jobs   {}, {} unknown", jobs.join(", "), self.unknown_jobs),
            format!("steps  {}, {} unknown", steps.join(", "), self.unknown_steps),
            format!(
                "WASM today {} jobs (generators with every tool in the store; {} more generators lack a tool)",
                self.wasm_today, self.generator_needs_tools
            ),
            format!("cross toolchain {} jobs (builders: WASM with a cross toolchain)", self.cross_toolchain),
            format!(
                "runners {} jobs: {} run Rust tests that may be portable (the portability map decides), {} run something native; {} could use a Linux guest (a Linux runner), {} need a native lockdown if they stay native",
                self.jobs[slot(Class::Runner)],
                self.runner_maybe_wasm,
                self.runner_native,
                self.runner_guest_possible,
                self.runner_lockdown
            ),
            format!("publishers {} jobs (network and secrets opt-in)", self.publisher),
        ];
        if self.weak_jobs > 0 {
            lines.push(format!("{} jobs are classed by a rule of thumb (a script's own calls are not read)", self.weak_jobs));
        }
        lines.join("\n")
    }

    pub fn json(&self) -> Value {
        let by_class = |counts: &[usize; 4], unknown: usize| {
            let mut map = serde_json::Map::new();
            for class in Class::ALL {
                map.insert(class.name().to_string(), json!(counts[slot(class)]));
            }
            map.insert("unknown".to_string(), json!(unknown));
            Value::Object(map)
        };
        json!({
            "jobs": by_class(&self.jobs, self.unknown_jobs),
            "steps": by_class(&self.steps, self.unknown_steps),
            "wasm_today": self.wasm_today,
            "generator_needs_tools": self.generator_needs_tools,
            "cross_toolchain": self.cross_toolchain,
            "runner_maybe_wasm": self.runner_maybe_wasm,
            "runner_native": self.runner_native,
            "runner_guest_possible": self.runner_guest_possible,
            "runner_lockdown": self.runner_lockdown,
            "publisher": self.publisher,
            "weak_jobs": self.weak_jobs,
        })
    }
}

/// One line for each job, the unknown steps under it, and the totals.
pub fn text(jobs: &[JobClass], limit: usize) -> String {
    let mut lines = Vec::new();
    for job in jobs.iter().take(limit) {
        let mark = if job.weak { "~" } else { " " };
        let maybe = if job.maybe_wasm { " [maybe WASM]" } else { "" };
        lines.push(format!("{:<9}{mark} {:<34} {}{maybe}", job.class_name(), job.job, job.reason));
        if job.class.is_none() {
            for (step, text, why) in job.unknown.iter().skip(1).take(3) {
                lines.push(format!("{:>47}step {step}: {text}: {why}", ""));
            }
            if job.unknown.len() > 4 {
                lines.push(format!("{:>47}and {} more unknown steps", "", job.unknown.len() - 4));
            }
        }
    }
    if jobs.len() > limit {
        lines.push(format!("and {} more jobs (--all lists them)", jobs.len() - limit));
    }
    lines.push(String::new());
    lines.push(totals(jobs).text());
    lines.join("\n")
}

pub fn json_of(jobs: &[JobClass]) -> Value {
    let rows: Vec<Value> = jobs
        .iter()
        .map(|job| {
            let mut steps = serde_json::Map::new();
            for (class, count) in &job.steps {
                steps.insert(class.map_or("unknown", Class::name).to_string(), json!(count));
            }
            json!({
                "job": job.job,
                "class": job.class_name(),
                "reason": job.reason,
                "weak": job.weak,
                "maybe_wasm": job.maybe_wasm,
                "crates": job.crates,
                "os": job.os,
                "guest_possible": job.guest_possible,
                "tools_ok": job.tools_ok,
                "steps": steps,
                "unknown_steps": job.unknown.iter().map(|(step, text, why)| json!({"step": step, "text": text, "why": why})).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({"totals": totals(jobs).json(), "jobs": rows})
}

#[cfg(test)]
#[path = "step_class_test.rs"]
mod tests;
