//! The real seam of the CI on a server: scripts over the ssh of the runners ([`AzciMesh`]), in the account that azci has there, and azci's own words for the runs
//! (`azci __runs`). The server clones a repository into `~/repos`. One that is not public it reaches with a key of its own, which never leaves it.

use std::{
    sync::Arc,
    time::Duration,
};

use azci::{
    install,
    job::Code,
    mesh::net::over_ssh::{first_line, Brought, Listens},
    runs_answer,
    workflows_view::{self, propose_there, Approved, Proposal, Waits},
};
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    runs::{Run, RunStep, RunsBackend, RunsError},
    ssh::{Output, SshTransport, Target},
    stalwart_plan::sh_quote,
    words::Words,
};

use crate::{
    ws_ci_server::{failed, CiServers, Fetched, Found, Repository},
    ws_mesh_real::AzciMesh,
    ws_runs_real::{run_of, step_of},
};

/// How long a server may take for the first clone of a large repository.
const CLONE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// How long an answer about the runs may take.
const LOOK_TIMEOUT: Duration = Duration::from_secs(30);

/// The lines that the script of [`fetch_script`] answers with.
const KEY: &str = "AZ-KEY=";
const MAIN: &str = "AZ-MAIN=";
const COMMIT: &str = "AZ-COMMIT=";
const WORKFLOWS: &str = "AZ-WORKFLOWS=";
/// Everything after this line is the azci.json of the main branch.
const FILE: &str = "AZ-FILE";

/// Fetches the repository on the server. azci there obeys no key that the settings of a clone name, so the key stands in the ssh settings of its account.
fn fetch_script(repository: &Repository) -> String {
    format!(
        "set -eu
export GIT_TERMINAL_PROMPT=0 LC_ALL=C
command -v git >/dev/null 2>&1 || {{ echo 'git is missing on the server' >&2; exit 43; }}
host={host}
https={https}
ssh={ssh}
dir=\"$HOME/repos/{folder}\"
key=\"$HOME/.ssh/repositories\"
if [ ! -d \"$dir/.git\" ]; then
  if git ls-remote \"$https\" HEAD >/dev/null 2>&1; then
    from=$https
  else
    from=$ssh
    [ -f \"$key\" ] || ssh-keygen -q -t ed25519 -N '' -C azci -f \"$key\"
    grep -qxF \"Host $host\" \"$HOME/.ssh/config\" 2>/dev/null || (umask 077; printf 'Host %s\\n  IdentityFile ~/.ssh/repositories\\n  IdentitiesOnly yes\\n  StrictHostKeyChecking accept-new\\n' \"$host\" >> \"$HOME/.ssh/config\")
    if ! git ls-remote \"$ssh\" HEAD </dev/null >/dev/null 2>&1; then
      echo \"{KEY}$(cat \"$key.pub\")\"
      exit 0
    fi
  fi
  mkdir -p \"$HOME/repos\"
  rm -rf \"$dir.new\"
  git clone --quiet \"$from\" \"$dir.new\" </dev/null
  mv \"$dir.new\" \"$dir\"
fi
cd \"$dir\"
git fetch --quiet origin </dev/null
git remote set-head origin --auto >/dev/null </dev/null
main=$(git symbolic-ref --short refs/remotes/origin/HEAD)
main=${{main#origin/}}
git checkout --quiet --force -B \"$main\" \"origin/$main\"
echo \"{MAIN}$main\"
echo \"{COMMIT}$(git rev-parse \"origin/$main\")\"
echo \"{WORKFLOWS}$(git ls-tree --name-only \"origin/$main\" .github/workflows/ | grep -cE '[.]ya?ml$' || :)\"
if git cat-file -e \"origin/$main:azci.json\" 2>/dev/null; then
  echo {FILE}
  git show \"origin/$main:azci.json\"
fi
",
        host = sh_quote(repository.host()),
        https = sh_quote(&repository.https()),
        ssh = sh_quote(&repository.ssh()),
        folder = repository.folder(),
    )
}

/// Follows the repository from now on, and runs what its main branch has. `native`: the approval has the line for it.
fn start_script(repository: &Repository, native: bool) -> String {
    let native = if native { " --native" } else { "" };
    format!(
        "set -eu
export XDG_RUNTIME_DIR=\"${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}\"
azci=\"$HOME/.local/bin/azci\"
cd \"$HOME/repos/{folder}\"
\"$azci\" run ci:push --on-push{native} </dev/null
systemd-run --user --quiet --collect --working-directory=\"$PWD\" --setenv=PATH=\"$PATH\" \"$azci\" run ci:push{native} </dev/null
",
        folder = repository.folder(),
    )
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
        return Ok(Fetched::NeedsKey(line.chars().take(400).collect()));
    }
    let (Some(main), Some(commit)) = (value(MAIN), value(COMMIT)) else { return Err(failed("the server did not name the main branch")) };
    let workflows = value(WORKFLOWS).and_then(|count| count.parse().ok()).unwrap_or(0);
    let proposal = propose(repository.name(), main, commit, file).map_err(failed)?;
    Ok(Fetched::Here(Box::new(Found { repository: repository.clone(), workflows, proposal })))
}

/// The CI of the servers.
pub(crate) struct AzciServers(pub(crate) Arc<AzciMesh>);

impl AzciServers {
    fn run(&self, node: &str, script: &str, timeout: Duration) -> Result<Output, Words> {
        let (ssh, target) = self.0.way_to(node).map_err(|error| error.words())?;
        ran(ssh.as_ref(), &target, script, timeout)
    }
}

/// What the script printed; `Err` has the first line of what went wrong.
fn ran(ssh: &dyn SshTransport, target: &Target, script: &str, timeout: Duration) -> Result<Output, Words> {
    let out = ssh.run(target, script, timeout)?;
    if out.code == 0 { Ok(out) } else { Err(failed(first_line(&out.stderr))) }
}

impl CiServers for AzciServers {
    fn fetch(&self, node: &str, repository: &Repository) -> Result<Fetched, Words> {
        fetched(repository, &self.run(node, &fetch_script(repository), CLONE_TIMEOUT)?.stdout, propose_there)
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
        ran(ssh.as_ref(), &target, &start_script(&found.repository, found.proposal.is_native()), install::SCRIPT_TIMEOUT).map(|_| ())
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
    /// `azci __runs WORDS` there; the words are made of plain letters. Exit 4 is an answer too, and says why there is none.
    fn ask(&self, words: &str) -> Result<String, RunsError> {
        let said = |words: &Words| RunsError::Failed(crate::ws_look::say(words));
        let (ssh, target) = self.mesh.way_to(&self.node).map_err(|error| said(&error.words()))?;
        let out = ssh.run(&target, &format!("\"$HOME\"/.local/bin/azci __runs {words} </dev/null\n"), LOOK_TIMEOUT).map_err(|words| said(&words))?;
        if out.code == 0 || out.code == i32::from(runs_answer::NOT_THERE) { Ok(out.stdout) } else { Err(RunsError::Failed(first_line(&out.stderr))) }
    }

    /// The code of a run or a job came from the server: nothing but a code goes back into a script.
    fn code(code: &str) -> Result<Code, RunsError> {
        Code::parse(code).ok_or_else(|| RunsError::Failed(format!("{code:?} is no code of a run")))
    }
}

impl RunsBackend for ServerRuns {
    fn runs(&self, most: usize) -> Result<Vec<Run>, RunsError> {
        let runs = runs_answer::parse_runs(&self.ask(&format!("look {most}"))?).map_err(RunsError::Failed)?;
        Ok(runs.into_iter().map(run_of).collect())
    }

    fn steps(&self, code: &str) -> Result<Vec<RunStep>, RunsError> {
        let found = runs_answer::parse_steps(&self.ask(&format!("steps {}", Self::code(code)?))?).map_err(RunsError::Failed)?;
        Ok(found.steps.into_iter().map(step_of).collect())
    }

    fn log(&self, code: &str, most: u64) -> Result<String, RunsError> {
        runs_answer::parse_log(&self.ask(&format!("log {} {most}", Self::code(code)?))?).map_err(RunsError::Failed)
    }

    fn stop(&self, code: &str) -> Result<(), RunsError> {
        runs_answer::parse_done(&self.ask(&format!("stop {}", Self::code(code)?))?).map_err(RunsError::Failed)
    }
}

#[cfg(test)]
#[path = "ws_ci_server_real_test.rs"]
mod ws_ci_server_real_test;
