# azci.json

## What it is

`azci.json` at the top of a repository says which hosts its jobs reach, where each secret goes, and where the pages are published. Your workflow files stay as they are.

## How it works

Every connection of a job ends at azci on your machine. azci looks the name up, checks the request against the file, and passes it on over https. A host that the file leaves out gets the answer 403. The end of the run names it with its job and its step, and with the line that opens it.

Without the file azci reads the hosts from your workflows at the start of each run: the hosts that the steps and the scripts they start need are open, and nothing else. A lock file opens its registry when a step starts the package manager: `Cargo.lock` for `cargo`, `go.sum` for `go`. The run says how many hosts that are. A job that needs another one fails, so write the file when that happens. For a job that holds a secret only the hosts of azci.json are open. For a pull request the workflows of the branch it goes to are read.

A secret stays outside of the job. The job holds a stand-in of the same shape, and azci puts the value into the login header of a request to a host of `may_go_to`. A request that carries the stand-in to another host is stopped, and the step fails with the name of the secret and of the host.

You approve the file once, with Allow in AzWorkspace or with `azci config approve` at a terminal. The computer asks you itself: a Mac with its login dialog, Linux with the password of your account. The question shows what the main branch opens: the hosts, the secrets with the places they go to, and what a job may take that runs on the machine itself. A later commit on the main branch that opens less counts at once. A line that opens more waits for Allow in AzWorkspace or for `azci config approve`. Until then the lines of before go on, and the run names the new one. A line that the main branch took out waits again when it comes back.

A line counts for a run when you approved it, when the main branch has it now, and when the commit of the run has it too. So another branch or a pull request opens nothing by its own file. One that has no file while the main branch has one reaches no host. For a pull request, the file of the branch it goes to counts.

The approval is a signed record: the repository, its main branch, the commit, the hash of the file and its lines. The key of the network signs it, and it holds on every machine of the network. A machine in no network signs with its own key: approve there once. azci works out what counts before the first job starts and reads none of it again. A machine that takes a job from another one holds the files that came against the record itself.

### Where the computer cannot ask you

An account without a password, such as one that you reach with an ssh key only, takes a typed `yes`. Every program of that account can type it too, and the question says so. The same goes for Windows without the window of azci. Approve on your own computer instead: the approval holds on every machine of the network.

### Actions by a tag

A step names an action by a commit, a tag or a branch. azci remembers the commit of each tag that a repository uses. When a tag names another commit later, the job is held, and the run names both commits. Look at what changed, then let the new one in on this machine:

```bash
azci config approve OWNER/NAME@v4
```

A tag that its owner moves with each release, such as `v4`, is held after each one. A full commit is never held.

### Environments

A job with `environment:` asks reviewers at GitHub. azci holds such a job until the line `environments` of the file names the environment and you have approved it.

### Which commits get secrets

A commit on the main branch gets the secrets of the file. `secrets.branches` names further branches, and each one waits for your approval like a host. azci fetches these branches from the server and looks for the commit in them, so the name that a branch or a tag has elsewhere opens nothing. A tag gets the secrets when its commit is on one of the branches. A pull request gets none, and neither does a commit that a force-push took off its branch. The run names each secret that a job did not get, and why.

At a terminal you can give a secret to one run by its name, on any branch: `azci run ci:push --secret NPM_TOKEN`.

## Set up

1. Let azci write the file. It reads the workflows, the scripts that they start, `.npmrc` and the lock files, shows each host with the command that needs it and each job that needs the machine itself, and writes after your yes (`--yes` writes at once):

```bash
azci config generate
```

Or write it yourself:

```json
{
  "$schema": "https://azul.rs/schemas/azci-1.json",
  "version": 1,
  "network": {
    "allow": ["registry.npmjs.org"],
    "redirects": { "downloads.example.com": "https://my-worker.example.com/files" }
  },
  "secrets": {
    "from": {
      "NPM_TOKEN": { "vault": "team", "path": "NPM_TOKEN" },
      "AZPAGES_KEY": { "vault": "team", "path": "AZPAGES_KEY" }
    },
    "may_go_to": { "NPM_TOKEN": ["registry.npmjs.org"] },
    "in_job": ["GPG_KEY"],
    "branches": ["release/*"]
  },
  "pages": {
    "deploy": { "site": "docs.example.com", "auth": { "secret": "AZPAGES_KEY" }, "as": "preview" }
  }
}
```

2. Commit it to the main branch and push it. Then look at what it opens, and approve it:

```bash
azci config approve
```

3. Run the workflow:

```bash
azci run ci:push
```

4. In your CI, a job with `azci config generate --check` ends red when a workflow needs a host or a secret that the file lacks, and prints the line to add. It names what it did not read, such as an unknown action, and the secrets of the file that your workflows leave unused.

## Reference

- `network.allow`: the hosts, by name. `*.example.com` means every name under example.com. `{ "host": "old.example.com", "tls": "classical" }` is for a server without a post-quantum key exchange.
- `network.default`: `deny`, or `allow` for every public host in the jobs that read no secret.
- `network.redirects`: a host and the address that takes its requests. Path, query and body stay as they are.
- `secrets.from`: the store (`vault`) and the name there (`path`).
- `secrets.may_go_to`: the hosts of a secret.
- `secrets.in_job`: secrets that a program holds itself, such as a signing key. The steps that read one have no network.
- `secrets.branches`: the branches whose commits get the secrets besides the main one: a name, or how it begins and a `*`.
- `pages.deploy`: the site, the secret with its [deploy key](/pages/proxy/docs/deploy-keys), and `preview`, `ask` or `live`. After the jobs, azci hands the artifact of `actions/upload-pages-artifact` to `azproxy deploy`, which signs it on your machine. No job gets the key. A commit deploys when it may have the secrets, so a pull request deploys nothing. `ask` and `live` take a commit, in a run by its event (`azci run ci:push`). The folder holds the `azproxy.json` of the site.
- `network.github`: `local`, where azci answers the calls to GitHub, or `github`, where GitHub does with your token. An object names the kinds: `{ "releases": "local", "comments": "local" }`.
- `native`: lets the jobs of the repository run as programs of Linux, see [Native jobs](/ci/docs/native). It says how much one may take, `{ "cpus": 6, "memory": 7, "disk": 25, "minutes": 240 }` with memory and disk in GB. `{}` means 2 processors, 4 GB, 10 GB and 60 minutes.
- `emulate`: the processors whose programs a native job may run by the qemu of the machine, `["arm64"]`. The result of such a job says `emulated`. `docker/setup-qemu-action` in the job, or a step that names `qemu-aarch64`, says the same. In every other job azci starts only programs that are built for the processor of the machine.
- `pass_without`: the steps that a job passes without, `[{ "file": "release.yml", "job": "publish", "step": "Publish to npm" }]`. It counts for a step that only sends something out, by its name; `job` and `file` can be left away. The run says `passed without` with the names, and ends with 0.
- `environments`: the environments whose jobs run, `["production"]`. It counts for the commits that get secrets.
- `commit_status`: `true` writes the result of each run beside its commit, see [Run and watch](/ci/docs/run-and-watch). Nothing is written without it.
- `images`: the tools of the store that stand in for an image, `"node:20": ["node", "npm"]`.
- `hooks`: scripts of the repository that run when a job ends: `on_finish`, `on_fail`, `on_cancel`, `on_timeout`, `on_lost`, and `on_check` at each look of azci at a job that runs. One runs once you trust it (`azci hooks trust SCRIPT`).
- `azci config`: the new lines and the approved ones, and how many secrets stay closed (`azci config show --secrets` names them). Where `azci.json` is missing it offers to generate it. `approve` asks you about what the main branch opens now, `approve OWNER/NAME@TAG` takes the new commit of an action, `check` ends with 1 while a line waits, `generate` writes the file, `forget` takes the approval of the repository back and ends its native jobs, `schema` prints the schema.

## Limits

- A native job (`azci run --native`) reaches the same hosts and gets no secret. It can also read public data of other repositories at `api.github.com`. A line of `redirects` counts for jobs in WASM only: nobody reads what a native job sends.
- A host that a secret may go to can take other data of the job too. At GitHub, npm, crates.io and PyPI, azci lets a request with a secret write to the repository of the job and its packages only.
- A value that a program encrypts first is not found.
- A machine that cannot reach the server of the repository gives no secret to its commits. The hosts that you approved stay open there.
- azci learns of a line that the main branch took out from the history of that branch. When a force-push takes the approved commit off the branch, nothing counts until you approve again.

## Works with

- [Secrets](/ci/docs/secrets): the stores and the scopes.
- [Workflows](/ci/docs/workflows): run your GitHub workflow files.

## More

Back to the [WASM CI documentation](/ci/docs).
