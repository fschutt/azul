//! AzCI runs shell commands as CI jobs inside Wasmer (WASIX). A system program runs natively only when the person at the node put it on that node's own list, or approved the native line of the repository of its job, or in the built-in kvm self-test with its fixed argv.
//! Without arguments it opens a window; with arguments it is a command line.

/// What azci says on its error output, in every file of it: as plain text, like [`say`]. The name of a branch, a job or a file is in many of these
/// lines, and a stranger can have written it.
macro_rules! eprintln {
    ($($what:tt)*) => {
        ::std::eprintln!("{}", $crate::terminal::plain(&::std::format!($($what)*)))
    };
}

#[cfg(feature = "gui")]
mod gui;
// The keychain tests (window build) are the only users of this dev-dependency. The test build without the window names it here.
#[cfg(all(test, not(feature = "gui")))]
use azul_storage as _;
#[cfg(test)]
#[path = "action_bed_test.rs"]
mod action_bed;
mod action_check;
mod action_context;
mod action_fetch;
mod action_files;
mod action_js;
mod action_live;
mod action_meta;
mod action_tags;
mod advise;
pub mod approval;
mod as_data;
mod apt;
mod agent;
mod agentcfg;
mod cgroup;
mod credits;
mod jobhook;
mod ledger;
mod kvm;
mod mcp;
mod bench;
pub mod branches;
mod apt_index;
mod apt_library;
mod cache;
mod cache_cmd;
mod cache_db;
mod cache_goprog;
mod cache_encoding;
mod cache_helper;
mod cache_help;
mod cache_hits;
mod cache_http;
mod cache_meta;
mod cache_pull;
mod cache_pull_rust;
mod cache_pull_target;
mod cache_seed;
mod cache_step;
mod cache_store;
mod cache_signer;
pub mod cache_trust;
mod catalogue;
mod check;
pub mod clock;
mod artifact;
mod artifact_guard;
mod atoms;
mod compiled;
mod context_pack;
mod encoding;
pub mod end;
pub mod engine;
mod engine_cache;
pub mod engine_lock;
pub mod engine_embedded;
mod event;
mod expr;
mod export;
mod follow;
mod job_scripts;
mod help;
mod help_text;
mod forge;
#[cfg(test)]
#[path = "forge_bed_test.rs"]
mod forge_bed;
mod forge_source;
mod forge_status;
/// The one file that starts git, and the reader of its settings.
mod git;
/// What a settings file of git says, as data. The apps read the folders of other people with the same reader.
use azlin_foreign_folder::settings as git_config;
/// Repositories without the program: what is fetched, the files of a commit, and the packages that cargo takes from git.
mod git_files;
mod git_packages;
mod git_tree;
mod git_wire;
mod github;
mod ghwatch;
mod hook;
mod host_key;
mod host_panic;
#[cfg(feature = "install")]
pub mod install;
#[cfg(feature = "install")]
pub mod install_ask;
mod inventory;
mod person;
mod plan;
pub mod job;
mod job_run;
mod logs;
mod log_keep;
mod lanes;
mod lan;
mod bundled;
mod guest_ca;
mod dircache;
mod azci_approve;
mod azci_derive;
mod azci_generate;
pub mod azci_json;
pub mod door;
mod door_guest;
pub mod door_http;
pub mod door_log;
pub mod door_out;
pub mod door_own;
pub mod door_reach;
pub mod door_secrets;
mod github_api;
mod github_git;
mod github_graphql;
mod github_kept;
mod github_more;
mod github_releases;
mod github_search;
mod github_rights;
mod github_tracker;
mod github_runs;
mod zip_write;
mod docker_cli;
mod docker_image;
mod docker_run;
mod disk_guard;
mod disk_names;
mod ci_ask;
mod ci_box;
mod ci_cache;
mod ci_files;
mod ci_handover;
mod ci_hook_in;
mod ci_log;
mod ci_outputs;
mod ci_pages;
mod ci_ref;
mod ci_remote;
pub mod ci_run;
mod ci_secrets;
mod ci_vouch;
mod ci_watch;
mod https;
pub mod keeper;
mod keychain;
mod kept_places;
#[cfg(feature = "mesh")]
#[cfg_attr(feature = "gui", allow(dead_code))]
mod login_keychain;
mod location;
mod loopback;
mod lost;
#[allow(dead_code)]
pub mod lock_cases;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod lock_acts;
mod job_walls;
mod lock_linux;
mod lock_mac;
#[allow(dead_code)]
mod lock_tries;
pub mod lock_told;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod lock_try;
mod lock_windows;
mod retention;
pub mod refusal;
pub mod rights;
pub mod mesh;
pub mod job_memory;
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "a Mac runs it, and every system compiles it and runs its tests"))]
mod mac_ask;
pub mod mac_box;
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "a Mac runs it, and every system compiles it and runs its tests"))]
mod mac_compiler;
mod mac_files;
mod mac_job;
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "a Mac runs it, and every system compiles it and runs its tests"))]
mod mac_profile;
mod mac_room;
mod mac_shared;
mod mac_start;
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "a Mac runs it, and every system compiles it and runs its tests"))]
mod mac_try;
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "a Mac runs it, and every system compiles it and runs its tests"))]
mod mac_user;
mod metrics;
mod metrics_cmd;
mod metrics_flow;
#[cfg(target_os = "macos")]
mod metrics_mac;
mod metrics_proc;
mod metrics_report;
#[cfg(feature = "metrics-db")]
mod metrics_db;
mod native;
mod native_linux;
mod native_sent;
mod native_policy;
mod native_setup;
pub mod node;
mod ssh_kex;
pub mod environment;
mod args;
mod fsio;
pub mod file_worker;
mod artifact_files;
mod known_files;
mod textfmt;
#[cfg(test)]
mod scratch;
pub mod nodehome;
mod nodejs;
mod nodes;
mod offload;
mod compile_room;
mod own_box;
mod own_box_access;
mod own_box_program;
mod own_box_setup;
mod own_commit;
pub mod own_end;
pub mod own_jail;
mod own_lane;
mod own_leave;
pub mod own_limits;
pub mod own_size;
mod own_sources;
mod owner;
mod pack;
mod package;
mod landlock;
pub mod private;
mod process_id;
mod processor;
mod profile;
pub mod program_source;
mod python_reads;
mod question;
mod ready;
mod regress;
mod remote;
mod release_files;
pub mod replicate;
mod repo_steps;
mod replicate_schema;
pub mod runner;
mod runtime;
mod safe_tar;
mod said;
pub mod runs_view;
pub mod runs_answer;
pub mod rustc_cache;
mod rustc_flags;
mod rust_target;
mod cargo_git;
mod rustc_measure;
mod rustc_toolchain;
pub mod secrets;
// The research scheduler (`[sched] on`, off by default): `ci run` and the native lane call it only when the switch is on; parts
// of it wait for the hooks listed in DESIGN.md of the research (2026-12-19).
#[allow(dead_code)]
mod sched;
#[allow(dead_code)]
mod sched_admit;
#[allow(dead_code)]
mod sched_jobserver;
#[allow(dead_code)]
mod sched_psi;
#[allow(dead_code)]
mod sched_tag;
mod service;
mod services;
pub mod shell;
mod speculate;
mod split;
mod swallow;
mod system;
pub mod terminal;
mod verdict;
mod static_reading;
mod standing;
pub mod stats;
pub mod stats_cmd;
mod step_class;
mod step_look;
mod step_adapter;
mod step_place;
mod step_names;
mod step_plan;
mod step_read;
mod stepwise;
mod tag_wait;
pub mod tool_use;
mod tool_version;
mod trace_cmd;
mod tree_stream;
mod tools;
mod tools_list;
pub mod update;
#[cfg(feature = "mesh")]
mod update_host;
pub mod update_record;
mod upload_paths;
/// The settings of this machine that take a lock or a check away.
mod weaker;
mod workaround;
mod workaround_cmd;
mod workflow;
pub mod workflows_view;
mod yaml_read;

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_secrets::Zeroizing;
#[cfg(feature = "gui")]
use azlin_start_mode::Start;
use clock::seconds;
use job::{Code, Engine, Job, Spec, State, Status, Store};
use tool_use::Used;

/// More parallel jobs than this are capped.
const MOST_AT_ONCE: usize = 64;

/// Prints a line as plain text (escape sequences from a workflow or a job are dropped). A closed pipe (`azci files 3 | head`) is an ordinary end.
pub fn say(line: &str) {
    let _ = writeln!(io::stdout(), "{}", terminal::plain(line));
}

/// Prints a JSON document as a person reads it: two spaces for each level, one entry a line, the keys in their order. What follows a job (`run`, `wait`
/// and `watch`) prints one object a line instead.
pub fn say_json(value: &serde_json::Value) {
    say(&format!("{value:#}"));
}

#[cfg(feature = "gui")]
fn no_arguments(store: Store) -> u8 {
    match azlin_start_mode::decide_here(None) {
        Start::Window => gui::open(store),
        Start::HelpNoDisplay => say(&help::short_help(false)),
        _ => say(&help::short_help(true)),
    }
    0
}

/// `azci gui`: the window, whoever started it. Where no window can open: the one line that says why, and its exit code.
#[cfg(feature = "gui")]
fn gui_command(store: Store, rest: &[String]) -> Result<u8, String> {
    if let Some(extra) = rest.first() {
        return Err(format!("`azci gui` takes no arguments, not {extra:?}"));
    }
    if azlin_start_mode::decide_here(Some("gui")) == Start::WindowNoDisplay {
        eprintln!("AzCI: {}", azlin_start_mode::NO_DISPLAY);
        return Ok(azlin_start_mode::EXIT_NO_DISPLAY as u8);
    }
    gui::open(store);
    Ok(0)
}

#[cfg(not(feature = "gui"))]
fn gui_command(_: Store, _: &[String]) -> Result<u8, String> {
    Err("this build of azci has no window: it is built without the feature gui".to_string())
}

#[cfg(not(feature = "gui"))]
fn no_arguments(_: Store) -> u8 {
    say(&help::top_text());
    0
}

/// The folders that azci keeps its files in: the store and the node folder (the keys, the tool database, the compiled modules of
/// Wasmer), and the folder above the default node folder. The two are made when they are missing, and every refusal is told, one line
/// for each folder.
fn open_folders() -> Result<Store, String> {
    let root = Store::default_root()?;
    let node = nodehome::node_dir().ok();
    let above = nodehome::default_parent();
    let folders: Vec<&std::path::Path> = std::iter::once(root.as_path()).chain(node.as_deref()).collect();
    let parents: Vec<&std::path::Path> = above.as_deref().into_iter().collect();
    private::open_all(&folders, &parents)?;
    private::check_files(&native_linux::files_of(&root))?;
    Ok(Store { root })
}

/// `azci __store-check`: the same check as the start, for folders that are there, which it leaves as they are. A refusal is a line with its
/// chmod command, and the exit code is 1.
fn store_check() -> Result<u8, String> {
    let root = Store::default_root()?;
    let node = nodehome::node_dir().ok();
    let above = nodehome::default_parent();
    let folders: Vec<&std::path::Path> = std::iter::once(root.as_path()).chain(node.as_deref()).collect();
    let parents: Vec<&std::path::Path> = above.as_deref().into_iter().collect();
    match private::check_all(&folders, &parents).and_then(|()| private::check_files(&native_linux::files_of(&root))) {
        Ok(()) => Ok(0),
        Err(lines) => {
            say(&lines);
            Ok(1)
        }
    }
}

/// The exit code with which the listener asks for a new start: a part of it has a fault.
pub const STARTS_AGAIN: u8 = 75;
/// The same for the process above the listener.
pub static ASKS_FOR_A_START: [i32; 1] = [STARTS_AGAIN as i32];

/// Whether the first two words start a program that keeps running: the listener of the network and the watcher of a repository. One that no
/// service manager started gets a process above it that starts it again after a crash.
#[must_use]
pub fn keeps_running(first: Option<&std::ffi::OsStr>, second: Option<&std::ffi::OsStr>) -> bool {
    let word = |word: Option<&std::ffi::OsStr>| word.and_then(std::ffi::OsStr::to_str).unwrap_or_default().to_string();
    match word(first).as_str() {
        "__serve" | "__ci-watch" | "__alert" => true,
        "mesh" => word(second) == "serve",
        _ => false,
    }
}

pub fn command(args: &[String]) -> Result<u8, String> {
    // `azci help`, `azci help COMMAND`, `azci COMMAND --help`: the help comes before any folder is opened
    if let Some(answer) = help::requested(args) {
        say(&answer?);
        return Ok(0);
    }
    // a node that checks its folders for the program that is about to replace it: `azci.new __store-check`
    if args.first().map(String::as_str) == Some("__store-check") {
        return store_check();
    }
    // the first process of the box of a native job: it has no store
    if args.first().map(String::as_str) == Some(own_box::HOLD) {
        return own_box::hold(&args[1..]);
    }
    // the walls of that box, and the program that asks it for a step: they have none either
    match args.first().map(String::as_str) {
        Some(own_jail::WORD) => return own_jail::enter(&args[1..]),
        Some(own_jail::STEP) => return own_jail::step(&args[1..]),
        Some(own_box::TRY) => return own_box::try_here(),
        Some(mac_box::GUARD) => return mac_box::guard(&args[1..]),
        Some(mac_ask::WORD) => return mac_ask::command(&args[1..]),
        Some(mac_start::WORD) => return mac_start::command(&args[1..]),
        // `azci __lock-acts` runs inside a job's box and tries to get out of it, for example by opening a key of the person
        Some(lock_acts::WORD) => return lock_acts::command(&args[1..]),
        _ => {}
    }
    // a scheduled task of Windows: the program again, with what its file says
    if args.first().map(String::as_str) == Some(service::TASK) {
        return service::run_task(&args[1..]);
    }
    if let Some(way) = own_box_setup::asked(args) {
        return own_box_setup::command(way);
    }
    let given = &secrets::Given::take(args);
    let store = open_folders()?;
    // a job that ended while no azci was there to deliver its hook is delivered now, once
    if !args.first().is_some_and(|a| a.starts_with("__") || matches!(a.as_str(), "hook-run" | "help" | "-h" | "--help" | "-V" | "--version")) {
        jobhook::sweep_at_start(&store);
        retention::sweep_at_start(&store);
    }
    let (via, args) = nodes::take_via(args)?;
    let (nodes, args) = take_nodes(&args)?;
    let (network, args) = take_network(&args)?;
    if let Some(asked) = &network {
        mesh::check_selected(asked)?;
    }
    if let Some(done) = on_nodes(&store, &nodes, via, &args, given)? {
        return Ok(done);
    }
    let Some((name, rest)) = args.split_first() else {
        return Ok(no_arguments(store));
    };
    if let Some(line) = removed_word(name, rest) {
        return Err(line);
    }
    if matches!(name.as_str(), "run" | "job" | "mesh" | "__serve" | "__setup" | "__ci-job") {
        processor::itself()?;
    }
    match name.as_str() {
        "__setup" => {
            let wasmer = runner::announced(&store)?;
            say(&format!("Wasmer {} is at {}", runner::WASMER_VERSION, wasmer.display()));
        }
        "gui" => return gui_command(store.clone(), rest),
        "run" => return run_form(&store, rest, given),
        "mesh" | "join" | "leave" | "requests" | "accept" | "refuse" | "update" | "network" | "set" | "alert" | "__serve" | "__alert" | "__join" => return mesh::command(&store, name, rest),
        "node" if rest.first().is_some_and(|a| matches!(a.as_str(), "requests" | "accept" | "refuse" | "ask")) => return mesh::command(&store, name, rest),
        "node" => node::command(&store, rest)?,
        "install" if rest.iter().any(|a| a == "--ssh" || a == "--lan") => return mesh::verbs::install(&store, rest),
        "__install-service" => return mesh::install_listener(&store, rest),
        "uninstall" => return uninstall(&store, rest),
        "list" | "remove" => return mesh::verbs::command(&store, name, rest),
        "native" => native::command(&store, rest)?,
        mac_try::WORD => return mac_try::command(&store, rest),
        "kvm" => return kvm::command(&store, rest),
        "secret" => secrets::command(rest)?,
        "config" => return azci_approve::command(&store, rest),
        "tool" | "tools" => tools::command(rest)?,
        "inventory" => return inventory::command(rest),
        "advise" => return advise::command(rest),
        "context-pack" => return context_pack::command(rest),
        "export" => return export::command(rest),
        "check" => return check::command(rest),
        "__runs" => return runs_answer::command(&store),
        "__person" => return Ok(person::window::command()),
        "__ci-watch" => return ci_watch::serve(&store, rest),
        "plan" => return plan::command(&store, rest),
        "cache" => return cache_cmd::command(&store, rest),
        "credits" => return credits::command(rest),
        "forge" => return forge::command(&store, rest),
        "bench" => return bench::command(&store, rest),
        "metrics" => metrics_cmd::metrics(&store, rest)?,
        "workaround" | "workarounds" => return workaround_cmd::command(&store, rest),
        "explain" => return workaround_cmd::explain(&store, rest),
        "report" => return metrics_cmd::report(rest),
        "stats" => return stats_cmd::command(&store, rest),
        // what the cache of another machine calls over ssh: the request on stdin, the answer on stdout
        "__cache" => cache_cmd::serve_stdio(rest)?,
        lock_try::WORD => return lock_try::command(&store.root),
        "__facts" => say(plan::facts_text().trim_end()),
        // how many jobs are preparing or running here: `node update` asks before it replaces the program
        "__running" => say(&update::running_here(&store).to_string()),
        // what `run --node` calls on the node: on stdin the job's secrets, then its files
        // as a tar stream
        "__receive" => {
            let mut run = parse_run(rest)?;
            let secrets = Zeroizing::new(runner::read_stdin_start(run.secret_bytes)?);
            // the variables come over stdin as well: another account on this machine sees the command line in `ps`
            let mut spec = run.spec.clone();
            package::only_here(&spec.packages)?;
            spec.command = tool_use::received_command(&spec.command);
            spec.variables.extend(node::unpack_variables(&runner::read_stdin_start(run.var_bytes)?)?);
            // before a program or a file is looked for: who sends it, what it is, and which secrets came with it
            rights::admit(rights::Asked::By(rights::Origin::Ssh), &spec.command)?;
            rights::admit_secrets(&secrets)?;
            // a native step runs the program of this node's list outside the engine
            if native_linux::is_step(&spec.command) {
                // nobody has looked here which repository a job from another machine belongs to
                native_linux::Place::of(&store).allowed(&native_linux::Step::parse(&spec.command)?, None)?;
            } else {
                runner::find_wasmer(&store)?;
                match run.base {
                    BaseFrom::Sender => {}
                    BaseFrom::ThisMachine => spec.tools.extend(tool_use::fetch_for_job(&store, &[], &mut run.wanted)?),
                }
                tool_use::judge_handed(&store, &spec.tools)?;
            }
            let worker = file_worker::Worker::of(&store)?;
            let job = runner::start_from(&store, &spec, &secrets, rights::Origin::Ssh, |work| runner::unpack_stdin(worker, work))?;
            say(&job.code.to_string());
        }
        "status" if rest.is_empty() => list(&store, &agent::caller(), None),
        "status" if ci_run::run_of(&store, rest).is_some() => {
            say(&ci_run::status_text(&store, ci_run::run_of(&store, rest))?);
        }
        "status" => {
            let job = job_named(&store, rest)?;
            if let Some(text) = agent::poll_guard(&store, &agent::caller(), &job, clock::now_ms(), agent::Advice::Cli) {
                say(&text);
                return Ok(follow::STILL_RUNNING);
            }
            let folder = match job.work_removed() {
                Some(why) => format!("removed ({why})"),
                None => job.work().display().to_string(),
            };
            say(&format!(
                "job {}: {}\nengine: {}\ncommand: {}\nwork folder: {folder}",
                job.code,
                job.state().describe(),
                if own_lane::is_emulated(&job) { "native, emulated" } else { engine_label(&job) },
                job.spec().command
            ));
            if let Some(total) = follow::read_total(&job) {
                say(&format!("steps ended: {} of {total}", follow::read_steps(&job).len()));
            }
            if let Some(record) = remote::read(&job) {
                say(&format!("runs on: {}{}", record.node, record.job.map_or(String::new(), |code| format!(" (job {code} there)"))));
                if !record.note.is_empty() {
                    say(&format!("note: {}", record.note));
                }
                if let Some(late) = record.late {
                    say(&late.line(&record.node));
                }
                if let Some(how) = remote::box_says(&store, &job) {
                    say(&format!("the box says: {how}"));
                }
            }
        }
        // what `split --node` calls on a node
        "__wait" => {
            let job = job_named(&store, rest)?;
            let state = runner::wait(&job);
            say(&format!(
                "azci-step\t{}\t{}\t{}",
                state.status == Status::Passed,
                state.duration_ms(),
                ending(&state)
            ));
        }
        "__outputs" => {
            let back = profile::Back::parse(rest.get(1).map_or("", String::as_str));
            runner::pack_outputs(file_worker::Worker::of(&store)?, &job_named(&store, rest)?, &back)?;
        }
        // what a lost node is asked about the step it had
        "__state" => say(job_named(&store, rest)?.state().status.name()),
        "__has-tool" => {
            if tool_use::has(&store, &tool_named(rest)?) {
                say("yes");
            }
        }
        "__take-tool" => tool_use::take(&store, &tool_named(rest)?, io::stdin().lock())?,
        "__has-wasmer" => {
            if runtime::has(&store) {
                say("yes");
            }
        }
        "__take-wasmer" => {
            let digest = rest.first().ok_or("that is not a Wasmer")?;
            runtime::take(&store, digest, &rest[1..], io::stdin().lock())?;
        }
        "wait" => return follow::wait_command(&store, rest),
        "watch" if ci_run::run_of(&store, rest).is_some() => return ci_run::watch_run(&store, rest),
        #[cfg(feature = "mesh")]
        "watch" if rest.iter().any(|word| word == "--alerts") => return mesh::net::alert_net::follow(&store, rest),
        "watch" => return follow::watch_command(&store, rest),
        "skill" => follow::skill("skill", rest)?,
        "install" if rest.first().is_some_and(|a| a == "claude") => {
            eprintln!("AzCI: `azci install claude` is the same as `azci skill claude`.");
            follow::install(rest)?
        }
        "mcp" => return mcp::command(&store, rest),
        "hooks" => return jobhook::command(&store, rest),
        "watch-github" => return ghwatch::command(&store, rest),
        "__watch-github" => return ghwatch::process(&store, rest),
        "hook-run" => return jobhook::hook_run(&store, rest),
        "logs" => return logs::command(&store, rest),
        "artifacts" => return ci_outputs::command(&store, rest),
        "log" => return Err("there is no command \"log\". Did you mean azci logs? azci logs CODE [-f] [--tail N] [--since 10m] [--timestamps]".to_string()),
        "cancel" if ci_run::run_of(&store, rest).is_some() => {
            let run = ci_run::run_of(&store, rest).ok_or("which run?")?;
            let stopped = ci_run::cancel_run(&store, run)?;
            say(&format!("run {run} stopped: {stopped} jobs"));
        }
        "cancel" if rest.iter().any(|a| a.starts_with(tag_wait::TAGS)) => {
            let left = tag_wait::leave(&store, &runner::checkout_root()?, rest)?;
            say(&format!("left as they are: {}", left.into_iter().collect::<Vec<_>>().join(", ")));
        }
        "cancel" => {
            let job = job_named(&store, rest)?;
            let state = runner::cancel(&job)?;
            say(&format!("job {}: {}", job.code, state.describe()));
        }
        "files" => {
            for file in job_named(&store, rest)?.files() {
                say(&format!("{:>10}  {}", file.bytes, file.path));
            }
        }
        "get" => get(&store, rest)?,
        "split" => return split_steps(&store, rest, given),
        "trace" => return trace_cmd::command(&store, rest),
        "job" => return job_run::command(&store, rest),
        "regress" => return regress::command(&store, rest),
        ci_box::VERB => ci_box::supervise(&store, &job_named(&store, rest)?)?,
        "__supervise" => runner::supervise(&store, &job_named(&store, rest)?)?,
        "__remote" => remote::follow(&store, &job_named(&store, rest)?)?,
        "-V" | "--version" => say(&format!("azci {}", update::build())),
        other => return Err(format!("unknown command {other:?}, see `azci help`")),
    }
    Ok(0)
}

fn job_named(store: &Store, args: &[String]) -> Result<Job, String> {
    let name = args.first().ok_or("which job? (its code, see `azci status`)")?;
    store.job_named(name)
}

fn tool_named(args: &[String]) -> Result<Used, String> {
    let used = args.first().and_then(|text| Used::parse(text));
    used.ok_or_else(|| "that is not a tool".to_string())
}

/// Whose bash and coreutils a received job runs from.
enum BaseFrom {
    /// The sender put them into the store of this machine and names them, each with `--tool-file`.
    Sender,
    /// This machine takes the ones of its own azci: the smoke job of an install has no sender with a store.
    ThisMachine,
}

/// What `run` was asked for.
struct Run {
    spec: Spec,
    /// `--arch`: the processor that a native command is for.
    arch: workflow::Arch,
    /// `--tool NAME`
    tools: Vec<String>,
    wanted: secrets::Wanted,
    /// `--secret-bytes N`, of `__receive` only: so much of stdin is the job's secrets.
    secret_bytes: usize,
    /// `--var-bytes N`, of `__receive` only: so much of stdin, after the secrets, is the job's variables.
    var_bytes: usize,
    /// `--own-base`, of `__receive` only: whose bash and coreutils the job runs from.
    base: BaseFrom,
    /// `--json`: print the estimate as one JSON line, not the code.
    json: bool,
    /// `--and-wait`: wait for the job and print the answer of `wait`.
    and_wait: bool,
    /// `--attach`: show the log until the job ends and exit with its exit code.
    attach: bool,
    /// `--out DIR`, of a job on a member of the mesh: the files the job wrote are copied there too.
    out: Option<PathBuf>,
    /// `--timeout T`, of `--and-wait`.
    timeout: Option<Duration>,
    /// `--on-finish`, `--on-fail`, `--on-any`, `--then-resume`: what is done when the job ends.
    hooks: jobhook::Hooks,
    /// `--job-timeout T`: the job is stopped after this long, and its hook gets the event `timeout`.
    job_timeout: Option<Duration>,
    /// `--check-every`, `--wake-after`, `--keepalive-every`, `--force-keepalive`, `--max-resumes`.
    timers: jobhook::Timers,
    /// `--resume-run NAME`: the run that is woken by the `resume-command` of `[agent]`.
    resume_run: Option<String>,
    /// `--native`: bash of this machine runs the command in this folder (`own_lane.rs`).
    native: bool,
}

/// `[--use FILE.webc] [--tool NAME] [--engine E] [SECRETS] -- <command>`
fn parse_run(args: &[String]) -> Result<Run, String> {
    const USAGE: &str = "usage: azci run [--native] [--arch x64|arm64] [--use FILE.webc] [--tool NAME] [--engine E] \
                         [--secret NAME]... [--repo R] [--env ENV] [--store NAME] [--json] [--and-wait [--timeout T] | --attach] [--out DIR] \
                         [--on-finish A] [--on-fail A] [--on-any A] [--on-check A] [--then-resume] [--job-timeout T] \
                         [--check-every T] [--wake-after T] [--keepalive-every T] [--force-keepalive] [--max-resumes N] [--resume-run NAME] -- '<command>'";
    let mut spec = Spec::default();
    let mut tools = Vec::new();
    let mut wanted = secrets::Wanted::default();
    let mut secret_bytes = 0;
    let mut var_bytes = 0;
    let mut base = BaseFrom::Sender;
    let (mut json, mut and_wait, mut attach, mut timeout, mut out) = (false, false, false, None, None);
    let (mut native, mut arch) = (false, None);
    let mut flags = jobhook::Flags::default();
    let mut args = args.iter();
    loop {
        match args.next().map(String::as_str) {
            Some("--use") => spec.packages.push(package::Package::named(args.next().ok_or(USAGE)?)?),
            Some("--engine") => spec.engine = Engine::parse(args.next().ok_or(USAGE)?)?,
            Some("--secret-bytes") => {
                secret_bytes = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n <= secrets::LARGEST_PACK)
                    .ok_or(USAGE)?;
            }
            Some("--var-bytes") => {
                var_bytes = args.next().and_then(|n| n.parse().ok()).filter(|n| *n <= secrets::LARGEST_PACK).ok_or(USAGE)?;
            }
            Some("--memory-mb") => spec.memory_mb = Some(args.next().and_then(|n| n.parse().ok()).ok_or(USAGE)?),
            Some("--outputs") => spec.outputs = true,
            Some("--json") => json = true,
            Some("--and-wait") => and_wait = true,
            Some("--native") => native = true,
            Some("--arch") => {
                let word = args.next().ok_or(USAGE)?;
                arch = Some(plan::arch_of(word).ok_or_else(|| format!("--arch takes x64 or arm64, not {word:?}"))?);
            }
            Some("--attach") => attach = true,
            Some("--out") => out = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            Some("--timeout") => {
                let (time, note) = follow::parse_timeout(args.next().ok_or(USAGE)?)?;
                timeout = Some(time);
                if let Some(note) = note {
                    eprintln!("AzCI: {note}");
                }
            }
            Some(flag) if flags.take(flag, &mut args, USAGE)? => {}
            Some("--tool") => tools.push(args.next().ok_or(USAGE)?.clone()),
            // of `__receive` only: the sender has put the file here
            Some("--tool-file") => {
                let used = args.next().and_then(|text| Used::parse(text));
                spec.tools.push(used.ok_or(USAGE)?);
            }
            Some("--own-base") => base = BaseFrom::ThisMachine,
            Some("--var") => {
                let (name, value) = args
                    .next()
                    .filter(|pair| !pair.contains(char::is_control))
                    .and_then(|pair| pair.split_once('='))
                    .ok_or(USAGE)?;
                spec.variables.push((name.to_string(), value.to_string()));
            }
            Some("--") => break,
            Some(flag) if wanted.take(flag, &mut args)? => {}
            _ => return Err(USAGE.to_string()),
        }
    }
    spec.command = own_lane::command_of(&args.cloned().collect::<Vec<_>>());
    if spec.command.trim().is_empty() {
        return Err(USAGE.to_string());
    }
    // `--var AZCI_MEMORY=8G` is a setting of the job: from here on it is a number
    spec.memory_mb = job_memory::taken(&mut spec.variables)?.or(spec.memory_mb);
    if arch.is_some() && !native && !native_linux::is_step(&spec.command) {
        return Err("--arch names the processor of a command that runs natively (--native, @linux): a job in WASM is the same on every processor".to_string());
    }
    if let Some(sentence) = kvm::refusal(&spec.command, kvm::probe) {
        return Err(sentence);
    }
    Ok(Run { spec, tools, wanted, secret_bytes, var_bytes, base, json, and_wait, attach, out, timeout, hooks: flags.hooks, job_timeout: flags.job_timeout, timers: flags.timers, resume_run: flags.resume_run, native, arch: arch.unwrap_or_else(plan::this_arch) })
}

/// The values in these packs of secrets, longest first: what a record of the numbers must not hold.
fn hidden_in(packs: &[Zeroizing<Vec<u8>>]) -> Vec<String> {
    let mut hidden: Vec<String> = packs
        .iter()
        .filter_map(|pack| secrets::unpack(pack).ok())
        .flat_map(|values| secrets::hidden(&values))
        .collect();
    hidden.sort_by_key(|h| std::cmp::Reverse(h.len()));
    hidden.dedup();
    hidden
}

/// The secrets of a job on this machine, or on the `machine` it goes to, ready to be handed to it. `line` is the command that gets them, as a person reads it.
fn secrets_of(wanted: &secrets::Wanted, line: &str, machine: Option<&str>) -> Result<Zeroizing<Vec<u8>>, String> {
    let folder = std::env::current_dir().map_err(|e| format!("the folder of this run: {e}"))?;
    let wanted = &secrets::Wanted { purpose: secrets::For::Command { line: line.to_string(), folder }, ..wanted.clone() };
    let values = machine.map_or_else(|| secrets::for_here(wanted), |machine| secrets::for_machine(wanted, machine))?;
    Ok(Zeroizing::new(secrets::pack(&values)))
}

/// What `azci run` takes as its first word: the CI files of an event or of a workflow file.
fn is_ci_form(word: &str) -> bool {
    word.starts_with("ci:") || word.ends_with(".yml") || word.ends_with(".yaml")
}

const RUN_FORMS: &str = "azci run takes a command after `--` (azci run -- 'cargo test') or the CI files of an event or of a file (azci run ci:push, azci run .github/workflows/ci.yml)";

/// `azci run`: a command after `--`, or the CI files of an event (`ci:push`) or of a workflow file; with `--on-push` every new
/// commit of the remote runs the files of the event as it arrives.
fn run_form(store: &Store, args: &[String], given: &secrets::Given) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        // a hook of git names its repository to every git below it: a native run finds the one of its folder instead
        _ if args.iter().take_while(|a| *a != "--").any(|a| a == "--native") && own_lane::names_a_repository() => own_lane::again_without_a_named_repository(),
        Some(first) if is_ci_form(first) && args.iter().any(|a| a == "--on-push") => {
            let rest: Vec<String> = args.iter().filter(|a| *a != "--on-push").cloned().collect();
            ci_watch::command(store, &rest)
        }
        Some(first) if is_ci_form(first) => ci_run::run_command(store, args, given),
        Some(first) if !first.starts_with('-') => Err(RUN_FORMS.to_string()),
        _ => run(store, args, None, given),
    }
}

/// `azci run`, here or (with `node`) on a member of the mesh, where the job is a job of this machine that follows the job there.
fn run(store: &Store, args: &[String], goes: Option<remote::Goes>, given: &secrets::Given) -> Result<u8, String> {
    let node = goes.map(|goes| goes.node);
    let mut run = parse_run(args)?;
    run.wanted.given = given.clone();
    let caller = agent::caller();
    // what is wished for the end of the job is checked before anything starts
    if run.and_wait && (!run.hooks.is_empty() || !run.timers.is_empty()) {
        return Err("--and-wait answers now and a hook answers when the job has ended: use one of them".to_string());
    }
    if run.attach && (run.and_wait || run.json) {
        return Err("--attach shows the log and exits with the exit code of the job: it does not go with --and-wait or --json".to_string());
    }
    if run.out.is_some() && node.is_none() {
        return Err("--out is for a job on a member of the mesh (--node NAME): the files of a job here are in its work folder".to_string());
    }
    if let Some(out) = &run.out {
        step_place::named_results(out).map_err(|why| format!("--out {why}"))?;
    }
    if node.is_some() {
        package::only_here(&run.spec.packages)?;
    }
    if node.is_none() && run.arch != plan::this_arch() {
        return Err(format!("the command is for {}, and this machine is {}. {}: --node any picks one", plan::arch_name(run.arch), plan::arch_name(plan::this_arch()), processor::who_has(store, run.arch)));
    }
    // a native step on this machine is judged before a job is made: the answer names the line to type
    if node.is_none() && native_linux::is_step(&run.spec.command) {
        let repo = native_policy::repo_of_remote(&runner::checkout_root()?);
        native_linux::Place::of(store).allowed(&native_linux::Step::parse(&run.spec.command)?, repo.as_deref())?;
    }
    let here = std::env::current_dir().map_err(|e| format!("this folder: {e}"))?;
    if run.native {
        if run.out.is_some() {
            return Err("--out copies the files of a job in WASM: the files that a native command writes stay where it ran".to_string());
        }
        if !run.wanted.names.is_empty() || !run.tools.is_empty() || !run.spec.packages.is_empty() || native_linux::is_step(&run.spec.command) {
            return Err("--native runs the command with the programs of this machine and without secrets: --secret, --tool, --use and @linux are not for it".to_string());
        }
    }
    // the other machine asks all of it again; here it says at once what is missing
    let native = if run.native { Some(own_lane::admitted(&store.root, &here)?) } else { None };
    let question = match (&native, node) {
        (Some(of), Some(_)) => Some(native_sent::question(store, of, run.arch, &run.spec.command)?),
        (Some(_) | None, _) => None,
    };
    let (config, config_notes) = agentcfg::Config::load(&store.root);
    for note in &config_notes {
        eprintln!("AzCI: {note}");
    }
    let config = jobhook::config_with_env_run(&config, run.resume_run.as_deref())?;
    let planned = jobhook::intent_for(&run.hooks, caller.session(), run.job_timeout, &here, &run.timers, &config)?;
    for note in planned.iter().flat_map(|p| &p.notes) {
        eprintln!("AzCI: {note}");
    }
    let intent = planned.map(|p| p.intent);
    if node.is_none() && !run.native && !native_linux::is_step(&run.spec.command) {
        runner::announced(store)?;
    }
    let checkout = runner::checkout_root()?;
    if !(run.native && node.is_some()) {
        github::add(&mut run.spec.variables, &checkout);
    }
    if !run.native {
        run.spec.tools.extend(tool_use::fetch_for_job(store, &run.tools, &mut run.wanted)?);
    }
    // a job on another machine is the runner of that name; its secrets travel sealed to a key made for this one job
    let secrets = secrets_of(&run.wanted, &run.spec.command, node)?;
    let copy = |work: &Path| runner::copy_checkout(file_worker::Worker::of(store)?, &checkout, work);
    let job = match goes {
        None if run.native => {
            let job = runner::prepare(store, &run.spec, rights::Asked::By(rights::Origin::Here), |_| Ok(()))?;
            own_lane::note_command(&job, &here)?;
            runner::note_origin(&job, "local")?;
            runner::note_repo(&job, &here)?;
            job
        }
        None => {
            let job = runner::prepare(store, &run.spec, rights::Asked::By(rights::Origin::Here), copy)?;
            runner::note_origin(&job, "local")?;
            runner::note_repo(&job, &checkout)?;
            job
        }
        Some(goes) => {
            let job = remote::prepare(store, goes, &run.spec, run.out.as_deref(), &checkout)?;
            if let Some(question) = &question {
                native_sent::note_question(&job, question).map_err(|why| runner::failed(&job, why))?;
            }
            job
        }
    };
    // the wish is in the job folder, flushed, before the job starts
    if let Some(intent) = &intent {
        jobhook::write_intent(store, &job, intent)?;
    }
    match node {
        None => runner::launch(store, &job, &secrets)?,
        Some(_) => remote::launch(store, &job, &secrets)?,
    }
    if intent.is_some() {
        jobhook::spawn_supervisor(store, &job)?;
    }
    let real = jobhook::Real::new(&store.root);
    let cx = jobhook::Cx { store, effects: &real, hook_timeout: jobhook::HOOK_TIMEOUT, config: &config };
    // the fast path: whatever way this function is left, a job that has ended is delivered; the process of `hook-run` is the guarantee
    let _guard = intent.as_ref().map(|_| jobhook::Guard::new(&cx, job.clone()));
    // the hint says "end your turn, azci restarts this session": not when nobody will
    if intent.as_ref().is_none_or(|i| i.resume != agentcfg::Resume::Nobody) {
        if let Some(hint) = agent::hint_once(store, &caller, clock::now_ms()) {
            eprintln!("{hint}");
        }
    }
    if let Some(note) = intent.as_ref().and_then(|i| i.wake_note(job.code)) {
        eprintln!("{note}");
    }
    if run.and_wait {
        return Ok(follow::and_wait(store, job, run.json, run.timeout));
    }
    if run.attach {
        return attach(&job);
    }
    if run.json {
        let slots = if node.is_some() { 1 } else { plan::slots_here() };
        say(&follow::estimate(store, &job, node.unwrap_or("here"), slots).json());
    } else {
        // the code alone on stdout, so that CODE=$(azci run ...) holds it; what a person reads goes to stderr
        say(&job.code.to_string());
    }
    Ok(0)
}

/// `run --attach`: the log of the job as it grows, then the exit code of the job.
fn attach(job: &Job) -> Result<u8, String> {
    let options = logs::Options { follow: true, tail: None, since_ms: None, timestamps: false };
    logs::show(job, &options, &mut terminal::log_out()).map_err(|e| format!("logs: {e}"))?;
    Ok(exit_code(&job.state()))
}

/// Takes `-n NAME` and `--network NAME` out of the arguments of `azci run` (not out of the command after `--`): the network that the
/// jobs run in. The other commands keep their own `--network` (`plan`, `check`) and their own short flags.
fn take_network(args: &[String]) -> Result<(Option<String>, Vec<String>), String> {
    let mut args = args.to_vec();
    if args.first().is_none_or(|a| a != "run") {
        return Ok((None, args));
    }
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let Some(at) = args[..end].iter().position(|a| a == "-n" || a == "--network") else {
        return Ok((None, args));
    };
    if at + 1 >= end {
        return Err("-n needs the name of a network: azci run -n office -- 'cargo test'".to_string());
    }
    let name = args.remove(at + 1);
    args.remove(at);
    Ok((Some(name), args))
}

/// The words that other words have taken over: each answers one line that names what to type.
fn removed_word(name: &str, rest: &[String]) -> Option<String> {
    let first = rest.first().map(String::as_str);
    let line = match (name, first) {
        ("setup", _) => "azci setup is not a command: Wasmer arrives from the tool store by itself when the first job needs it",
        ("install", first) if first != Some("claude") && !rest.iter().any(|a| a == "--ssh" || a == "--lan") => {
            "azci install puts azci on another machine (azci install --ssh USER@HOST --key FILE); the service of this machine starts with azci network create NAME or azci join NAME"
        }
        ("ci", Some("run")) => "azci ci run is azci run ci:push (azci run FILE.yml for one file)",
        ("ci", Some("watch")) => "azci ci watch is azci run ci:push --on-push (azci uninstall --watcher takes it away)",
        ("ci", Some("status")) => "azci ci status is azci status [CODE]",
        ("ci", Some("cancel")) => "azci ci cancel is azci cancel CODE",
        ("ci", _) => "azci ci is azci run ci:push, azci status CODE, azci watch CODE and azci cancel CODE",
        ("remove", _) if rest.iter().any(|a| a == "--service") => "azci remove --service is azci uninstall",
        _ => return None,
    };
    Some(line.to_string())
}

/// `azci uninstall [--watcher [ci:push|ci:pr] [--remote NAME]] [--json] [--firewall MODE]`: the service of this machine goes with the
/// rule of its port in the firewall; with `--watcher` the service that runs every new commit of a remote goes.
fn uninstall(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = args.iter().any(|a| a == "--json");
    if let Some(at) = args.iter().position(|a| a == "--watcher") {
        args.remove(at);
        args.push("--remove".to_string());
        return ci_watch::command(store, &args);
    }
    args.retain(|a| a != "--json");
    mesh::remove_listener(store, json_out, &args)
}

/// Takes every `--node <name>` (also `--server` and `--runner`; `secret` has its own `--runner`) out of the arguments
/// (not out of the command after `--`).
fn take_nodes(args: &[String]) -> Result<(Vec<String>, Vec<String>), String> {
    let mut args = args.to_vec();
    let mut nodes = Vec::new();
    let runner_is_node = args.first().is_none_or(|a| a != "secret");
    loop {
        let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
        let named = |a: &String| a == "--node" || a == "--server" || (runner_is_node && a == "--runner");
        let Some(at) = args[..end].iter().position(named) else {
            return Ok((nodes, args));
        };
        if at + 1 >= end {
            return Err("--node needs a name".to_string());
        }
        nodes.push(args.remove(at + 1));
        args.remove(at);
    }
}

/// The verb on the node that `--node` names, whatever kind of node it is. `None` when no node is named or the node is this machine.
fn on_nodes(store: &Store, names: &[String], via: Option<nodes::Via>, args: &[String], given: &secrets::Given) -> Result<Option<u8>, String> {
    if names.is_empty() {
        return match via {
            Some(_) => Err("--via goes with --node".to_string()),
            None => Ok(None),
        };
    }
    if args.first().is_some_and(|a| a == "split") {
        return split_over_nodes(store, names, &args[1..], given).map(Some);
    }
    let [name] = names else {
        return Err("only split takes several --node".to_string());
    };
    if name == nodes::ANY && args.first().is_some_and(|a| a == "run") {
        return match via {
            Some(_) => Err("--node any asks the members of the network: --via is for one node with a name".to_string()),
            None => run_anywhere(store, &args[1..], given).map(Some),
        };
    }
    let picked = nodes::pick(name, nodes::resolve(store, name)?, via)?;
    if args.first().is_some_and(|a| a == "run") && args.get(1).is_some_and(|a| is_ci_form(a)) {
        // the jobs of a run go to that machine only; without --node they go to every member of the network
        let node = match &picked {
            nodes::Resolved::Here => "here".to_string(),
            nodes::Resolved::Mesh(name) => name.clone(),
            _ => return Err(format!("{name} is no member of the network: the jobs of ci:EVENT and of a workflow file go to members (azci join on that machine)")),
        };
        let mut args = args[1..].to_vec();
        args.extend(["--node".to_string(), node]);
        return run_form(store, &args, given).map(Some);
    }
    match picked {
        nodes::Resolved::Here => Ok(None),
        nodes::Resolved::Ssh(node) => on_node(store, &node, args, given).map(Some),
        other => nodes::on_other(store, &other, args, given),
    }
}

/// `azci run --node any`: the scheduler picks this machine or a member of the network, and the job starts there.
fn run_anywhere(store: &Store, args: &[String], given: &secrets::Given) -> Result<u8, String> {
    // the jobs of a workflow run go to every machine of the network without --node too
    if args.first().is_some_and(|a| is_ci_form(a)) {
        return run_form(store, args, given);
    }
    let mut run = parse_run(args)?;
    run.wanted.given = given.clone();
    // the tools add the secrets that they read
    tool_use::fetch_for_job(store, &run.tools, &mut run.wanted)?;
    let command = &run.spec.command;
    let mut here = plan::local_report();
    let job = if run.native { plan::PlanJob::in_a_box(command, run.arch) } else { plan::PlanJob::in_wasm(command, run.arch) };
    if run.native {
        match own_box::possible(&store.root) {
            Ok(()) => here.native = true,
            Err(why) => here.state = plan::State::Refuses(why.to_string()),
        }
    }
    if run.out.is_some() {
        here.state = plan::State::Refuses("--out copies the files of a job on another machine".to_string());
    } else if let Err(why) = rights::admit(rights::Asked::By(rights::Origin::Here), command) {
        here.state = plan::State::Refuses(why.to_string());
    }
    let mut nodes = vec![here];
    for (name, report) in plan::members_of(store) {
        let Some(report) = report else {
            eprintln!("AzCI: {} does not answer", terminal::plain(&name));
            continue;
        };
        let takes = member_takes(&name, &report, &run);
        nodes.push(for_the_command(report, takes, run.native));
    }
    let (at, why) = plan::best(&job, &nodes).map_err(|why| format!("no machine takes the job:\n  {}", terminal::plain(&why.join("\n  "))))?;
    eprintln!("AzCI: on {}: {}", terminal::plain(&nodes[at].name), terminal::plain(&why));
    if at == 0 {
        return crate::run(store, args, None, given);
    }
    // the member after it, should this one be full or gone when the job comes
    let node = nodes.swap_remove(at).name;
    nodes.remove(0);
    let next = plan::best(&job, &nodes).ok().map(|(next, _)| nodes[next].name.as_str());
    crate::run(store, args, Some(remote::Goes { node: &node, next }), given)
}

/// A member as the command of one `azci run --node any` sees it. `takes`: what the member says to this command. Its yes to a native command holds
/// for this command only. The report of a member never says `native` by itself: the plan of a workflow reads it too, and a yes to a single command
/// is none to the native steps of a workflow job.
pub(crate) fn for_the_command(mut report: plan::NodeReport, takes: Result<(), refusal::Refusal>, native: bool) -> plan::NodeReport {
    if report.state != plan::State::Open {
        return report;
    }
    match takes {
        Err(why) => report.state = plan::State::Refuses(why.to_string()),
        Ok(()) if !report.full.is_empty() => report.state = plan::State::Refuses(report.full.clone()),
        Ok(()) => report.native = native,
    }
    report
}

/// Whether a member takes the command with its secrets, as far as this machine knows: the member decides again.
fn member_takes(name: &str, report: &plan::NodeReport, run: &Run) -> Result<(), refusal::Refusal> {
    let kinds = rights::kinds_of(&run.spec.command);
    if run.native { report.takes.takes_native(&kinds) } else { report.takes.takes(&kinds) }?;
    let denied = rights::of_machine(name)?.denied(run.wanted.names.iter().map(String::as_str));
    denied.into_iter().next().map_or(Ok(()), |(_, why)| Err(why))
}

fn on_node(store: &Store, node: &node::Node, args: &[String], given: &secrets::Given) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        Some("run") => {
            let mut run = parse_run(&args[1..])?;
            run.wanted.given = given.clone();
            if run.json || run.and_wait || run.attach || run.out.is_some() {
                return Err("--json, --and-wait, --attach and --out are for a job on this machine or on a member of the mesh: on an ssh node `azci run` prints the code, and `azci wait CODE --node NAME` waits".to_string());
            }
            run.spec.tools.extend(tool_use::fetch_for_job(store, &run.tools, &mut run.wanted)?);
            // unsealed here: the node needs no key. Before anything is sent: a node that may not see them gets no job
            let secrets = secrets_of(&run.wanted, &run.spec.command, Some(&node.name))?;
            update::refresh(store, node);
            tool_use::give(node, store, &run.spec.tools)?;
            let code = node::run(node, &run.spec, &secrets, file_worker::Worker::of(store)?).map_err(|why| update::after_failure(store, &node.name, why))?;
            say(&code);
        }
        Some("get") => say(&node::get(node, &args[1..])?.display().to_string()),
        Some("status" | "wait" | "logs" | "files" | "cancel" | "metrics") => return node::forward(node, args),
        _ => return Err("--node goes with run, status, wait, logs, files, get or cancel".to_string()),
    }
    Ok(0)
}

/// The first line of a command, short enough for a table.
fn short(command: &str) -> String {
    textfmt::first_line(command, 60)
}

/// The table of the jobs, the newest first; with `node`, the jobs that run on that member of the mesh.
fn list(store: &Store, caller: &agent::Caller, node: Option<&str>) {
    list_jobs(store, caller, node);
    if node.is_none() {
        if let Some(line) = kept_places::full_line(store) {
            say(&line);
        }
        if let Some(line) = mesh::listener_status(store, caller.is_agent()) {
            say(&line);
        }
        if let Some(line) = mesh::network_status() {
            say(&line);
        }
        for line in ci_run::going_lines(store) {
            say(&line);
        }
    }
}

fn list_jobs(store: &Store, caller: &agent::Caller, node: Option<&str>) {
    let mut jobs = store.jobs();
    if let Some(node) = node {
        jobs.retain(|job| remote::node_of(job).as_deref() == Some(node));
    }
    if jobs.is_empty() {
        say(&node.map_or("no jobs yet".to_string(), |node| format!("no jobs of this machine run on {node}")));
        return;
    }
    // an agent pays for every line: the jobs that run, then the newest, and a line that says how many are left
    let left = if caller.is_agent() {
        let (shown, left) = agent::pick_jobs(jobs);
        jobs = shown;
        left
    } else {
        0
    };
    say("job           status          time  engine             command");
    for job in jobs {
        let state = job.state();
        let spec = job.spec();
        say(&format!(
            "{:<12}  {:<10}  {:>8}  {:<17}  {}",
            job.code,
            state.status.name(),
            seconds(state.duration_ms()),
            runs_with(&job),
            short(&spec.command)
        ));
    }
    if left > 0 {
        say(&format!("... and {left} older (azci status CODE shows one)"));
    }
    let (config, _notes) = agentcfg::Config::load(&store.root);
    if let Some(line) = ghwatch::status_line(store, &config, clock::now_ms()) {
        say(&line);
    }
}

/// What runs a job: the engine of Wasmer, `native` for the programs of this machine, or `github-watch` for a watch of a GitHub run, which runs
/// nothing in an engine.
fn engine_label(job: &Job) -> &'static str {
    if ghwatch::is_watch(job) {
        "github-watch"
    } else if own_lane::is_native(job) || native_linux::is_step(&job.spec().command) {
        "native"
    } else {
        job.spec().engine.name()
    }
}

/// The column of the table that says what runs a job: the member of the mesh it runs on, or the engine.
fn runs_with(job: &Job) -> String {
    let emulated = if own_lane::is_emulated(job) { ", emulated" } else { "" };
    remote::node_of(job).map_or_else(|| format!("{}{emulated}", engine_label(job)), |node| format!("on {node}{emulated}"))
}

fn exit_code(state: &State) -> u8 {
    match state.status {
        Status::Passed => 0,
        Status::Failed => state
            .exit
            .and_then(|c| u8::try_from(c).ok())
            .filter(|c| *c != 0)
            .unwrap_or(1),
        Status::Partly => end::LEFT_OUT_EXIT,
        Status::Cancelled => end::CANCELLED_EXIT,
        Status::Lost => 1,
        // it has not ended: whoever asks for its exit code has none to go by
        Status::Preparing | Status::Running => 1,
    }
}

fn get(store: &Store, args: &[String]) -> Result<(), String> {
    let job = job_named(store, args)?;
    let path = args.get(1).ok_or("usage: azci get CODE <path> [dest]")?;
    let from = job.file(path)?;
    // `-`: to stdout (`get --node` reads it from there)
    if args.get(2).is_some_and(|d| d == "-") {
        let mut file = fs::File::open(&from).map_err(|e| e.to_string())?;
        io::copy(&mut file, &mut io::stdout()).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let mut to = PathBuf::from(args.get(2).map_or(".", String::as_str));
    if to.is_dir() {
        to.push(from.file_name().ok_or("the file has no name")?);
    }
    step_place::copy_to(&from, &to)?;
    say(&to.display().to_string());
    Ok(())
}

/// How a step ended, in the splitter's table.
fn ending(state: &State) -> String {
    match (state.status, state.exit) {
        (Status::Failed, Some(code)) => format!("failed (exit {code})"),
        (status, _) => status.name().to_string(),
    }
}

/// `split <steps.txt> --node A --node B ...`, and a split with native steps. With zero nodes
/// the WASM steps run on this machine. What the steps write comes into one job here, and
/// the native steps run in its folder afterwards.
fn split_over_nodes(store: &Store, names: &[String], args: &[String], given: &secrets::Given) -> Result<u8, String> {
    const USAGE: &str = "usage: azci split <steps.txt> --node A [--node B]... | --node all \
                         [-j N] [--use FILE.webc] [--engine E] [--secret NAME]... [--repo R] \
                         [--env ENV] [--store NAME] [--metrics-to PLACES]";
    let mut wanted = secrets::Wanted { given: given.clone(), ..secrets::Wanted::default() };
    let mut file = None;
    let mut metrics_to: Option<String> = None;
    let mut each = 1;
    let mut like = Spec::default();
    let mut tool_names = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-j" => {
                let count = args.next().and_then(|n| n.parse::<usize>().ok());
                each = count.filter(|n| *n > 0).ok_or(USAGE)?.min(MOST_AT_ONCE);
            }
            "--use" => like.packages.push(package::Package::named(args.next().ok_or(USAGE)?)?),
            "--tool" => tool_names.push(args.next().ok_or(USAGE)?.clone()),
            "--engine" => like.engine = Engine::parse(args.next().ok_or(USAGE)?)?,
            "--metrics-to" => metrics_to = Some(args.next().ok_or(USAGE)?.clone()),
            flag if wanted.take(flag, &mut args)? => {}
            _ if file.is_none() && !arg.starts_with('-') => file = Some(arg),
            _ => return Err(USAGE.to_string()),
        }
    }
    let file = file.ok_or(USAGE)?;
    let text = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let steps = split::parse_steps(&text);
    if steps.is_empty() {
        return Err(format!("{file} has no steps"));
    }
    let names = if names.iter().any(|n| n == "all") {
        let all = node::names(store);
        if all.is_empty() {
            return Err("there are no nodes yet\nNext: azci install --ssh USER@HOST --key FILE".to_string());
        }
        all
    } else {
        names.to_vec()
    };
    // `here` is this machine, which is what a split with no node uses
    let (here, names): (Vec<String>, Vec<String>) = names.into_iter().partition(|n| n == "here");
    if !here.is_empty() && !names.is_empty() {
        return Err("`here` and other nodes together are not supported by split yet: name the nodes, or none".to_string());
    }
    if !names.is_empty() {
        package::only_here(&like.packages)?;
    }
    // a `@linux` step is a job like the others: the node that lists its program runs it
    let is_native = |line: &str| {
        let command = profile::parse(line).command;
        native::parse_step(&command).is_some() && !native_linux::is_step(&command)
    };
    let has_linux = steps.iter().any(|step| native_linux::is_step(&profile::parse(step).command));
    let has_guest = steps.iter().any(|step| kvm::wants_device(&profile::parse(step).command));
    let wasm: Vec<String> = steps.iter().filter(|s| !is_native(s)).cloned().collect();
    let mut nodes: Vec<node::Node> = Vec::new();
    for name in &names {
        nodes.push(nodes::ssh_of(store, name)?);
    }
    // the steps that run on this machine; a node judges its own
    for step in steps.iter().filter(|step| names.is_empty() || is_native(step)) {
        rights::admit(rights::Asked::By(rights::Origin::Here), &profile::parse(step).command)?;
    }
    let checkout = runner::checkout_root()?;
    github::add(&mut like.variables, &checkout);
    like.tools = tool_use::fetch_for_job(store, &tool_names, &mut wanted)?;
    let known = known_files::Known::of(&checkout)?;
    let repo = native_policy::repo_of_remote(&checkout);
    // what the steps write comes into the work folder of one job here
    let place = if names.is_empty() {
        "this machine".to_string()
    } else {
        names.join(", ")
    };
    let record = Spec {
        command: format!("split over {place}"),
        ..Spec::default()
    };
    let result = runner::prepare(store, &record, rights::Asked::Judged, |work| runner::copy_checkout(file_worker::Worker::of(store)?, &checkout, work))?;
    let results = result.work();
    if names.is_empty() {
        runner::announced(store)?;
    }
    // the secrets of each runner are asked for once; the numbers of the run must not hold any of them
    let mut packs = Vec::new();
    if names.is_empty() {
        packs.push(secrets_of(&wanted, &format!("azci split {file}"), None)?);
    }
    for node in &nodes {
        packs.push(secrets_of(&wanted, &format!("azci split {file}"), Some(&node.name))?);
    }
    let recorder = metrics_cmd::start(store, Some(&checkout), metrics_to.as_deref(), hidden_in(&packs))?;
    // the number of a step is its place in the file; the native steps are not measured
    let file_steps: Vec<usize> = (0..steps.len()).filter(|i| !is_native(&steps[*i])).collect();
    if let Some(recorder) = &recorder {
        for index in &file_steps {
            recorder.event(metrics_flow::ORIGIN, index + 1, metrics::Kind::Queued, 0);
        }
    }
    let watch = || recorder.as_ref().map(|recorder| mesh::Watch { recorder, file_steps: &file_steps });
    let mut packs = packs.into_iter();
    let mut runners: Vec<Box<dyn mesh::Runner + '_>> = Vec::new();
    if names.is_empty() {
        runners.push(Box::new(mesh::Here {
            store,
            like: &like,
            secrets: packs.next().ok_or("no secrets for this machine")?,
            checkout: &checkout,
            results: &results,
            native_linux: repo.as_deref().map(|repo| native_linux::names_for(&store.root, repo)).unwrap_or_default(),
            kvm: kvm::probe().usable,
            watch: watch(),
        }));
    }
    for node in nodes {
        let secrets = packs.next().ok_or("no secrets for a node")?;
        // what the node lists and whether it has /dev/kvm is asked once, for a file that has a `@linux` step or a guest
        let facts = if has_linux || has_guest { node::facts(&node) } else { None };
        let listed = facts.as_deref().map(native_linux::names_in_facts).unwrap_or_default();
        let kvm = facts.as_deref().is_some_and(kvm::yes_in_facts);
        runners.push(Box::new(mesh::OverSsh {
            store,
            node,
            like: &like,
            secrets,
            checkout: &checkout,
            known: &known,
            results: &results,
            before: OnceLock::new(),
            has: std::sync::Mutex::new(Vec::new()),
            native_linux: listed,
            kvm,
            watch: watch(),
        }));
    }
    say(&format!(
        "{} steps on {place}, {each} at a time on each; job {} collects what they write",
        steps.len(),
        result.code
    ));
    let mut state = State::new(Status::Running);
    state.started_ms = clock::now_ms();
    let began = Instant::now();
    let mut ended = 0;
    let mut lost = Vec::new();
    let stop = AtomicBool::new(false);
    let outcomes = thread::scope(|scope| {
        if let Some(recorder) = &recorder {
            let (stop, transport) = (&stop, metrics_flow::Mesh { store });
            scope.spawn(move || recorder.pump(&transport, stop, &thread::sleep));
        }
        let in_wasm = mesh::spread(&runners, each, &wasm, |event| match event {
            mesh::Event::Done { step, runner, outcome } => {
                ended += 1;
                say(&format!(
                    "[{ended}/{}] {} after {} on {runner}: {}",
                    steps.len(),
                    outcome.ending,
                    seconds(outcome.millis),
                    short(&wasm[*step])
                ));
            }
            mesh::Event::Chosen { step, runner } => {
                if let Some(recorder) = &recorder {
                    recorder.event(runner, file_steps[*step] + 1, metrics::Kind::Chosen, 0);
                }
            }
            mesh::Event::Lost { step, runner, what } => say(&format!(
                "node {runner} is gone ({what}); another node takes: {}",
                short(&wasm[*step])
            )),
            mesh::Event::Why { runner, why } => {
                let line = format!("node {runner} was lost: {why}");
                say(&line);
                node::note_lost(store, runner, why);
                lost.push(line);
            }
        });
        let built = in_wasm.iter().all(|o| o.passed);
        let mut in_wasm = in_wasm.into_iter();
        let mut outcomes = Vec::new();
        // in the order of the file; the native ones run now, one at a time
        let mut native_ran = 0;
        for step in &steps {
            if !is_native(step) {
                outcomes.extend(in_wasm.next());
                continue;
            }
            native_ran += 1;
            let log = result.dir.join(format!("native-{native_ran}.log"));
            let ran = if built {
                let command = profile::parse(step).command;
                native::run(store, &command, repo.as_deref(), &results, &log, &mut |line| say(line), || say("waiting for step to run"))
            } else {
                Err("not run: an earlier step failed".to_string())
            };
            let outcome = ran.unwrap_or_else(|why| split::Outcome {
                job: None,
                passed: false,
                millis: 0,
                ending: why,
            });
            match fs::read(&log) {
                // drop: whoever read the output is gone, and the steps go on
                Ok(text) => drop(terminal::log_out().write_all(&text)),
                Err(why) if why.kind() == io::ErrorKind::NotFound => {}
                Err(why) => say(&crate::fsio::io_error(&log, &why)),
            }
            say(&format!("native: {}: {}", outcome.ending, short(step)));
            outcomes.push(outcome);
        }
        stop.store(true, Ordering::SeqCst);
        outcomes
    });
    let wall_ms = began.elapsed().as_millis() as u64;
    let passed = outcomes.iter().all(|o| o.passed);
    state.status = if passed { Status::Passed } else { Status::Failed };
    state.exit = Some(i32::from(!passed));
    state.ended_ms = clock::now_ms();
    result.write_state(&state).map_err(|e| e.to_string())?;
    say(&split::report(&steps, &outcomes, wall_ms, runners.len() * each));
    for line in &lost {
        say(line);
    }
    if let Some(recorder) = &recorder {
        metrics_cmd::finish(recorder);
    }
    say(&format!("what the steps wrote: azci files {}", result.code));
    Ok(u8::from(!passed))
}

/// The splitter's steps as detached jobs.
struct Detached<'a> {
    store: &'a Store,
    checkout: PathBuf,
    /// Packages and engine of every step.
    like: Spec,
    /// The secrets every step gets.
    secrets: Zeroizing<Vec<u8>>,
    /// Where the numbers of the steps go, and which step each job is.
    recorder: Option<&'a metrics_flow::Recorder>,
    started: usize,
    steps_of: std::collections::BTreeMap<Code, usize>,
}

impl split::Jobs for Detached<'_> {
    fn start(&mut self, command: &str) -> Result<Code, String> {
        let spec = Spec { command: command.to_string(), ..self.like.clone() };
        // the splitter starts the steps in the order of the file, one call for each
        self.started += 1;
        let code = runner::start_in(self.store, &spec, &self.secrets, rights::Origin::Here, Some(&self.checkout), |work| {
            runner::copy_checkout(file_worker::Worker::of(self.store)?, &self.checkout, work)
        })
        .map(|job| job.code)?;
        if let Some(recorder) = self.recorder {
            recorder.bind(metrics_flow::LOCAL, code.value(), self.started);
            self.steps_of.insert(code, self.started);
        }
        Ok(code)
    }

    fn poll(&mut self, code: Code) -> Option<split::Outcome> {
        let state = match self.store.job(code) {
            Ok(job) => job.state(),
            Err(_) => State::new(Status::Lost),
        };
        let outcome = state.status.is_final().then(|| split::Outcome {
            job: Some(code),
            passed: state.status == Status::Passed,
            millis: state.duration_ms(),
            ending: ending(&state),
        });
        if outcome.is_some() && self.steps_of.remove(&code).is_some() {
            if let Some(recorder) = self.recorder {
                recorder.ended(metrics_flow::LOCAL, code.value());
            }
        }
        outcome
    }

    fn pause(&mut self) {
        thread::sleep(Duration::from_millis(50));
    }
}

fn split_steps(store: &Store, args: &[String], given: &secrets::Given) -> Result<u8, String> {
    const USAGE: &str = "usage: azci split [--speculate] <steps.txt> [-j N] [--use FILE.webc] \
                         [--engine E] [--secret NAME]... [--repo R] [--env ENV] [--store NAME] \
                         [--metrics-to PLACES]";
    let mut wanted = secrets::Wanted { given: given.clone(), ..secrets::Wanted::default() };
    let mut file = None;
    let mut metrics_to: Option<String> = None;
    let mut speculative = false;
    let mut at_once = None;
    let mut like = Spec::default();
    let mut tool_names = Vec::new();
    let all = args;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-j" => {
                let count = args.next().and_then(|n| n.parse::<usize>().ok());
                at_once = Some(count.filter(|n| *n > 0).ok_or(USAGE)?);
            }
            "--speculate" => speculative = true,
            "--metrics-to" => metrics_to = Some(args.next().ok_or(USAGE)?.clone()),
            "--use" => like.packages.push(package::Package::named(args.next().ok_or(USAGE)?)?),
            "--tool" => tool_names.push(args.next().ok_or(USAGE)?.clone()),
            "--engine" => like.engine = Engine::parse(args.next().ok_or(USAGE)?)?,
            flag if wanted.take(flag, &mut args)? => {}
            _ if file.is_none() => file = Some(arg),
            _ => return Err(USAGE.to_string()),
        }
    }
    if at_once.is_some_and(|n| n > MOST_AT_ONCE) {
        eprintln!("AzCI: -j is capped at {MOST_AT_ONCE}");
    }
    let file = file.ok_or(USAGE)?;
    let text = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let steps = split::parse_steps(&text);
    if steps.is_empty() {
        return Err(format!("{file} has no steps"));
    }
    // a line that starts with `@` is a native step or says what it needs
    if steps.iter().any(|s| s.starts_with('@')) {
        if speculative {
            return Err("--speculate does not take lines that start with @".to_string());
        }
        // the native steps need what the others wrote, in one folder
        return split_over_nodes(store, &[], all, given);
    }
    // a speculative step is traced, so it gets no secrets
    if speculative && wanted != secrets::Wanted::default() {
        return Err("--speculate does not pass secrets yet".to_string());
    }
    // speculating, every step starts at once
    let cpus = thread::available_parallelism().map_or(4, usize::from);
    let at_once = at_once
        .unwrap_or(if speculative { steps.len() } else { cpus })
        .min(MOST_AT_ONCE);
    let wasmer = runner::announced(store)?;
    let checkout = runner::checkout_root()?;
    github::add(&mut like.variables, &checkout);
    like.tools = tool_use::fetch_for_job(store, &tool_names, &mut wanted)?;
    say(&format!("{} steps, at most {at_once} at a time", steps.len()));
    runner::warm_up(store, &*engine::select_for(like.engine, &like.tools, wasmer)?, &like)?;
    if speculative {
        let passed = speculate::run(store, &checkout, &steps, &like, at_once)?;
        return Ok(u8::from(!passed));
    }
    let secrets = secrets_of(&wanted, &format!("azci split {file}"), None)?;
    let recorder = metrics_cmd::start(store, Some(&checkout), metrics_to.as_deref(), hidden_in(std::slice::from_ref(&secrets)))?;
    if let Some(recorder) = &recorder {
        recorder.queued(steps.len());
    }
    let began = Instant::now();
    let mut jobs = Detached {
        store,
        checkout,
        like,
        secrets,
        recorder: recorder.as_ref(),
        started: 0,
        steps_of: std::collections::BTreeMap::new(),
    };
    let mut ended = 0;
    let stop = AtomicBool::new(false);
    let outcomes = thread::scope(|scope| {
        if let Some(recorder) = &recorder {
            let (stop, transport) = (&stop, metrics_flow::Mesh { store });
            scope.spawn(move || recorder.pump(&transport, stop, &thread::sleep));
        }
        let outcomes = split::schedule(&mut jobs, &steps, at_once, |step, outcome| {
            ended += 1;
            say(&format!(
                "[{ended}/{}] {} after {}: {}",
                steps.len(),
                outcome.ending,
                seconds(outcome.millis),
                short(&steps[step])
            ));
        });
        stop.store(true, Ordering::SeqCst);
        outcomes
    });
    let wall_ms = began.elapsed().as_millis() as u64;
    say(&split::report(&steps, &outcomes, wall_ms, at_once));
    if let Some(recorder) = &recorder {
        metrics_cmd::finish(recorder);
    }
    Ok(u8::from(outcomes.iter().any(|o| !o.passed)))
}

#[cfg(test)]
#[path = "programs_test.rs"]
mod programs_tests;

#[cfg(test)]
#[path = "get_test.rs"]
mod get_tests;
