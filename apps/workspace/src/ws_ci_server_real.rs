//! The real seam of the CI on a server: constant commands over the ssh of the runners ([`AzciMesh`]), in the account that azci has there. What they work on
//! goes to their standard input: the repository to a text for `sh`, a question about the runs to azci itself (`azci __runs`). The server clones a
//! repository into `~/repos`. One that is not public it reaches with a key of its own, which never leaves it.

use std::{
    sync::Arc,
    time::Duration,
};

use azci::{
    install,
    job::Code,
    mesh::net::over_ssh::{first_line, Brought, Listens},
    runs_answer::{self, Question},
    workflows_view::{self, propose_there, Approved, Proposal, Waits},
};
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    runs::{Run, RunStep, RunsBackend, RunsError},
    secret_stores::Zeroizing,
    ssh::{Command, Reached, SshTransport, Target},
    words::Words,
};

use crate::{
    ws_ci_server::{failed, CiServers, Fetched, Found, HostKey, Repository},
    ws_mesh_real::AzciMesh,
    ws_runs_real::{run_of, step_of},
};

/// How long a server may take for the first clone of a large repository.
const CLONE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// How long an answer about the runs may take.
const LOOK_TIMEOUT: Duration = Duration::from_secs(30);

/// The lines that [`FETCH`] answers with.
const KEY: &str = "AZ-KEY=";
/// The fingerprint of the key that a server of git showed when ssh met it for the first time.
const HOST: &str = "AZ-HOST=";
const MAIN: &str = "AZ-MAIN=";
const COMMIT: &str = "AZ-COMMIT=";
const WORKFLOWS: &str = "AZ-WORKFLOWS=";
/// Everything after this line is the azci.json of the main branch.
const FILE: &str = "AZ-FILE";
/// A command that failed says why after this line.
const WHY: &str = "AZ-WHY";

/// The keys that hosts of git publish for their servers, as ssh writes them down: at docs.github.com, docs.gitlab.com and support.atlassian.com. A CI server
/// believes no other one there, also not when it meets the host for the first time.
static PUBLISHED: [(&str, &str); 3] = [
    ("github.com", "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl"),
    ("gitlab.com", "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAfuCHKVTjquxvt6CM6tdG4SLp1Btn/nOeHHE5UOzRdf"),
    ("bitbucket.org", "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIazEu89wgQZ4bqs3d63QSMzYVa0MuJ2e2gKTKqu+UUO"),
];

fn published(host: &str) -> Option<&'static str> {
    PUBLISHED.iter().find(|(name, _)| *name == host).map(|(_, key)| *key)
}

/// How [`FETCH`] and [`START`] begin. A server of git can print what it wants into the error output, so that one is kept apart from the answer. Only
/// when the command fails it is printed, at the end. Only the account itself reads it; the files of the repository get the usual rights.
macro_rules! says_why {
    () => {
        concat!(
            r#"set -eu; export GIT_TERMINAL_PROMPT=0 LC_ALL=C; opens=$(umask); umask 077; why=$(mktemp); umask "$opens"; "#,
            r#"ended() { code=$?; if test "$code" -gt 0; then echo; echo AZ-WHY; head -c 4000 "$why"; fi; rm -f "$why"; }; trap ended 0; exec 2>"$why"; "#,
        )
    };
}

/// Fetches the repository on the server. The standard input has five lines ([`fetch_input`]): the host, the address over https, the one over ssh, the
/// name of the folder, and the key that the host publishes. When that one is empty, ssh takes the key that the host shows first, and the answer has its
/// fingerprint, so that a person can compare it.
///
/// azci there obeys no key that the settings of a clone name, so the key stands in the ssh settings of its account.
static FETCH: Command = Command::fixed(concat!(
    says_why!(),
    r#"IFS= read -r host; IFS= read -r https; IFS= read -r ssh; IFS= read -r folder; IFS= read -r known; test -n "$folder"; exec </dev/null; "#,
    r#"command -v git >/dev/null || { echo "git is missing on the server" >&2; exit 43; }; "#,
    r#"dir="$HOME/repos/$folder"; key="$HOME/.ssh/repositories"; hosts="$key.hosts"; "#,
    r#"if test -d "$dir/.git"; then :; else "#,
    r#"if git ls-remote -- "$https" HEAD >/dev/null 2>&1; then from=$https; else "#,
    r#"from=$ssh; mkdir -p -m 700 "$HOME/.ssh"; "#,
    r#"test -f "$key" || ssh-keygen -q -t ed25519 -N "" -C azci -f "$key"; "#,
    r#"grep -qxF "Host $host" "$HOME/.ssh/config" 2>/dev/null || (umask 077; "#,
    r#"if test -n "$known"; then echo "$host $known" >> "$hosts"; strict=yes; else strict=accept-new; fi; "#,
    r#"printf "Host %s\n  IdentityFile ~/.ssh/repositories\n  IdentitiesOnly yes\n  UserKnownHostsFile ~/.ssh/repositories.hosts\n  StrictHostKeyChecking %s\n" "#,
    r#""$host" "$strict" >> "$HOME/.ssh/config"); "#,
    r#"if said=$(git ls-remote -- "$ssh" HEAD 2>&1 >/dev/null); then :; else "#,
    r#"case "$said" in *"Host key verification failed"*) echo "$host did not show the key that it is known by" >&2; exit 45;; esac; "#,
    r#"if test -z "$known"; then echo "AZ-HOST=$(ssh-keygen -l -F "$host" -f "$hosts" 2>/dev/null | grep -o "SHA256:[A-Za-z0-9+/]*" | head -n 1)"; fi; "#,
    r#"echo "AZ-KEY=$(cat "$key.pub")"; exit 0; fi; "#,
    r#"fi; "#,
    r#"mkdir -p "$HOME/repos"; rm -rf "$dir.new"; git clone --quiet -- "$from" "$dir.new"; mv "$dir.new" "$dir"; "#,
    r#"fi; "#,
    r#"cd "$dir"; git fetch --quiet origin; git remote set-head origin --auto >/dev/null; "#,
    r#"main=$(git symbolic-ref --short refs/remotes/origin/HEAD); main=${main#origin/}; git checkout --quiet --force -B "$main" "origin/$main"; "#,
    r#"echo "AZ-MAIN=$main"; echo "AZ-COMMIT=$(git rev-parse "origin/$main")"; "#,
    // a folder that is not there is an empty list, and git ends well. When git cannot read the commit, the whole command ends here
    r#"files=$(git ls-tree --name-only "origin/$main" .github/workflows/); "#,
    r#"count=$(printf "%s\n" "$files" | awk "/[.]ya?ml\$/ { count++ } END { print count + 0 }"); echo "AZ-WORKFLOWS=$count"; "#,
    r#"if git cat-file -e "origin/${main}:azci.json" 2>/dev/null; then echo AZ-FILE; git show "origin/${main}:azci.json"; fi"#,
));

/// Follows the repository from now on, and runs what its main branch has. The standard input has two lines ([`start_input`]): the name of the folder, and
/// where the jobs run.
static START: Command = Command::fixed(concat!(
    says_why!(),
    r#"IFS= read -r folder; IFS= read -r where; test -n "$folder"; exec </dev/null; "#,
    r#"case "$where" in boxed) set --;; native) set -- --native;; *) echo "where the jobs run is not known" >&2; exit 44;; esac; "#,
    r#"export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"; azci="$HOME/.local/bin/azci"; cd "$HOME/repos/$folder"; "#,
    r#""$azci" run ci:push --on-push "$@"; "#,
    r#"systemd-run --user --quiet --collect --working-directory="$PWD" --setenv=PATH="$PATH" "$azci" run ci:push "$@""#,
));

/// Asks azci there about its runs. The question goes to its standard input.
static RUNS: Command = Command::fixed(r#"exec "$HOME/.local/bin/azci" __runs"#);

/// No part of a [`Repository`] has a line break or begins with `-`.
fn fetch_input(repository: &Repository) -> String {
    format!("{}\n{}\n{}\n{}\n{}\n", repository.host(), repository.https(), repository.ssh(), repository.folder(), published(repository.host()).unwrap_or(""))
}

/// `is_native`: the approval has the line for jobs outside of a box.
fn start_input(repository: &Repository, is_native: bool) -> String {
    format!("{}\n{}\n", repository.folder(), if is_native { "native" } else { "boxed" })
}

/// What a repository opens: its name, the main branch, the commit and the azci.json there.
type Propose = fn(&str, &str, &str, Option<&str>) -> Result<Proposal, String>;

/// What the server read of the repository.
fn fetched(repository: &Repository, said: &str, propose: Propose) -> Result<Fetched, Words> {
    let (lines, file) = match said.split_once(&format!("\n{FILE}\n")) {
        Some((lines, file)) => (lines, Some(file)),
        None => (said, None),
    };
    let value = |name: &str| lines.lines().find_map(|line| line.strip_prefix(name)).map(str::trim).filter(|value| !value.is_empty());
    if let Some(line) = value(KEY) {
        let host = match (published(repository.host()), value(HOST)) {
            (Some(_), _) => HostKey::Published,
            (None, Some(print)) if print.starts_with("SHA256:") => HostKey::Shown(print.chars().take(60).collect()),
            (None, Some(_) | None) => HostKey::NotRead,
        };
        return Ok(Fetched::NeedsKey { line: line.chars().take(400).collect(), host });
    }
    let (Some(main), Some(commit)) = (value(MAIN), value(COMMIT)) else { return Err(failed("the server did not name the main branch")) };
    let Some(workflows) = value(WORKFLOWS).and_then(|count| count.parse().ok()) else { return Err(failed("the server did not say how many workflows there are")) };
    let proposal = propose(repository.name(), main, commit, file).map_err(failed)?;
    Ok(Fetched::Here(Box::new(Found { repository: repository.clone(), workflows, proposal })))
}

/// The CI of the servers.
pub(crate) struct AzciServers(pub(crate) Arc<AzciMesh>);

/// What `command` printed there, as text, and the code that it ended with.
fn told(ssh: &dyn SshTransport, target: &Target, command: Command, input: String, timeout: Duration) -> Result<(i32, String), Words> {
    match ssh.start(target, command, Zeroizing::new(input.into_bytes()), timeout) {
        Reached::Ran { code, printed } => Ok((code, String::from_utf8_lossy(&printed).into_owned())),
        Reached::NotStarted(words) | Reached::Broke(words) => Err(words),
    }
}

/// What [`FETCH`] or [`START`] printed; `Err` has the first line of what went wrong.
fn ran(ssh: &dyn SshTransport, target: &Target, command: Command, input: String, timeout: Duration) -> Result<String, Words> {
    let (code, said) = told(ssh, target, command, input, timeout)?;
    if code == 0 {
        return Ok(said);
    }
    Err(failed(first_line(said.rsplit_once(&format!("\n{WHY}\n")).map_or("", |(_, why)| why))))
}

impl CiServers for AzciServers {
    fn fetch(&self, node: &str, repository: &Repository) -> Result<Fetched, Words> {
        let (ssh, target) = self.0.way_to(node).map_err(|error| error.words())?;
        fetched(repository, &ran(ssh.as_ref(), &target, FETCH, fetch_input(repository), CLONE_TIMEOUT)?, propose_there)
    }

    fn start(&self, node: &str, found: &Found, keys: Option<Arc<dyn KeyringStore>>) -> Result<(), Words> {
        let keys = keys.ok_or_else(|| Words::new("azworkspace-connect-no-keychain"))?;
        match found.proposal.waits() {
            Waits::No => {}
            Waits::New | Waits::More => match workflows_view::approve(&found.proposal, keys.clone()) {
                // the servers that were not reached take it from the next one that they talk to; this one gets it below
                Approved::Yes { silent: _ } => {}
                Approved::No(why) => return Err(failed(why)),
            },
        }
        let (ssh, target) = self.0.way_to(node).map_err(|error| error.words())?;
        let home = self.0.signing_home(keys).map_err(|error| error.words())?;
        match install::hand_over(ssh.as_ref(), &target, &home, node).map_err(failed)? {
            Brought { listens: Listens::On(_) | Listens::Not(_), .. } => {}
        }
        ran(ssh.as_ref(), &target, START, start_input(&found.repository, found.proposal.is_native()), install::SCRIPT_TIMEOUT).map(|_| ())
    }

    fn runs(&self, node: &str) -> Arc<dyn RunsBackend> {
        Arc::new(ServerRuns { mesh: self.0.clone(), node: node.to_string() })
    }
}

/// The runs that the azci of a server started.
struct ServerRuns {
    mesh: Arc<AzciMesh>,
    node: String,
}

impl ServerRuns {
    fn ask(&self, question: Question) -> Result<String, RunsError> {
        let said = |words: &Words| RunsError::Failed(crate::ws_look::say(words));
        let (ssh, target) = self.mesh.way_to(&self.node).map_err(|error| said(&error.words()))?;
        let (code, answer) = told(ssh.as_ref(), &target, RUNS, question.text(), LOOK_TIMEOUT).map_err(|words| said(&words))?;
        // a question that has no answer is an answer too, and says why
        if code == 0 || code == i32::from(runs_answer::NOT_THERE) { Ok(answer) } else { Err(RunsError::Failed(format!("azci there gave no answer (exit {code})"))) }
    }

    /// The code of a run or a job, as the server named it.
    fn code(code: &str) -> Result<Code, RunsError> {
        Code::parse(code).ok_or_else(|| RunsError::Failed(format!("{code:?} is no code of a run")))
    }
}

impl RunsBackend for ServerRuns {
    fn runs(&self, most: usize) -> Result<Vec<Run>, RunsError> {
        let runs = runs_answer::parse_runs(&self.ask(Question::Look { most })?).map_err(RunsError::Failed)?;
        Ok(runs.into_iter().map(run_of).collect())
    }

    fn steps(&self, code: &str) -> Result<Vec<RunStep>, RunsError> {
        let found = runs_answer::parse_steps(&self.ask(Question::Steps { code: Self::code(code)? })?).map_err(RunsError::Failed)?;
        Ok(found.steps.into_iter().map(step_of).collect())
    }

    fn log(&self, code: &str, most: u64) -> Result<String, RunsError> {
        runs_answer::parse_log(&self.ask(Question::Log { code: Self::code(code)?, most })?).map_err(RunsError::Failed)
    }

    fn stop(&self, code: &str) -> Result<(), RunsError> {
        runs_answer::parse_done(&self.ask(Question::Stop { code: Self::code(code)? })?).map_err(RunsError::Failed)
    }
}

#[cfg(test)]
#[path = "ws_ci_server_real_test.rs"]
mod ws_ci_server_real_test;
