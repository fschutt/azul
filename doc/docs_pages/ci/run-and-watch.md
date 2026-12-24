# Run and watch

## What it is

`azci run` starts a command as a job and prints its code. With the code you wait for the result, read the log, list the files the job wrote and copy them out. A service can run every new commit of a remote for you.

## How it works

A job runs `bash -c <cmd>` in a copy of the files git tracks, at `/work`, offline. It finds `CI`, `GITHUB_REPOSITORY`, `GITHUB_SHA`, `GITHUB_REF`, `GITHUB_ENV` and `GITHUB_OUTPUT` as on GitHub. The code, like `abc-defg-hij`, is printed alone on stdout; everything else goes to stderr.

A job runs on this machine, or on a machine of your network with `--node NAME`. The code of a job on a node works with `status`, `wait`, `logs`, `cancel`, `files` and `get` the same way.

## Set up

1. Install azci, see [Install](/ci/docs/install).
2. Change into a git repository. The job gets a copy of the files git tracks.

## Use it

Start a command and keep the code:

```bash
CODE=$(azci run -- 'make test')
azci wait $CODE
```

```
job h86-vbn3-664: passed, 12.0 s
```

Show the log until the job ends, and exit with its exit code:

```bash
azci run --attach -- 'cargo test'
```

Run a short job and print the answer in one call:

```bash
azci run --and-wait --timeout 5m -- 'cargo test'
```

Read the log, follow it, or read the tail:

```bash
azci logs h86-vbn3-664 -f
azci logs h86-vbn3-664 --tail 50
azci logs h86-vbn3-664 --since 10m --timestamps
```

A failed job comes with its failed step, its exit code, the last 20 lines of its log and the command for the whole log.

Copy a file the job wrote:

```bash
azci files h86-vbn3-664
azci get h86-vbn3-664 target/report.txt ./report.txt
```

Run one command per line of a file as parallel jobs, four at a time, or over two machines:

```bash
azci split steps.txt -j 4
azci split steps.txt --node a --node b -j 2
```

What the steps write comes back into one local job. A step line can name what it sends and what comes back in front of its command: `@send=dist,app.entitlements` or `@send=all`, and `@back=target/release/app` or `@back=all`.

Run every new commit as it arrives:

```bash
azci run ci:push --on-push
```

The first run installs a service of your user (a systemd unit, a launchd agent or a scheduled task) and says in one line how to remove it. It asks the remote with `git ls-remote` every 60 seconds. A new commit of a branch runs `ci:push`, and a run of the same ref that is still going is stopped. When the machine goes down in the middle of a run, the commit runs once more. When a job of that run was on another machine, it does not: `azci status` names the job and the machine, and `azci run ci:push --ref COMMIT` starts the commit again. For the pull requests, start a second service with `azci run ci:pr --on-push`. The commits that exist when the service starts are left alone. Remove it with:

```bash
azci uninstall --watcher
```

Pull requests of the repository owner and of your own account run. `--accept alice,bob` adds accounts, and `--accept any` runs the pull requests of every account.

## Results on GitHub, GitLab and Forgejo

The service can tell the server of the repository about each run. Ask for it with a line in [azci.json](/ci/docs/azci-json), and approve it for this machine with `azci config approve`:

```json
{ "version": 1, "commit_status": true }
```

The service reads the file in the folder where you installed it: pull there after a change. With an azci.json, the hosts of the jobs come from that file and no longer from the workflows, and the jobs run on the machine that starts the run.

Or open the repository in AzWorkspace under CI jobs, and switch the results on there. This switch goes before the line, and changes nothing else.

Both count for the `origin` of the folder. A service that follows another repository with `--remote` tells it nothing.

A commit then gets one status for each workflow, `pending` at the start and `success`, `failure` or `error` at the end. Required checks of a protected branch work with these statuses.

`success` means that every job of the workflow passed with all of its steps, or is not meant for this event. A job that ran only in part, or that azci left out because it publishes or needs GitHub, makes an `error` that names it: put the steps that publish into a workflow of their own. A second branch or tag on the same commit gets its own line, such as `azci / Tests (push tag v1.2.0)`.

Store a token once. It needs the right to set a commit status and nothing more:

```bash
azci secret set AZCI_STATUS_TOKEN
```

On a Linux server without a keyring, the service reads the token from the credentials of its systemd unit: `LoadCredentialEncrypted=AZCI_STATUS_TOKEN:FILE`, with a file that `systemd-creds encrypt` made.

- GitHub: a fine-grained token for the repository with "Commit statuses: Read and write", and "Pull requests: Read and write" for `--comment`. When there is no token, azci uses the sign-in of `gh`.
- GitLab: a project token with the role Developer and the scope `api`.
- Forgejo and Gitea: a token with the scope `write:repository`, and `write:issue` for `--comment`.

`--comment` writes one comment under a pull request whose run is red.

github.com, gitlab.com, codeberg.org and gitea.com are known. Name your own server in `ci.toml` in the folder of azci (`$AZCI_HOME`, else `~/.local/share/azci` on Linux, `~/Library/Application Support/AzCI` on a Mac, `%LOCALAPPDATA%\AzCI` on Windows):

```toml
[forge."git.example.org"]
kind = "forgejo"                        # github, gitlab or forgejo
logs = "https://ci.example.org/{run}"   # the link of the status
classical = true                        # for a server that has no hybrid post-quantum key exchange yet
```

## Start at once with a webhook

The service looks every 60 seconds. A webhook makes it look at the moment of the push:

```bash
azci secret set AZCI_HOOK_SECRET
azci run ci:push --on-push --hook 9123
```

It listens on `127.0.0.1:9123`. Give the port a public address with your own proxy, such as [Page Proxy](/pages/proxy/docs/install-proxy), and enter that address as the webhook of the repository, with the same secret, for pushes and pull requests. A call only makes the service look; what to run is read from the repository. A call needs a valid signature (GitHub, Forgejo) or the secret (GitLab), and each call counts once.

Watch changes as one short line each:

```bash
azci watch
azci watch CODE --hook ./on-end.sh
```

<!-- scene: run-wait-logs -->

## Reference

`azci run` options:

- `--attach`: show the log until the job ends, exit with its exit code.
- `--and-wait`: wait up to 2 minutes (or `--timeout T`, such as `90s`, `30m`, `2h`) and print the answer of `wait`.
- `--node NAME`: run on that machine. `-n NAME` or `--network NAME`: the network the job runs in; `ci.azlin.io` is the hosted network of Azlin, which opens later.
- `--use PKG`, `--tool NAME`, `--engine E`: packages, tools and engine of the job.
- `--secret NAME`, `--repo R`, `--env E`, `--store NAME`: secrets, see [Secrets](/ci/docs/secrets).
- `--logs-to PLACE`, `--artifacts-to PLACE`: send the logs and the files of a run to a folder or a drive, see [Drive integration](/ci/docs/drive-integration).
- `--out DIR`: with `--node`, copy the files the job wrote into DIR.
- `--json`: the answer as JSON.
- `--job-timeout T`: stop the job after T; it counts as failed.
- `--on-finish A`, `--on-fail A`, `--on-any A`, `--on-check A`: what azci does when the job ends: `resume`, `notify` or `exec:SCRIPT`. `--check-every T` sets how often azci looks (10m by default, 0 turns it off). `--max-resumes N` caps the wakes of one job (3 by default).
- `--on-push`, `--remote NAME`, `--every SECONDS`, `--once`, `--accept ACCOUNTS`, `--hook PORT`, `--comment`: the service that runs new commits.

`azci wait CODE [CODE ...]`: `--timeout T`, `--any`, `--all` (default), `--json`. Exit codes: 0 passed, the exit code of the job (or 1) failed, 130 cancelled, 10 still running.

`azci logs CODE`: `-f` or `--follow`, `--tail N`, `--since T` (`90s`, `30m`, `2h`, `1d`), `--timestamps` (UTC, to the second).

`azci status [CODE]`: the jobs that run and the newest ten, or one job or one CI run. `azci status --node NAME` shows a machine of the network.

`azci cancel CODE`: stops a job, or a CI run and the jobs it started.

`azci watch [CODE]`: `--json`, `--timeout T` (exit 10 when it ends first), `--hook COMMAND`, `--allow cancel`. The hook reads one JSON object on stdin and may answer with `{"say": "a line", "cancel": [codes]}`. Exit 0 when the jobs passed, 1 when one failed, 130 for a cancelled run.

## Limits

- The log of a job on another machine comes to this machine while the job runs, once a second and compressed.
- azci keeps 4 GiB of the disk free, at most a tenth of it (`azci set disk-keep-free SIZE`). Below that the files of finished jobs go, and a new job waits for a machine with room.
- The log of a single command stays 10 minutes when it passed and 7 days when it failed. `azci set logs-passed-minutes N` and `azci set logs-failed-days N` change that. A log that you read stays longer. The logs of a workflow run stay 14 days (`azci set runs-days N`).
- Finished jobs hold at most 8 GiB together. The oldest go first. `[jobs] max_mb` in `ci.toml` changes the size.
- The watcher service runs at most 2 runs at once. A commit that finds both places taken runs at a later look.
- A look asks `gh` for the author of at most 10 new pull request heads.
- A job runs offline. Put what it needs into the files git tracks, or into tools, see [Tools](/ci/docs/tools).

## Works with

- [Workflows](/ci/docs/workflows): `azci run ci:push` runs the CI files of your repository.
- [Machines](/ci/docs/machines): `--node` and `split --node`.
- [Agents](/ci/docs/agents): the same commands for a coding agent.

## More

Back to the [WASM CI documentation](/ci/docs).
