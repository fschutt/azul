# Workflows

## What it is

`azci` reads your GitHub workflow files and runs their jobs on your machines. `azci check` tells you first which jobs can run, `azci plan` tells you where each one would go, and `azci run ci:push` runs them. The workflow files stay as they are.

## How it works

`ci:push` stands for every file of `.github/workflows` that a push to this branch starts, read by its `on:` and its branch filters. `ci:pr`, `ci:schedule`, `ci:dispatch` and the other events a file names work the same. A repository of Forgejo or Gitea has its files in `.forgejo/workflows` or `.gitea/workflows`: azci reads the first of the three folders that has any.

Every job whose `needs` are done starts at the same time, up to the free slots. Each is a job of its own with its own code, and what a job uploads goes to the jobs that need it. The whole run has a code too: `status`, `watch` and `cancel` take it.

A job that passed on the node with the same workflow, the same files, tools and engine starts once. The line says `unchanged since run CODE`. A job that publishes or deploys always runs.

A job goes to the node that holds a directory cache for it, else to the node that ran it last, else to the node with the most room. The job with the longest chain of jobs behind it starts first. A job that a machine turned away goes to another one. A job that had begun on a machine that stops answering for three minutes has failed, and so has the run: it does not start again by itself. When the machine comes back, `azci status CODE` shows what it says of the job as late, and the end of the job stays as it is.

A step that sends something out (a release, a package, a signature) is left out, and the other steps of its job run. The job ends as `partly`, the run names what it left out, and the exit code is 3. A step that belongs to GitHub alone gets a line in [azci.json](/ci/docs/azci-json) (`pass_without`), and the job passes without it.

A job is left out, and the run names it with its reason, when it reads what only GitHub has, needs a tool the store lacks, or needs a machine of another system.

A step that uses more memory than the job may have ends red as `out of memory`. On Linux all steps of a machine together get 85 percent of its memory.

## Set up

1. Install azci, see [Install](/ci/docs/install).
2. In your repository, find out what can run:

```bash
azci check
```

3. Read the verdicts. Each job gets one:
   ready for the WASM lane, needs a tool the store does not have, needs a native node, GitHub-only, or cannot be told from the file alone. Every blocker names its step, the exact command or `uses:` action, why it blocks and what fixes it.
4. Run the files of a push:

```bash
azci run ci:push
```

## Use it

Check one file, or the files of a pull request:

```bash
azci check .github/workflows/ci.yml
azci check ci:pr
```

Judge a file for a manual run with an input:

```bash
azci check .github/workflows/ci.yml --event workflow_dispatch --input run_mode=deploy
```

A job or step whose `if` is false for that run is skipped, and the report says how many.

Show where each job would go, and why:

```bash
azci plan .github/workflows/ci.yml --explain
```

With an empty network, `plan` shows what this machine alone can do. A command can be planned too:

```bash
azci plan --seconds 120 -- 'cargo test'
```

See the plan of a push without running it:

```bash
azci run ci:push --dry --json
```

Run every job on one machine:

```bash
azci run ci:push --node box
```

Hand a secret to the steps that name it:

```bash
azci run ci:push --secret DEPLOY_TOKEN
```

## A job for your own machines only

azci sets the variable `CI_HOME` in every run. A job with this condition runs on your machines and starts no runner at GitHub, where the same file shows it as skipped:

```yaml
jobs:
  test:
    if: vars.CI_HOME == 'azci'
    runs-on: ubuntu-24.04
```

## Actions of the marketplace

A step with `uses: OWNER/REPO@VERSION` runs its action. JavaScript actions and composite actions run in the guest of the step, with the secrets that the step names and with the GitHub API when the step hands over the token of the job. azci fetches an action once, keeps it by its commit, and writes the commit into the run. `azci check` names every action whose version is a branch or a tag: a full commit always means the same code. When a tag names another commit than before, the job is held until you [approve it](/ci/docs/azci-json).

`actions/download-artifact` gives a step the artifacts of its own run. A workflow without `permissions:` may only read from the GitHub API that azci answers: a job that makes a release or starts a workflow names its right. The caches, the artifacts, the checkout and the setup actions of GitHub are done by azci itself.

## Docker

`docker run` in a step and `container:` of a job run on the tools of the store: `python:3.13` is the Python of the store, `node:24` its Node, `ubuntu`, `debian` and `alpine` are a shell with the usual programs. The command gets the folders of `-v` (below the folder of the job, or named volumes), the variables of `-e` and `--env-file`, the folder of `-w` and the program of `--entrypoint`, and its exit code is the one of `docker run`.

A tag that asks for another version than the store has is told in the result, for example `python:3.11 runs as python 3.13`. Name your own images in `azci.json`:

```json
{
  "version": 1,
  "images": {
    "acme/ci": ["git", "python"],
    "node:20": { "tools": ["node", "npm"], "first": "node", "always": true }
  }
}
```

## GitHub

`api.github.com` answers from this machine: the runs and artifacts are those of azci, a release is a folder, a comment and a label are kept in a file, and `POST .../dispatches` starts a run here. The job gets a `GITHUB_TOKEN` that counts for this run only. `gh` works the same way: it reads runs, releases, pull requests, issues, labels and checks, and what it makes is kept here. `git push` to the repository of the job goes into a store of azci on this machine, so the next step, `gh pr create` and the jobs behind it see the branch, and your clone stays as it is. The result of a step says what it wrote and where that is. A call that azci does not know gets status 501 with its name, and nothing is done. `azci run --secret GITHUB_TOKEN` sends the calls of an action to GitHub itself.

## Services

`services:` starts the servers of a job in WASM. `redis` and `valkey/valkey` run as Valkey 9.2, and the run says so when the workflow names another version. A job on a runner reaches a service at `localhost` by its `ports:`, a job with `container:` by its name. The ports are open to this job only, and nothing of them is a port of your machine. A server that a step starts itself listens on `localhost` for the commands of that step, and ends with it.

## The network of a job

A job starts without a network. It reaches the hosts that [azci.json](/ci/docs/azci-json) names, over https. Without that file the hosts that the workflows and the lock files name are open for the run.

Deploy the pages of the workflow to your own servers. The folder of `actions/upload-pages-artifact` goes to the network of [azproxy](/pages/proxy/docs) in place of `actions/deploy-pages`:

```bash
azci run ci:push --pages-to home/www.example.org
```

Run the steps of one job:

```bash
azci job .github/workflows/ci.yml test
azci job .github/workflows/ci.yml test --assume build=./build-out
```

The jobs it waits for are assumed done, and a step that publishes is left out: the job ends with 3 and the word `partly`. `--keep-going` runs the later steps after a failure.

See what a workflow uses, or write its jobs as scripts:

```bash
azci inventory .github/workflows/ci.yml
azci export .github/workflows/ci.yml --dir scripts --job test
```

<!-- scene: check-then-run -->

## Reference

- `azci check [FILE.yml | ci:EVENT]`: `--json`, `--plan`, `--event NAME`, `--input NAME=VALUE`, `--manifest FILE`, `--no-called`, `--bust-cache NAMES`. Exit 0, or 3 when a job fits none of the nodes.
- `azci plan [FILE.yml]`: `--steps`, `--explain`, `--json`, `--all`, `--network none|fake:FILE.toml`, `--costs FILE`, `--like JOB`, `--seconds N`, `--event`, `--input`. A made-up network is a file of `[[node]]` entries with `name`, `count`, `os`, `arch`, `cores`, `memory_gb`, `speed`, `link_mbps`, `tier`, `native`, `tools`, `pool`, `start_delay_s`, `queue_delay_s` and `same_os`.
- `azci run ci:EVENT | FILE.yml`: `--input NAME=VALUE` (a run of `workflow_dispatch`, with the file), `--ref REF`, `--as FULLREF` (run the commit as what was pushed to `refs/heads/main` or `refs/tags/v1`), `--base BRANCH` with `--as refs/pull/7/merge`, `--node NAME|here`, `--parallel N`, `--secret NAME`, `--logs-to PLACE`, `--artifacts-to PLACE`, `--pages-to NETWORK[/HOST]`, `--pages-percent N`, `--dry`, `--no-cache`, `--bust-cache NAMES`, `--manifest FILE`.
- `azci job FILE.yml JOB`: `--assume JOB=DIR`, `--collect DIR`, `--native`, `--forge NODE`, `--keep-going`, `--cell VALUE`, `--unknown run|skip`, `--json`.
- `azci inventory FILE.yml`: jobs, longest chain, programs, actions.
- `azci export FILE.yml --dir D --job ID`: scripts of the Linux cells, and `D/steps.txt` with a line for each job.

Exit codes of `azci job`, `azci run ci:push` and `azci watch RUN`: 0 when everything passed, 1 when something failed, ran out of its time or was lost, or a file you asked for did not arrive, 3 when a step or a job was left out or could not run here, 130 when it was cancelled.

## Limits

- A job that names a secret, a step that publishes, or assumed files over 20 MiB stay where they are when `azci job` runs, and the message says which rule.
- A step that needs a native machine goes to one that allows it, see [Machines](/ci/docs/machines).
- `check` reads a filter on changed files as matching.

## Works with

- [Run and watch](/ci/docs/run-and-watch): the commands for a single job.
- [Cache](/ci/docs/cache): unchanged jobs and directory caches.
- [Tools](/ci/docs/tools): a tool the store lacks shows up at the end of the check.

## More

Back to the [WASM CI documentation](/ci/docs).
