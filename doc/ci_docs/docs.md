# WASM CI documentation

## Install

`install.sh` installs azci on this machine. One command downloads it and runs it:

```
curl -fsSL ci.azlin.io/install.sh | bash
```

In PowerShell, the same address gives the script for PowerShell:

```
irm ci.azlin.io/install.sh | iex
```

To read the script first, download it, look at it, and run it:

```
curl -fsSLo install.sh ci.azlin.io/install.sh
less install.sh
bash install.sh
```

The script picks the build for this machine and checks the file before it installs it. [Install](/ci/docs/install) has the checks, the folder and the settings of the script.

## Guides

- [Install](/ci/docs/install): the install scripts, the checks they make, the folder they write to.
- [Run and watch](/ci/docs/run-and-watch): run, wait, logs, cancel, files, split, and a service that runs every new commit.
- [Workflows](/ci/docs/workflows): run your GitHub workflow files, check and plan them first.
- [Machines](/ci/docs/machines): add machines, join them into a network, spread jobs over them.
- [Cache](/ci/docs/cache): unchanged jobs, the compile cache, the shared cache and its signed entries.
- [Tools](/ci/docs/tools): the tool store, patched tools, a store of your own.
- [Secrets](/ci/docs/secrets): give a job only the secrets it names.
- [Agents](/ci/docs/agents): MCP tools, the skill, watching jobs from a coding agent.
- [Reports](/ci/docs/reports): the numbers of a run, the timeline, workarounds.
- [Prices and billing](/ci/docs/prices-and-billing): what a charged run costs and how you pay.
- [Drive integration](/ci/docs/drive-integration): files out of a job, and stores on AzDrive.

## Run

`azci help` prints the commands with their options. A job finds `CI`, `GITHUB_REPOSITORY`, `GITHUB_SHA`, `GITHUB_REF`, `GITHUB_ENV` and `GITHUB_OUTPUT` as on GitHub, and has no network. Wasmer arrives from the tool store by itself when the first job needs it.

- `azci`: Open the window.
- `azci run [--use PKG] [--tool NAME] [--engine E] [--node N] [--secret NAME] -- '<cmd>'`: Copy the git checkout, start a job, print its code, like `abc-defg-hij`.
- `azci status [CODE]`: List the jobs, or show one job or one CI run.
- `azci wait CODE`: Wait for a job, and end with its exit code.
- `azci logs CODE [-f] [--tail N] [--since 10m] [--timestamps]`: Print the output of a job: all of it, its last N lines, or the lines of the last 10 minutes. `-f` follows it until the job ends.
- `azci cancel CODE`: Stop a job or a CI run.
- `azci files CODE`: List the files in the work folder of a job, also while it runs.
- `azci get CODE <path> [dest]`: Copy one file out of the work folder.
- `azci split <steps.txt> [-j N] [--node A --node B]`: Run one command per line as parallel jobs, over several nodes if given. What they write comes back into one local job.
- `azci artifacts <run> [--to <place>]`: Fetch the outputs of a run.

Logs stream to this machine by default. `--logs-to` and `--artifacts-to` send the logs and the files of a run to a folder or a drive. A failed run keeps its logs, up to 1 GB for each place. Files over 100 MB in all stay on their node until they are asked for.

## Watch

- `azci run ci:push --on-push`: Run every new commit of the remote as it arrives, from a service that runs as the user. `azci uninstall --watcher` takes the service away.
- `azci watch [CODE]`: Print one short line for each change of every job that runs, of one job or of one CI run. `--hook COMMAND` runs COMMAND when a job fails or finishes.

The service asks the remote with `git ls-remote` every 60 seconds, runs `ci:push` for a new commit of a branch and `ci:pr` for a new commit of a pull request, and stops the run that the same ref has going. The commits that are there when it starts are left alone. `--remote`, `--every` and `--once` choose the remote, the seconds between two looks and a single look.

## Plan

`check` reads the CI files that an event runs and gives each job one verdict: ready for the WASM lane, needs a native node, needs a tool added to the store, or GitHub-only. For every blocker it names the step, the exact command or action, why it blocks and the fix. Without a node, `plan` shows what this machine alone can do. `--network fake:<file>` reads a small file of made-up nodes, so a plan can be tried before a machine is added.

- `azci check [file.yml | ci:push | ci:pr] [--manifest FILE] [--plan] [--json]`: Say which jobs of the CI files can run here and what blocks the others. With no argument it judges ci:push. Exit 0, or 3 when a job cannot run.
- `azci plan [file.yml] [--manifest FILE] [--costs FILE] [--network none|fake:<file.toml>] [--explain] [--json]`: Show where each job would go if it were submitted now, and why.
- `azci plan -- '<command>'`: Show where this command would go right now, node by node.

## Workflows

`job` runs the steps of one job of a workflow file. The jobs it waits for are assumed, not run, and a step that publishes is never run. `--keep-going` goes on after a failure. The workflow file is read as it is, and never changed.

- `azci job <file.yml> <job> [--assume JOB=DIR] [--native] [--keep-going] [--json]`: Run the steps of one job of a GitHub workflow file. The jobs it waits for are assumed.
- `azci inventory <file.yml>`: Show what a workflow uses: jobs, longest chain, programs, actions. Nothing is run.
- `azci export <file.yml> --dir D --job ID...`: Write the steps of jobs as scripts. Nothing is run.

## Machines

A node gets the files git tracks. Build caches stay on the node. A step that must run natively goes to a machine that allows it. In a steps file, `@macos` in front of a program marks such a step. A step needs a native machine for one of five reasons:

- `wasm-lib-fails`: a library or tool that does not run in WASM today.
- `graphics`: a test that needs a real window, a GPU or a graphics library.
- `os-sdk`: the Apple SDK, codesign, xcrun and the like.
- `memory`: a crate over the 4 GiB limit of a wasm32 guest.
- `kernel`: a step that needs a kernel feature, such as a mount.

The commands:

- `azci node add <user@host> --key <file>`: Install azci on a Linux machine over ssh.
- `azci node ls`: List the nodes and their addresses.
- `azci network create NAME [--name MACHINE]`: Create the network of this machine and start its service. `azci network` shows it, and `azci network remove MACHINE` takes a machine out of it.
- `azci join NAME [--lan | --ssh USER@HOST | --at ID@IP:PORT]`: Ask to join the network NAME. A person accepts on a machine of that network.
- `azci leave`: Take this machine out of its network.
- `azci install --ssh USER@HOST --key FILE`: Put azci on a Linux machine over ssh, start its service and join it to the network of this machine.
- `azci uninstall`: Take the service of this machine away, with the firewall rule that azci made for its port.
- `azci native allow macos`: Let this Mac run native steps. They are off until allowed; `forbid` turns them off.

## Cache and tools

The compile cache answers a step that ran before with the same inputs. `suggest` finds the folders worth a cache, such as `node_modules`. `gc` and `purge` delete the oldest entries, or all of them. `sync` copies the entries one machine has and another lacks.

A tool is a program of the tool store, built to run in WASM. A patched tool is marked in the list, with the reason. `fetch` puts tools in the local cache. `replicate` copies a store into another one. `AZCI_TOOLS` names a store, and azci then uses that one only.

- `azci cache stats|gc|purge|env|sync|suggest`: Show the compile cache, clean it, and find the folders worth caching.
- `azci tool ls|fetch|replicate`: List the tools of this machine, get tools, copy a store into another.

## Secrets

A job gets only the secrets it names. The narrowest scope wins: runner, environment, repository, organization.

- `--secret NAME`: Name a secret, once for each one the job needs.
- `--repo R` and `--env E`: Add the secrets of that repository or environment.
- `--store NAME`: Take the secrets from that store, for this run only.
- `azci secret ...`: Keep secrets in stores, with scopes.

## Agents

A coding agent starts jobs with the same commands. It gets a job code at once, and waits in the background. `azci_run`, `azci_wait`, `azci_logs` and `azci_cancel` take `node`, the same word as `--node`: the machine that runs the job.

- `azci mcp`: Serve the tools azci_run, azci_wait, azci_logs, azci_cancel, azci_watch_github and azci_credits to an agent, on stdin and stdout. `claude mcp add azci -- azci mcp` registers it with Claude Code.
- `azci skill claude [--to FILE]`: Print the skill that tells an agent how to use azci, or write it to a new file.

## Analysis

Every step is measured: wall time, CPU, memory and the longest waits. One HTML file shows a timeline, with a lane for each node and job. The numbers are numbers and ids only, never a command line, a variable or a path. What looks like a secret is dropped. At most 2 KB a second leave a node. Measuring is off with `[metrics] off = true`, or with `AZCI_METRICS=off`.

A workaround is a documented change that lets an unmodified workflow run in WASM. A run says which ones a step used, and whether the result is the same or approximated. `workaround ls` lists them with what each looks for, and `workaround prove` runs a fixture for each one.

- `azci report [run] [--html]`: Show what the numbers of a run say, or write one HTML file with a timeline.
- `azci metrics CODE`: Show the numbered records of a job on this machine.
- `azci workaround ls|prove`: List the workarounds and what each looks for, or run the proof of each.
- `azci explain <run>`: Show the workarounds a run used, and what each looks for.
- `azci bench machine|time|cost`: Measure a machine, time a command, or work out a cost from list prices.
- `azci trace record|replay|static`: Show which files each step reads and writes, and the schedule if steps started early.

## Works with

- [AzDrive](/apps/drive): tool stores can live on your Drive, and files of jobs come out through `azci get`. See [Drive integration](/ci/docs/drive-integration).
- [AzWorkspace](/apps/workspace): reads the JSON of `azci mesh --json`.
- [Azlin CI download page](/ci/ctl): the `azci` program as a file.
- Coding agents such as Claude Code: [Agents](/ci/docs/agents).
