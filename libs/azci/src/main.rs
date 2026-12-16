//! AzCI runs shell commands as CI jobs inside Wasmer (WASIX), never natively.
//! Without arguments it opens a window; with arguments it is a command line.

#[cfg(feature = "gui")]
mod gui;
// The keychain tests (window build) are the only users of this dev-dependency. The test build without the window names it here.
#[cfg(all(test, not(feature = "gui")))]
use azul_storage as _;
mod advise;
mod apt;
mod agent;
mod agentcfg;
mod jobhook;
mod kvm;
mod mcp;
mod bench;
mod apt_index;
mod cache;
mod cache_cmd;
mod cache_db;
mod cache_encoding;
mod cache_help;
mod cache_hits;
mod cache_http;
mod cache_meta;
mod cache_store;
mod cache_trust;
mod catalogue;
mod check;
mod artifact;
mod artifact_guard;
mod atoms;
mod compiled;
mod context_pack;
mod encoding;
mod engine;
mod engine_embedded;
mod event;
mod expr;
mod export;
mod follow;
mod help;
mod forge;
mod github;
mod ghwatch;
mod hook;
mod inventory;
mod plan;
mod job;
mod job_run;
mod logs;
mod lanes;
#[cfg(feature = "lan")]
mod lan;
mod bundled;
mod dircache;
mod ci_cache;
mod ci_files;
mod ci_run;
mod ci_watch;
mod https;
mod keychain;
mod location;
mod lost;
mod mesh;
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
mod node;
mod nodehome;
mod nodes;
mod offload;
mod pack;
#[cfg(feature = "gui")]
mod password_vault;
mod profile;
mod ready;
mod regress;
mod remote;
mod replicate;
mod runner;
mod runtime;
mod rustc_cache;
mod rustc_flags;
mod rustc_measure;
mod rustc_toolchain;
mod secrets;
mod service;
mod shell;
mod speculate;
mod split;
mod system;
mod verdict;
mod static_reading;
mod step_class;
mod stepwise;
mod tool_use;
mod trace_cmd;
mod tools;
mod update;
mod workaround;
mod workaround_cmd;
mod workflow;

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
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
use job::{seconds, Code, Engine, Job, Spec, State, Status, Store};
use tool_use::Used;

const HELP: &str = "azci runs shell commands as CI jobs inside Wasmer (WASIX).

  azci                               in a terminal: the short help; with no terminal (a double click, a launcher): the window
  azci gui                           open the window (it needs a display)
  azci setup                         get Wasmer from the tool store now; any command that
                                     needs it does so by itself
  azci run [--use PKG] [--tool NAME] [--engine E] [SECRETS] -- '<cmd>'
                                     copy the git checkout, start a job, print its code
                                     (like abc-defg-hij: the code alone on stdout, so that
                                     CODE=$(azci run ...) works; the rest goes to stderr).
                                     A job finds CI, GITHUB_REPOSITORY, GITHUB_SHA,
                                     GITHUB_REF, GITHUB_ENV and GITHUB_OUTPUT as on GitHub.
                                     --tool NAME adds a program of the tool store (also
                                     with split); a patched one is named before it runs.
                                     cargo and rustc also get HOME=/tmp, a 32 MiB stack and the
                                     places of cargo and rustc (CARGO, RUSTC, RUSTC_SYSROOT)
                                     With --store, a tool also gets the variables it reads
                                     from that store, such as GH_TOKEN for gh
                                     A single program that the store has compiled for this
                                     machine and for the Wasmer of the store (run and job
                                     say so on the log) is put in the cache of Wasmer
                                     before the job starts, so that it is not compiled here
  azci status [CODE]                 all jobs, or one
  azci run --json ...                prints one JSON line at once instead of the code: id (the code, a string), state,
                                     node, how many jobs run ahead of it, the estimate in minutes
  azci run --and-wait [--timeout T] ...
                                     for a short job: starts it, waits (2 minutes unless T says more)
                                     and prints the answer of `wait`
  azci run --attach ...              starts the job, shows its log until it ends and exits with its exit code
  azci run --node NAME [--out DIR] ...
                                     the job runs on a member of the mesh (an ssh node prints the code the node gave it): the
                                     code is the one of a job of this machine, `status`, `wait`, `logs -f`, `cancel`, `files` and
                                     `get` take it with no --node, and the files the job wrote are in its work folder (also in DIR)
  azci wait <job>... [--any|--all] [--timeout T] [--json]
                                     prints nothing until the answer: one line, and for a failed job
                                     the failed step, its exit code, the last 20 lines of its log and
                                     the command for the whole log. Exit 10: still running, call it
                                     again. Start it as a background command; never loop on `status`
  azci watch [<job>...] [--json]     one short line for each change (queued, started, step N done,
                                     failed, finished), the id first. Start it as a background
                                     command (the Monitor tool of Claude Code); never loop on `status`
  azci watch ... --hook COMMAND [--allow cancel]
                                     COMMAND hears of a failed or finished job (one JSON object on
                                     its stdin, the log is untrusted data) and answers with one
                                     ({\"say\": \"a line\", \"cancel\": [jobs]}); read-only unless
                                     --allow cancel
  azci skill claude [--to FILE]      the text of the skill that tells an agent how to use these (`install claude` is
                                     the old word for it and still works)
  azci run ... --on-finish A --on-fail A --on-any A --job-timeout T    what azci does when the job ends: A is resume
                                     (restart the Claude session that started it), notify or exec:<script>.
                                     --then-resume is --on-finish resume --on-fail resume. A lost, cancelled or
                                     timed-out job counts as failed unless --on-any says otherwise
                                     --on-check A --check-every T: azci looks at the job itself every T (default 10m, 0 never; no tokens)
                                     and does A or runs the script hooks/on-check. --wake-after T wakes the session
                                     at T even when the job runs. --max-resumes N (default 3, the wake at the end
                                     is one). --keepalive-every T keeps the cache of the parked session warm: azci
                                     says what it costs, and refuses it when it does not pay (--force-keepalive)
                                     resume = mini-cc in [agent] of ci.toml wakes a run of mini-cc with
                                     `mini-cc send RUN TEXT` instead of claude; RUN is MINI_CC_RUN, else
                                     --resume-run NAME, else mini-cc-run in [agent] (none of them: refused)
  azci hooks trust <script>          let a script of a repository (.azci/hooks/on-finish ...) run; `hooks pending`,
                                     `hooks config` shows [agent] of ci.toml
  azci watch-github RUN|URL [--repo OWNER/REPO] [--json] [--check-every T] [--then-resume ...]
                                     watches one GitHub Actions run as a job: one conditional call every T (default
                                     10m, from 1m to 1h; [agent] check_every), at most 30 an hour for a watch and
                                     [agent] watch_looks_per_hour (120) for all of them, none while GitHub says under
                                     500 calls are left. RUN is digits only; URL is exactly
                                     https://github.com/OWNER/REPO/actions/runs/NUMBER. `wait` answers when the run ends
  azci mcp [--tools]                 the tools azci_run, azci_wait, azci_logs, azci_cancel and azci_watch_github for an agent,
                                     on stdin and stdout (claude mcp add azci -- azci mcp)
  azci logs CODE [-f] [--tail N] [--since 10m] [--timestamps]
                                     a job's output: all of it, or the last N lines, or the lines of the
                                     last 10 minutes; -f follows it until the job ends
  azci cancel CODE                   stop a job
  azci files CODE                    the files of a job's work folder, also while it runs
  azci get CODE <path> [dest]        copy one file out
  azci split <steps.txt> [-j N] [--use PKG] [--engine E] [SECRETS]
                                     one command per line, run as parallel jobs
  azci split --speculate <steps.txt> the same, with the result of a serial run: every step
                                     starts at once, and one that missed an earlier
                                     step's write runs again

  azci job <file.yml> <job> [--assume JOB=DIR]... [--collect DIR] [--native] [--cell VALUE] [--unknown run|skip]
                                     [--keep-going] [--json] [--use PKG] [--tool NAME] [--engine E] [--metrics-to PLACE]
                                     [--forge NODE]
                                     the steps of one job of a workflow. The jobs it waits for are
                                     assumed, not run; an artifact of such a job is taken from DIR/<name>;
                                     a step that publishes is never run. The result is not passed when
                                     something was assumed or left out. --native: on a CI runner, in this folder.
                                     When the steps came across workarounds, a record of them is made (here,
                                     or in PLACE) that `azci explain <run>` reads. --forge NODE: the whole job
                                     on the runner of a forge node (see `azci forge`), natively, as GitHub
                                     would run it; the files and the report come back into --collect and
                                     --json-to. A job that names a secret, a step that publishes, or assumed
                                     files over 20 MB stay where they are, and the message says which rule

  azci forge add github:owner/name [--name N] [--branch B] [--workflow FILE] [--calls-per-hour N] [--parallel N]
                                     a repository of GitHub as a node: its runners run one command at a
                                     time. The credential is the login of `gh`; AzCI never reads it and
                                     counts its own calls (1000 an hour for a node, 4 runs in flight)
  azci forge run <node> <ref> <runner> '<command>' [--artifacts 'globs'] [--codegen] [--lineage NAME]
                                     start the command of remote.yml on a runner; prints the run id
  azci forge status|wait|log|download|delete <node> ...
                                     one look, wait ONCE (every 60 s, exit 0 passed, 1 failed, 2 no answer),
                                     the log, the files, remove a run or a branch; `azci forge ls` the nodes
  azci trace record <steps.txt> --out DIR [--overhead] [--use PKG] [--tool NAME] [--engine E]
                                     run the steps one after the other in one guest folder and
                                     keep, per step, the files it read, wrote, listed and asked about
  azci trace replay <DIR> [-j N] [--ahead N] [--ignore TEXT]... [--json]
                                     offline: the schedule of the recorded steps if every step
                                     started early, the reruns it needs, the minutes it saves
  azci trace static <steps.txt> [--times DIR] [-j N] [--ahead N] [--ignore TEXT]... [--json]
                                     the same from the scripts alone, nothing run; with --times
                                     the seconds of an earlier record, and the reading against its trace

  azci regress run [--engine W] [--stock W] [--candidate W] [--case ID]... [--strict] [--json]
                                     our own cases (regress/cases) against each Wasmer given: one matrix,
                                     ok / REGRESSION / DROPPABLE / STILL-NEEDED / SKIP, exit 1 on a REGRESSION
  azci regress tools [--engine W] [--case ID]...
                                     the tool smokes against baseline.toml: what moved (hash, time)
  azci regress baseline --update --yes [--case ID]...
                                     the only way to change baseline.toml
  azci regress list                  the cases, what they guard

  azci split <steps.txt> --node A --node B [-j N]
                                     the steps over several nodes (--node all: every
                                     node), N at a time on each; what they write comes
                                     back into one local job

  A step `@macos <program> [args]` in that file runs natively on this Mac, after the
  steps without `@`: a program those built or the checkout has.
  azci native allow macos            let this Mac run such steps (off until then)
  azci native forbid macos

  azci kvm test [--json] [--keep]    does this machine run a virtual machine with KVM? It reads /dev/kvm, the
                                     CPU flags and the groups, and boots a 512-byte sector with
                                     qemu-system-x86_64 when that is installed (10 seconds at most, the files
                                     are removed again, exit 1 when it did not boot). A command that needs
                                     /dev/kvm is not run in WebAssembly: `check` and `plan` say so, and a node
                                     takes such a job when its nodes file says kvm = true
  azci kvm setup --print [--user NAME]
  azci kvm teardown --print [--user NAME]
                                     the lines that make a user for a node, and take it away; azci prints
                                     them and runs none

  azci inventory <file.yml> [--json] [--all]
                                     what a GitHub workflow file uses: jobs after the
                                     matrices, the longest chain of needs, steps, which
                                     programs its run lines start, which actions, how many
                                     cargo commands; nothing is run

  azci advise [<file.yml>|<folder>]... [--json] [--rules]
                                     what the workflow files and the Cargo.toml files of a folder
                                     leave on the table (no timeout, no cache, incremental builds
                                     on, a cdylib next to an rlib, an unpinned action, ...), each
                                     with the change that answers it; no model, no network, no run,
                                     no file is changed. The rules are from experience: measure a
                                     change with one run before and one after

  azci context-pack [<folder>] [--max-bytes N] [--out FILE]
                                     the text files of a folder as one text, the same bytes for the
                                     same files, its size, its tokens (model output) and its sha384;
                                     secrets, binaries and big files are left out and counted;
                                     nothing is sent anywhere

  azci export <file.yml> --dir D --job ID... [--unknown run|skip]
                                     the steps of these jobs (Linux cells) as scripts below D,
                                     one for each step and one for each job, and D/steps.txt
                                     with a line for each job; nothing is run

  azci check [file.yml ... | ci:<event>] [--json] [--manifest tools.json]
            [--event NAME] [--input name=value]...
                                     can these CI files run here? With no argument it is
                                     ci:push: every file of .github/workflows that a push
                                     to this branch starts (its on: and branch filters; a
                                     filter on changed files is assumed to match). ci:pr is
                                     a pull request, ci:schedule, ci:dispatch and the other
                                     events a file names work the same. Each job gets one
                                     verdict: ready for the WASM lane, needs a store tool,
                                     needs a native node, or GitHub-only. Every blocker
                                     names its step, the exact command or uses: action, why
                                     it blocks and what fixes it. An apt-get install is read
                                     per package from the package indexes of the image (kept
                                     next to the tool cache; offline, the table
                                     apt-packages.toml is used and the output says so). The
                                     tool list is the live tool store (the first line says
                                     which list and how many tools), else the local cache;
                                     --manifest <file> names one instead. The tools the jobs
                                     need that the store lacks are listed at the end. Exit
                                     0, or 3 when a job cannot run anywhere. --observed
                                     <file> (the programs a run started, one on a line)
                                     compares that with the reading; with --write-lock
                                     <file> it writes the tool lock of that run. --no-called
                                     leaves out the workflows a job calls. --event NAME and
                                     --input name=value (once for each input) judge one named
                                     file for that run, for example --event workflow_dispatch
                                     --input run_mode=deploy; a job or step whose if is false
                                     for the run is left out, and the report says how many.

  azci ci run [ci:push | ci:pr | ci:<event> | file.yml ...] [--ref REF] [--parallel N]
              [--no-cache] [--dry] [--json] [--manifest tools.json]
                                     run the CI files that an event starts, as jobs of this
                                     machine (default ci:push). Every job whose needs are
                                     done starts at the same time, up to the free slots
                                     (--parallel N sets them); each is a job of its own with
                                     its own code, and what a job uploads goes to the jobs
                                     that need it. A job that publishes, reads what only
                                     GitHub has, needs a tool the store lacks or a machine of
                                     another system is not run, and the summary at the end
                                     says why. --ref REF runs the files as they are at that
                                     branch, tag or commit. --dry shows the plan only (with
                                     --json as a document): for
                                     each job the node, the slot and what the caches are
                                     expected to give. Each job line shows what the caches
                                     gave it: tools of the store, compiled modules and the
                                     directory caches of actions/cache. A job that passed
                                     earlier on the node with the same workflow, the same
                                     files, tools and engine is not started again: the line
                                     says unchanged since run CODE. The files are those the
                                     job reads: the checkout, or the paths of its
                                     sparse-checkout, or none when it takes no checkout. A job
                                     that publishes or deploys always runs. --no-cache runs every job and
                                     restores no directory cache. A job goes to the node that
                                     holds a directory cache for it, else to the one that ran
                                     it last, else to any free node. Exit 0, or 1 when a job
                                     failed, or 3 when a job could not run

  azci ci watch [ci:push | ci:pr] [--remote origin] [--every 60] [--parallel N]
                [--manifest tools.json] [--once | --remove]
                                     run every new commit of the remote as it arrives. It
                                     installs a service of your user for itself (a systemd
                                     unit, a launchd agent or a scheduled task), says in one
                                     line what it installed and how to remove it, and opens
                                     no port: it asks the remote with git ls-remote every 60
                                     seconds, runs ci:push for a new commit of a branch or
                                     ci:pr for a new commit of a pull request, and stops the
                                     run of the earlier commit of the same ref. The commits
                                     that are there when it starts are not run. --once
                                     looks once; --remove takes the service away
  azci ci status [CODE]              the runs of ci run, or the jobs of one run
  azci ci cancel CODE                stop a run and the jobs it started

  azci plan [file.yml] [--network none|fake:<file.toml>] [--costs file.toml]
            [--explain] [--json] [--all] [--steps]
            [--event NAME] [--input name=value]...
                                     where would each job of the workflow go if it were
                                     submitted now, and why? From the reports of the nodes of
                                     a network and the seconds each job took before (--costs).
                                     With no node added it says so, and shows what this
                                     machine alone could do. fake:<file> is a made-up network:
                                     [[node]] entries with name, count, os, arch (x64 or
                                     arm64, a node must say which), cores,
                                     memory_gb, speed, link_mbps, tier, native, tools, pool
                                     (a name or a list), start_delay_s, queue_delay_s, same_os; [pool.x]
                                     slots shared by nodes; [busy] spans in which others
                                     hold slots. A costs file with replay = true is one real
                                     run: a job that is not in it did not run. Exit 3 when a
                                     job cannot run on any node. --event and --input judge
                                     the run as check does and leave out the jobs whose if
                                     is false for it. --steps lists the steps of each job,
                                     with whether each can run in WASM and what stops it.
  azci plan [--like <job> | --seconds N] -- '<command>'
                                     where would this command go right now, node by node
  azci check [file.yml | ci:<event>] --plan
                                     the check, then the plan

  azci cache stats [--dir D] [--json]
                                     the compile cache: size against its limit (a tenth of
                                     the disk), hits, misses, time saved, entries compiled again
  azci cache gc | purge --yes | env [--peers a,b]
                                     delete the oldest entries / all of them / print the
                                     variables that point cargo at it (RUSTC_WRAPPER=azci,
                                     AZCI_CACHE_DIR, AZCI_CACHE_PEERS); it is on unless
                                     AZCI_RUSTC_CACHE=off
  azci cache sync <node> [--push|--pull]
                                     copy the entries one side has and the other lacks
  azci cache suggest [file.yml] [--called] [--json]
                                     which folders of a workflow (node_modules, ~/.cargo, ...)
                                     are worth a cache, keyed by which lock file
  azci cache pool-key [--create] [--public]
                                     the id and public key of this machine's signing key; --public
                                     prints the key line alone, the file a pool list is made from
  azci cache pool-list text [--serial N] [--issued S] KEYFILE... | verify FILE SIG
                                     the unsigned text of a pool list for the release key to sign
                                     (tools/release_sign.sh), and the check of the signed pair
  azci cache --help
                                     every command of azci cache on a line of its own, in the order of use,
                                     with examples: look at the cache, set up cache.azlin.io, send entries
                                     (only store does), take entries out

  azci split <steps.txt> [--node A]... --metrics-to PLACES
                                     where the numbers of the run go: here (default, the file
                                     runs/<run>/metrics.sqlite in the node folder; AZLIN_CI_RUNS names
                                     another folder), a folder; comma between several places.
                                     Once a second a step's process tree is measured on its
                                     node: wall and CPU time, processes, threads, memory,
                                     page faults, bytes read and written, open files, free
                                     inodes and disk, network. Numbers and ids only, never
                                     a command line, a variable or a path; what looks like a
                                     secret is dropped. At most 2 KB/s from a node. Off with
                                     `[metrics] off = true` in .azlin/ci.toml or ci.toml in
                                     the store, or AZCI_METRICS=off.
  azci report [<run>|<file.sqlite>] [--json] [--html [file.html]] [--runs <folder>]
                                     what the numbers of a run say (the newest run without a
                                     name): per job wall, CPU mean, peak memory, the longest
                                     waits (queue, tool download, cache, needs) and the
                                     stretches under 5% CPU for over 10 s. --html writes one
                                     small file with a timeline: a lane per node and job.
  azci workaround ls [--json]        the workarounds: what each looks for and does, whether the result
                                     stays the same or is approximated, which are not available yet
  azci workaround prove              run the proof of each: a fixture and what it must give (exit 3
                                     when one fails). An entry without a proof does not load.
                                     Entries are data: built in, and *.toml in <store>/workarounds
  azci explain <run>[/<job>] [--json] [--runs <folder>]
                                     the workarounds a run used, for each step, and what each
                                     looks for. One line says: ran with 3 workarounds (2 same,
                                     1 approximated). The workflow file is read as it is, never
                                     changed. A publisher step (release, deploy, upload, notarize)
                                     never runs.
  azci metrics <job> [--since N] [--every K] [--max-bytes B]
                                     the numbered records of a job on this machine (what the
                                     machine that started the run asks a node for)

  A node gets the files git tracks; codesign and xcrun get only the files they name.
  Build caches (target/*/deps and the like, node_modules) stay on the node. A step can
  say it itself, in front of its command: `@send=dist,app.entitlements` or `@send=all`,
  `@back=target/release/app` or `@back=all`.

  azci tool ls                       the tools you have; a patched one is marked, with why
  azci tool fetch <name>...          have these tools in the local cache, copied from
                                     https://tools.azlin.io if they are not yet
                                     (AZCI_MASTER_URL names another master)
  azci tool replicate [--from S] --to S [name...]
                                     copy the tools that are missing, or a whole store
                                     into one of your own. S: a database file (name.db),
                                     a folder, drive:<folder> on your Azlin Drive, the
                                     address of a libsql server, an https:// address (to
                                     read from), `local` or `master`. A tool kept packed
                                     (encoding azc1 or zstd) is checked after it is
                                     unpacked and is copied as it is kept.
  azci tool pack <file> --encoding azc1|zstd|identity --out <file> [--level N] [--window-log N]
                                     the packed form of a tool, as a store keeps it. One
                                     line: the sha384 of the plain file, the stored size,
                                     the encoding
  azci tool artifact --module <sha384:hex> --engine <E> --compiler <C> --settings <S> [--patch-set <P>] --to <folder>
                                     the compiled module of the store for this machine (its
                                     target and the CPU baseline it has: x86-64-v3 or
                                     armv8-neon), as a file in the folder, its sha384
                                     checked. A machine never takes the artifact of another
                                     target. No artifact: an error, and the module is
                                     compiled here.
  With a store of your own (AZCI_TOOLS=<one of these>) azci uses that one and no other.

  azci bench machine [--engine E]    what this machine is (processor, cores, memory, kernel, Wasmer,
                                     engine), as JSON
  azci bench time [--runs N] [--name N] [--suite S] [--out FILE] -- <command> [args...]
                                     run the command N times (5 by default, at most 100); one JSON
                                     result file with the median, least and most of the seconds, the
                                     machine, the commit and the run id. A run that fails is an
                                     error and writes no file
  azci bench cost [--prices FILE] [--plan NAME] [--hours H] [--json] [--out FILE] [<result.json>...]
                                     only arithmetic, from results of the suite e2e (jobs with
                                     name, platform and seconds; wall_seconds) and a file of prices
                                     (each with its source and date): the cost of a run at GitHub's
                                     list price and on hourly or monthly servers, the cost per
                                     1000 job-minutes, and the utilisation above which a monthly
                                     server costs less than hourly ones. Without result files only
                                     the last is printed

  azci node add <user@host[:port]> --key <file> [--name N] [--binary <file>]
                                     install azci on a Linux machine over ssh
  azci node ls                       the nodes, the azci each one runs, and why one was last lost
  azci node update <name> | --all [--binary <file>] [--dry-run]
                                     replace azci on a node: the sha384 is checked on both sides,
                                     a smoke job runs, the old program stays as ~/.local/bin/azci.prev;
                                     refused while a job runs there
  azci node ignore-version <name> [--for DAYS | --forever | --clear]
                                     stop the line that says a node runs another azci
  --node <name>                      with run, status, wait, log, files, get, cancel: do it on that node. A node is
                                     here (this machine, or its own name), an ssh node, a member of the mesh or a forge node;
                                     `azci list` shows them. On a member of the mesh `run` makes a job of this machine that
                                     follows the job there; `status --node NAME` says how the member is. A machine that is an ssh
                                     node and a member is reached over ssh; --via mesh sends the job over the mesh

A job runs `bash -c <cmd>` in a copy of the files git tracks, at /work, without network.
--use adds a Wasmer package, for example --use python/python.
--engine: wasmer:cranelift (default), wasmer:singlepass, wasmer:llvm, wasmer:v8.
AZCI_UPDATE_HINT=off: no line after the job code about nodes that run another azci (also `[update] hint = false` in ci.toml).
AZCI_HOME: where the jobs are kept. The files of the node (the key and members of the mesh, the tools database, the runs, the compile cache) are in AZCI_HOME/node, and in ~/.azlin/ci when AZCI_HOME is not set. AZCI_WASMER: the wasmer program to use.
AZCI_AGENT=off: answer as to a person even when the caller is an agent (Claude Code sets CLAUDECODE). AZCI_AGENT=on: the other way.
AZCI_SERVICE=off: `install`, `network create` and `join` make no service on this machine (a test bed, units written by hand).
AZCI_TRACE_MOST_BYTES: the most bytes of the raw trace of a step (trace record, split --speculate); default 256 MB.

SECRETS of a job: --secret NAME, once for each one it needs. It gets those and no others,
as environment variables. --repo R and --env E add that repository's and environment's,
--store NAME takes them from that store for this run only. The narrowest scope wins:
runner, environment, repository, organization. A job on this machine is the runner
`local`; a job on a node is the runner with the node's name.";

fn help() -> String {
    #[cfg(feature = "lan")]
    let text = lan::help(HELP);
    #[cfg(not(feature = "lan"))]
    let text = HELP.to_string();
    let text = format!("{text}\n\n{}", mesh::verbs::HELP);
    #[cfg(feature = "mesh")]
    let text = format!("{text}\n\n{}", mesh::net::HELP);
    format!("{text}\n\n{}", secrets::USAGE)
}

/// More parallel jobs than this are capped.
const MOST_AT_ONCE: usize = 64;

fn main() -> ExitCode {
    // started as the Wasmer inside this program (`azci-wasmer`): the first thing, before the store is opened
    if engine_embedded::is_engine_call(std::env::args_os().next().as_deref()) {
        return engine_embedded::serve();
    }
    if engine_embedded::is_run_call(std::env::args_os().nth(1).as_deref()) {
        return engine_embedded::run_hidden();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `RUSTC_WRAPPER=AzCI`: cargo starts `AzCI <rustc> <arguments>`. The cache is on unless `AZCI_RUSTC_CACHE=off`;
    // `AZCI_RUSTC_MEASURE=<file>` alone only measures
    let switch = rustc_cache::switch_of(&|name| std::env::var(name).ok());
    if rustc_cache::is_wrapper_call(&args, switch.as_deref()) {
        return ExitCode::from(rustc_cache::wrapper(&args));
    }
    match command(&args) {
        Ok(code) => ExitCode::from(code),
        Err(why) => {
            eprintln!("AzCI: {why}");
            ExitCode::from(2)
        }
    }
}

/// Prints a line. A closed pipe (`azci files 3 | head`) is not an error.
fn say(line: &str) {
    let _ = writeln!(io::stdout(), "{line}");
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
    say(&help());
    0
}

fn command(args: &[String]) -> Result<u8, String> {
    let store = Store::open_default()?;
    // a job that ended while no azci was there to deliver its hook is delivered now, once
    if !args.first().is_some_and(|a| a.starts_with("__") || matches!(a.as_str(), "hook-run" | "help" | "-h" | "--help" | "-V" | "--version")) {
        jobhook::sweep_at_start(&store);
    }
    let (via, args) = nodes::take_via(args)?;
    let (nodes, args) = take_nodes(&args)?;
    if let Some(done) = on_nodes(&store, &nodes, via, &args)? {
        return Ok(done);
    }
    let Some((name, rest)) = args.split_first() else {
        return Ok(no_arguments(store));
    };
    match name.as_str() {
        "setup" => {
            let wasmer = runner::announced(&store)?;
            say(&format!("Wasmer {} is at {}", runner::WASMER_VERSION, wasmer.display()));
        }
        "gui" => return gui_command(store.clone(), rest),
        "run" => return run(&store, rest, None),
        "mesh" | "join" | "requests" | "accept" | "refuse" | "update" | "network" | "set" | "__serve" => return mesh::command(&store, name, rest),
        "node" if rest.first().is_some_and(|a| matches!(a.as_str(), "requests" | "accept" | "refuse" | "ask")) => return mesh::command(&store, name, rest),
        "node" => {
            if let Some(hint) = mesh::verbs::hint(rest) {
                eprintln!("{hint}");
            }
            node::command(&store, rest)?
        }
        "install" if rest.iter().any(|a| a == "--ssh") => return mesh::verbs::install(&store, rest),
        "install" if !rest.first().is_some_and(|a| a == "claude") => return mesh::install_listener(&store, rest),
        "list" | "remove" => return mesh::verbs::command(&store, name, rest),
        "native" => native::command(&store, rest)?,
        "kvm" => return kvm::command(&store, rest),
        "secret" => secrets::command(rest)?,
        "tool" | "tools" => tools::command(rest)?,
        "inventory" => return inventory::command(rest),
        "advise" => return advise::command(rest),
        "context-pack" => return context_pack::command(rest),
        "export" => return export::command(rest),
        "check" => return check::command(rest),
        "ci" => return ci_run::command(&store, rest),
        "__ci-watch" => return ci_watch::serve(&store, rest),
        "plan" => return plan::command(&store, rest),
        "cache" => return cache_cmd::command(&store, rest),
        "forge" => return forge::command(&store, rest),
        "bench" => return bench::command(&store, rest),
        "metrics" => metrics_cmd::metrics(&store, rest)?,
        "workaround" | "workarounds" => return workaround_cmd::command(&store, rest),
        "explain" => return workaround_cmd::explain(&store, rest),
        "report" => return metrics_cmd::report(rest),
        // what the cache of another machine calls over ssh: the request on stdin, the answer on stdout
        "__cache" => cache_cmd::serve_stdio(rest)?,
        "__facts" => say(plan::facts_text().trim_end()),
        // how many jobs are preparing or running here: `node update` asks before it replaces the program
        "__running" => say(&update::running_here(&store).to_string()),
        // what `run --node` calls on the node: on stdin the job's secrets, then its files
        // as a tar stream
        "__receive" => {
            let run = parse_run(rest)?;
            let secrets = Zeroizing::new(runner::read_stdin_start(run.secret_bytes)?);
            runner::find_wasmer(&store)?;
            let job = runner::start(&store, &run.spec, &secrets, runner::unpack_stdin)?;
            say(&job.code.to_string());
        }
        "status" if rest.is_empty() => list(&store, &agent::caller(), None),
        "status" => {
            let job = job_named(&store, rest)?;
            if let Some(text) = agent::poll_guard(&store, &agent::caller(), &job, job::now_ms(), agent::Advice::Cli) {
                say(&text);
                return Ok(follow::STILL_RUNNING);
            }
            say(&format!(
                "job {}: {}\nengine: {}\ncommand: {}\nwork folder: {}",
                job.code,
                job.state().describe(),
                engine_label(&job),
                job.spec().command,
                job.work().display()
            ));
            if let Some(total) = follow::read_total(&job) {
                say(&format!("steps ended: {} of {total}", follow::read_steps(&job).len()));
            }
            if let Some(record) = remote::read(&job) {
                say(&format!("runs on: {}{}", record.node, record.job.map_or(String::new(), |code| format!(" (job {code} there)"))));
                if !record.note.is_empty() {
                    say(&format!("note: {}", record.note));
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
            runner::pack_outputs(&job_named(&store, rest)?, &back)?;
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
        "watch" => return follow::watch_command(&store, rest),
        "skill" => follow::skill("skill", rest)?,
        "install" => {
            if rest.first().is_some_and(|a| a == "claude") {
                eprintln!("AzCI: `azci install claude` is now `azci skill claude`; the old word still works.");
            }
            follow::install(rest)?
        }
        "mcp" => return mcp::command(&store, rest),
        "hooks" => return jobhook::command(&store, rest),
        "watch-github" => return ghwatch::command(&store, rest),
        "__watch-github" => return ghwatch::process(&store, rest),
        "hook-run" => return jobhook::hook_run(&store, rest),
        "logs" => return logs::command(&store, rest),
        "log" => return Err("there is no command \"log\". Did you mean azci logs? azci logs CODE [-f] [--tail N] [--since 10m] [--timestamps]".to_string()),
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
        "split" => return split_steps(&store, rest),
        "trace" => return trace_cmd::command(&store, rest),
        "job" => return job_run::command(&store, rest),
        "regress" => return regress::command(&store, rest),
        "__supervise" => runner::supervise(&store, &job_named(&store, rest)?)?,
        "__remote" => remote::follow(&store, &job_named(&store, rest)?)?,
        "help" | "-h" | "--help" => say(&help()),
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

/// What `run` was asked for.
struct Run {
    spec: Spec,
    /// `--tool NAME`
    tools: Vec<String>,
    wanted: secrets::Wanted,
    /// `--secret-bytes N`, of `__receive` only: so much of stdin is the job's secrets.
    secret_bytes: usize,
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
    /// `--resume-run NAME`: the run of mini-cc that is woken (with `[agent] resume = "mini-cc"`).
    resume_run: Option<String>,
}

/// `[--use PKG] [--tool NAME] [--engine E] [SECRETS] -- <command>`
fn parse_run(args: &[String]) -> Result<Run, String> {
    const USAGE: &str = "usage: azci run [--use PKG] [--tool NAME] [--engine E] \
                         [--secret NAME]... [--repo R] [--env ENV] [--store NAME] [--json] [--and-wait [--timeout T] | --attach] [--out DIR] \
                         [--on-finish A] [--on-fail A] [--on-any A] [--on-check A] [--then-resume] [--job-timeout T] \
                         [--check-every T] [--wake-after T] [--keepalive-every T] [--force-keepalive] [--max-resumes N] [--resume-run NAME] -- '<command>'";
    let mut spec = Spec::default();
    let mut tools = Vec::new();
    let mut wanted = secrets::Wanted::default();
    let mut secret_bytes = 0;
    let (mut json, mut and_wait, mut attach, mut timeout, mut out) = (false, false, false, None, None);
    let mut flags = jobhook::Flags::default();
    let mut args = args.iter();
    loop {
        match args.next().map(String::as_str) {
            Some("--use") => spec.packages.push(args.next().ok_or(USAGE)?.clone()),
            Some("--engine") => spec.engine = Engine::parse(args.next().ok_or(USAGE)?)?,
            Some("--secret-bytes") => {
                secret_bytes = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n <= secrets::LARGEST_PACK)
                    .ok_or(USAGE)?;
            }
            Some("--outputs") => spec.outputs = true,
            Some("--json") => json = true,
            Some("--and-wait") => and_wait = true,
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
    spec.command = args.cloned().collect::<Vec<_>>().join(" ");
    if spec.command.trim().is_empty() {
        return Err(USAGE.to_string());
    }
    if let Some(sentence) = kvm::refusal(&spec.command, kvm::probe) {
        return Err(sentence);
    }
    Ok(Run { spec, tools, wanted, secret_bytes, json, and_wait, attach, out, timeout, hooks: flags.hooks, job_timeout: flags.job_timeout, timers: flags.timers, resume_run: flags.resume_run })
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

/// The secrets of a job on `runner`, ready to be handed to it.
fn secrets_of(wanted: &secrets::Wanted, runner: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    Ok(Zeroizing::new(secrets::pack(&secrets::for_job(wanted, runner)?)))
}

/// `azci run`, here or (with `node`) on a member of the mesh, where the job is a job of this machine that follows the job there.
fn run(store: &Store, args: &[String], node: Option<&str>) -> Result<u8, String> {
    let mut run = parse_run(args)?;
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
    let wanted = &run.wanted;
    if node.is_some() && (!wanted.names.is_empty() || wanted.repository.is_some() || wanted.environment.is_some() || wanted.store.is_some()) {
        return Err("no secret goes to another machine: the mesh sends none (see the note M-PQ). Run the job here, or take the secret out of the job".to_string());
    }
    let here = std::env::current_dir().map_err(|e| format!("this folder: {e}"))?;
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
    if node.is_none() {
        runner::announced(store)?;
    }
    let checkout = runner::checkout_root()?;
    github::add(&mut run.spec.variables, &checkout);
    run.spec.tools.extend(tool_use::fetch_for_job(store, &run.tools, &mut run.wanted)?);
    let secrets = secrets_of(&run.wanted, "local")?;
    let copy = |work: &Path| runner::copy_checkout(&checkout, work);
    let job = match node {
        None => runner::prepare(store, &run.spec, copy)?,
        Some(member) => remote::prepare(store, member, &run.spec, run.out.as_deref(), &checkout)?,
    };
    // the wish is in the job folder, flushed, before the job starts
    if let Some(intent) = &intent {
        jobhook::write_intent(store, &job, intent)?;
    }
    match node {
        None => runner::launch(store, &job, &secrets)?,
        Some(_) => remote::launch(store, &job)?,
    }
    if intent.is_some() {
        jobhook::spawn_supervisor(store, &job)?;
    }
    let real = jobhook::Real::from_env();
    let cx = jobhook::Cx { store, effects: &real, hook_timeout: jobhook::HOOK_TIMEOUT, config: &config };
    // the fast path: whatever way this function is left, a job that has ended is delivered; the process of `hook-run` is the guarantee
    let _guard = intent.as_ref().map(|_| jobhook::Guard::new(&cx, job.clone()));
    if let Some(hint) = agent::hint_once(store, &caller, job::now_ms()) {
        eprintln!("{hint}");
    }
    if intent.as_ref().is_some_and(|i| i.parks()) {
        eprintln!("{}", jobhook::parked_note(job.code));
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
        next_hint(&job);
        update_hint(store);
        #[cfg(feature = "lan")]
        if node.is_none() {
            lan_hint(store, &job);
        }
    }
    Ok(0)
}

/// `run --attach`: the log of the job as it grows, then the exit code of the job.
fn attach(job: &Job) -> Result<u8, String> {
    let options = logs::Options { follow: true, tail: None, since_ms: None, timestamps: false };
    logs::show(job, &options, &mut io::stdout().lock()).map_err(|e| format!("logs: {e}"))?;
    Ok(exit_code(&job.state()))
}

/// After the code: for a person at a terminal, what to type next. It goes to stderr.
fn next_hint(job: &Job) {
    use io::IsTerminal;
    if io::stderr().is_terminal() {
        eprintln!("AzCI: follow it with: azci logs -f {}", job.code);
    }
}

/// After the code: the nodes that run another build of azci than this machine, from what was read of them before. Only for
/// a person at a terminal; it sends nothing. `AZCI_UPDATE_HINT=off` turns it off.
fn update_hint(store: &Store) {
    use io::IsTerminal;
    if !io::stderr().is_terminal() {
        return;
    }
    if let Some(text) = update::hint(store, std::env::var("AZCI_UPDATE_HINT").ok().as_deref()) {
        eprintln!("{text}");
    }
}

/// After the code: when a machine of this network that runs AzCI would finish the job sooner, a line says so. Only for a
/// person at a terminal; it reads what `node announce` and `node discover` wrote, and sends nothing.
#[cfg(feature = "lan")]
fn lan_hint(store: &Store, job: &Job) {
    use io::IsTerminal;
    if !io::stderr().is_terminal() {
        return;
    }
    if let Some(text) = lan::hint(store, job, std::env::var("AZCI_LAN").ok().as_deref()) {
        eprintln!("{text}");
    }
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
fn on_nodes(store: &Store, names: &[String], via: Option<nodes::Via>, args: &[String]) -> Result<Option<u8>, String> {
    if names.is_empty() {
        return match via {
            Some(_) => Err("--via goes with --node".to_string()),
            None => Ok(None),
        };
    }
    if args.first().is_some_and(|a| a == "split") {
        return split_over_nodes(store, names, &args[1..]).map(Some);
    }
    let [name] = names else {
        return Err("only split takes several --node".to_string());
    };
    match nodes::pick(name, nodes::resolve(store, name)?, via)? {
        nodes::Resolved::Here => Ok(None),
        nodes::Resolved::Ssh(node) => on_node(store, &node, args).map(Some),
        other => nodes::on_other(store, &other, args),
    }
}

fn on_node(store: &Store, node: &node::Node, args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        Some("run") => {
            let mut run = parse_run(&args[1..])?;
            if run.json || run.and_wait || run.attach || run.out.is_some() {
                return Err("--json, --and-wait, --attach and --out are for a job on this machine or on a member of the mesh: on an ssh node `azci run` prints the code, and `azci wait CODE --node NAME` waits".to_string());
            }
            update::refresh(store, node, std::env::var("AZCI_UPDATE_HINT").ok().as_deref());
            run.spec.tools.extend(tool_use::fetch_for_job(store, &run.tools, &mut run.wanted)?);
            tool_use::give(node, store, &run.spec.tools)?;
            // unsealed here: the node needs no key
            let secrets = secrets_of(&run.wanted, &node.name)?;
            let code = node::run(node, &run.spec, &secrets).map_err(|why| update::after_failure(store, &node.name, why))?;
            say(&code);
            update_hint(store);
        }
        Some("get") => say(&node::get(node, &args[1..])?.display().to_string()),
        Some("status" | "wait" | "logs" | "files" | "cancel" | "metrics") => return node::forward(node, args),
        _ => return Err("--node goes with run, status, wait, logs, files, get or cancel".to_string()),
    }
    Ok(0)
}

/// The first line of a command, short enough for a table.
fn short(command: &str) -> String {
    let line = command.lines().next().unwrap_or("");
    let mut short: String = line.chars().take(60).collect();
    if short.len() < command.len() {
        short.push_str(" ...");
    }
    short
}

/// The table of the jobs, the newest first; with `node`, the jobs that run on that member of the mesh.
fn list(store: &Store, caller: &agent::Caller, node: Option<&str>) {
    list_jobs(store, caller, node);
    if node.is_none() {
        if let Some(line) = mesh::listener_status(store, caller.is_agent()) {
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
    if let Some(line) = ghwatch::status_line(store, &config, job::now_ms()) {
        say(&line);
    }
}

/// What runs a job: the engine of Wasmer, or `github-watch` for a watch of a GitHub run, which runs nothing in an engine.
fn engine_label(job: &Job) -> &'static str {
    if ghwatch::is_watch(job) {
        "github-watch"
    } else {
        job.spec().engine.name()
    }
}

/// The column of the table that says what runs a job: the member of the mesh it runs on, or the engine.
fn runs_with(job: &Job) -> String {
    remote::node_of(job).map_or_else(|| engine_label(job).to_string(), |node| format!("on {node}"))
}

fn exit_code(state: &State) -> u8 {
    match state.status {
        Status::Passed => 0,
        Status::Failed => state
            .exit
            .and_then(|c| u8::try_from(c).ok())
            .filter(|c| *c != 0)
            .unwrap_or(1),
        Status::Cancelled => 130,
        _ => 1,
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
    fs::copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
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

/// `split <steps.txt> --node A --node B …`, and a split with native steps. Without nodes
/// the WASM steps run on this machine. What the steps write comes into one job here, and
/// the native steps run in its folder afterwards.
fn split_over_nodes(store: &Store, names: &[String], args: &[String]) -> Result<u8, String> {
    const USAGE: &str = "usage: azci split <steps.txt> --node A [--node B]... | --node all \
                         [-j N] [--use PKG] [--engine E] [--secret NAME]... [--repo R] \
                         [--env ENV] [--store NAME] [--metrics-to PLACES]";
    let mut wanted = secrets::Wanted::default();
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
            "--use" => like.packages.push(args.next().ok_or(USAGE)?.clone()),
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
    let is_native = |line: &str| native::parse_step(&profile::parse(line).command).is_some();
    let wasm: Vec<String> = steps.iter().filter(|s| !is_native(s)).cloned().collect();
    let mut nodes: Vec<node::Node> = Vec::new();
    for name in &names {
        nodes.push(nodes::ssh_of(store, name)?);
    }
    let checkout = runner::checkout_root()?;
    github::add(&mut like.variables, &checkout);
    like.tools = tool_use::fetch_for_job(store, &tool_names, &mut wanted)?;
    let files = runner::checkout_files(&checkout)?;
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
    let result = runner::prepare(store, &record, |work| runner::copy_checkout(&checkout, work))?;
    let results = result.work();
    if names.is_empty() {
        runner::announced(store)?;
    }
    // the secrets of each runner are asked for once; the numbers of the run must not hold any of them
    let mut packs = Vec::new();
    if names.is_empty() {
        packs.push(secrets_of(&wanted, "local")?);
    }
    for node in &nodes {
        packs.push(secrets_of(&wanted, &node.name)?);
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
            watch: watch(),
        }));
    }
    for node in nodes {
        let secrets = packs.next().ok_or("no secrets for a node")?;
        runners.push(Box::new(mesh::OverSsh {
            store,
            node,
            like: &like,
            secrets,
            checkout: &checkout,
            files: &files,
            results: &results,
            before: OnceLock::new(),
            has: std::sync::Mutex::new(Vec::new()),
            watch: watch(),
        }));
    }
    say(&format!(
        "{} steps on {place}, {each} at a time on each; job {} collects what they write",
        steps.len(),
        result.code
    ));
    let mut state = State::new(Status::Running);
    state.started_ms = job::now_ms();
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
                native::run(store, &command, &results, &log, || say("waiting for step to run"))
            } else {
                Err("not run: an earlier step failed".to_string())
            };
            let outcome = ran.unwrap_or_else(|why| split::Outcome {
                job: None,
                passed: false,
                millis: 0,
                ending: why,
            });
            let _ = write!(io::stdout(), "{}", fs::read_to_string(&log).unwrap_or_default());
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
    state.ended_ms = job::now_ms();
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
        let code = runner::start(self.store, &spec, &self.secrets, |work| {
            runner::copy_checkout(&self.checkout, work)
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

fn split_steps(store: &Store, args: &[String]) -> Result<u8, String> {
    const USAGE: &str = "usage: azci split [--speculate] <steps.txt> [-j N] [--use PKG] \
                         [--engine E] [--secret NAME]... [--repo R] [--env ENV] [--store NAME] \
                         [--metrics-to PLACES]";
    let mut wanted = secrets::Wanted::default();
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
            "--use" => like.packages.push(args.next().ok_or(USAGE)?.clone()),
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
        return split_over_nodes(store, &[], all);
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
    runner::warm_up(store, &*engine::select_from_env(like.engine, wasmer, store)?, &like)?;
    if speculative {
        let passed = speculate::run(store, &checkout, &steps, &like, at_once)?;
        return Ok(u8::from(!passed));
    }
    let secrets = secrets_of(&wanted, "local")?;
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
