# WASM CI documentation

## What it is

WASM CI runs your builds and tests on the machines you already own: a server, a desktop, a laptop. The program is Azlin CI, `azci`. You put `azci run` in front of a command, get a short job code back, and use the code to wait for the result or read the output. Jobs run in WASM, offline, in a copy of the files git tracks. Cloud runners take only the overflow.

`azci` is one file. Started from the desktop it opens a window. In a terminal it is a command line. `azci mcp` serves it to a coding agent.

![Job lifecycle from git checkout through scheduling to execution, log streaming, and artifact retrieval](/docs-flow/ci/run.svg)

![Joining a mesh network: the new machine requests access, both hosts compare the 6-digit code and fingerprint, and the owner accepts](/docs-flow/ci/network.svg)

## Start in 5 minutes

Install it:

```
curl -fsSL https://ci.azlin.io/install.sh | bash
```

In PowerShell, the same address gives the script for PowerShell:

```
irm https://ci.azlin.io/install.ps1 | iex
```

To read the script first, download it, look at it, and run it:

```
curl -fsSLo install.sh https://ci.azlin.io/install.sh
less install.sh
bash install.sh
```

Run a command as a job, wait for it, and read its output:

```
azci run -- 'echo hello'
```

```
k7m-q2xw-9bn
```

```
azci wait k7m-q2xw-9bn
```

```
job k7m-q2xw-9bn: passed, 0.1 s
```

```
azci logs k7m-q2xw-9bn
```

```
hello
```

Run the CI files of your repository the same way: `azci check` says which jobs can run here, `azci run ci:push` runs them.

## Guides

- [Install](/ci/docs/install): the install scripts, the checks they make, the folder they write to.
- [Run and watch](/ci/docs/run-and-watch): run, wait, logs, cancel, files, split, and a service that runs every new commit.
- [Workflows](/ci/docs/workflows): run your GitHub workflow files, check and plan them first.
- [azci.json](/ci/docs/azci-json): the hosts, the secrets and the pages of the jobs of a repository.
- [Machines](/ci/docs/machines): add machines, join them into a network, spread jobs over them.
- [Native jobs](/ci/docs/native): the few jobs that need Linux itself, each in a closed box.
- [Cache](/ci/docs/cache): unchanged jobs, the compile cache, the shared cache and its signed entries.
- [Tools](/ci/docs/tools): the tool store, patched tools, a store of your own.
- [Secrets](/ci/docs/secrets): give a job only the secrets it names.
- [Agents](/ci/docs/agents): MCP tools, the skill, watching jobs from a coding agent.
- [Reports](/ci/docs/reports): the numbers of a run, the timeline, workarounds.
- [Prices and billing](/ci/docs/prices-and-billing): what a charged run costs and how you pay.
- [Drive integration](/ci/docs/drive-integration): files out of a job, and stores on AzDrive.

## Commands

`azci help` prints every command. `azci help COMMAND` or `azci COMMAND --help` prints the usage, examples and flags of one command.

- `azci run -- '<cmd>'`: start a command as a job and print its code.
- `azci run ci:push`, `azci run ci:pr`, `azci run FILE.yml`: run CI files as jobs.
- `azci status [CODE]`: list the jobs, or show one job or one CI run.
- `azci wait CODE`: wait for a job and end with its exit code.
- `azci logs CODE [-f] [--tail N] [--since 10m] [--timestamps]`: print the output of a job.
- `azci cancel CODE`: stop a job, or a CI run and its jobs.
- `azci files CODE` and `azci get CODE PATH [DEST]`: list and copy files of the work folder of a job.
- `azci split STEPS.txt [-j N] [--node A --node B]`: run one command per line as parallel jobs.
- `azci artifacts RUN [--to PLACE]`: fetch the outputs of a run.
- `azci check`, `azci plan`, `azci job`, `azci inventory`, `azci export`: read and run workflow files.
- `azci network`, `azci join`, `azci leave`, `azci node`, `azci list`, `azci install --ssh`: machines.
- `azci node add <user@host> --key <file>`: Install azci on a Linux machine over ssh.
- `azci node ls`: List the nodes and their addresses.
- `azci node accept NAME CODE`: Approve a pending host using its 6-digit `CODE`.
- `azci mesh ls`: List network members and reachability (`azci mesh status` prints local key, network, and settings).
- `azci forge add github:OWNER/NAME [--name N] [--branch B] [--workflow FILE] [--calls-per-hour N] [--parallel N]`: Register a repository as a forge node (defaults: `1000` API calls/hour, `4` concurrent runs).
- `azci credits topup AMOUNT [--method card|sepa|paypal|usdc] [--wait T]`: Purchase credits in the browser and wait for confirmation (default `15m`).
- `azci advise [FILE.yml | FOLDER] [--rules] [--json]`: Suggest workflow and `Cargo.toml` optimizations without modifying files (`--rules` lists checks such as timeouts, caches, incremental builds, `cdylib`/`rlib` separation, and pinned actions).
- `azci cache ...`, `azci tool ...`, `azci secret ...`: cache, tools, secrets.
- `azci mcp`, `azci skill`, `azci watch`, `azci watch-github`, `azci hooks`: agents.
- `azci report`, `azci metrics`, `azci explain`, `azci workaround`, `azci bench`, `azci trace`: numbers and proofs.
- `azci credits`: balance and spend limits.

## The job

A job runs `bash -c <cmd>` in a copy of the files git tracks, at `/work`, offline. It finds `CI`, `GITHUB_REPOSITORY`, `GITHUB_SHA`, `GITHUB_REF`, `GITHUB_ENV` and `GITHUB_OUTPUT` as on GitHub. Tools that the job needs come from the tool store.

The code is printed alone on stdout, so `CODE=$(azci run -- 'cargo test')` holds it.

Options of `azci run`:

- `--use PKG`: add a Wasmer package, a file such as `./NAME.webc`.
- `--tool NAME`: add a program of the tool store.
- `--engine E`: `wasmer:cranelift` (the default), `wasmer:singlepass`, `wasmer:llvm` or `wasmer:v8`.
- `--node NAME`: run on that machine of your network.
- `-n NAME`: the network the job runs in.
- `--secret NAME`: give the job a secret.
- `--logs-to PLACE`, `--artifacts-to PLACE`: send the logs and files of a run to a folder or a drive.
- `--attach`: show the log until the job ends and exit with its exit code.
- `--and-wait`: wait for the job and print the answer of `wait`.

## Exit codes

- `azci wait`: 0 passed, the exit code of the job (or 1) failed, 130 cancelled, 10 still running when `--timeout` ended.
- `azci run` of CI files: 0 when every job passed, 1 when a job failed, 3 when a job is left unrun.
- `azci check` and `azci plan`: 0, or 3 when a job fits none of the nodes.

## Variables

- `AZCI_HOME`: where the jobs and the files of the node are kept. By default the jobs are in the data folder of your user, for example `~/.local/share/azci`, and the files of the node are in `~/.azlin/ci`.
- `AZCI_TOOLS=S`: take every tool from the store S.
- `AZCI_MASTER_URL`: another master for the tool store.
- `AZCI_WASMER`: the wasmer program to use.
- `AZCI_AGENT=off` or `on`: answer as to a person, or as to an agent, whatever the caller is.
- `AZCI_METRICS=off`: stop measuring steps.
- `AZCI_RUSTC_CACHE=off`: turn the compile cache off.
- `AZCI_LAN=off`: turn the announcement and the discovery on the local network off.
- `AZCI_SERVICE=off`: `install`, `network create` and `join` leave the service to you.

## Works with

- [AzDrive](/apps/drive): tool stores can live on your Drive, and files of jobs come out through `azci get`. See [Drive integration](/ci/docs/drive-integration).
- [AzWorkspace](/apps/workspace): lists your machines, answers requests to join, and installs azci on a server.
- [Azlin CI download page](/ci/ctl): the `azci` program as a file.
- Coding agents such as Claude Code: [Agents](/ci/docs/agents).
