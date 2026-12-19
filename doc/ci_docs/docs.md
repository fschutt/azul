# WASM CI documentation

## Quick start

Azlin CI executes builds and tests inside WebAssembly on machines you control: the local computer, SSH servers, networked peer machines, and GitHub repository runners. `azci` submits jobs, schedules placement, streams logs, collects artifacts, and reads existing GitHub workflow files directly.

![Job lifecycle from git checkout through scheduling to execution, log streaming, and artifact retrieval](/docs-flow/ci/run.svg)

Install `azci`, run a command, wait for completion, and inspect its logs:

```
curl -fsSL ci.azlin.io/install.sh | bash
azci run -- 'echo hello'
azci wait abc-defg-hij
azci logs abc-defg-hij
```

`azci run` prints a job code (such as `abc-defg-hij`) used by subsequent commands. Run `azci check` to verify whether your workflow files can execute locally.

## Install

Install `azci` on Linux or macOS:

```
curl -fsSL ci.azlin.io/install.sh | bash
```

Or in PowerShell:

```
irm ci.azlin.io/install.sh | iex
```

To inspect the installer before running it:

```
curl -fsSLo install.sh ci.azlin.io/install.sh
less install.sh
bash install.sh
```

The installer selects the binary matching your host CPU, verifies file size and SHA-384 checksum (exiting with `1` and making no changes on mismatch), and writes `$HOME/.local/bin/azci` without `sudo`, background services, or shell profile edits. Existing binaries are atomically replaced, keeping the previous copy at `azci.prev`. When run as `root`, it installs into root's home directory and reports the path.

Supported hosts are Linux x86-64, Linux arm64, and macOS Apple Silicon (unsupported hosts exit with an error). Output lists the detected platform, chosen download URL, `sha384 verified: <hex>`, install location, and `PATH` hint. Downloads rely on HTTPS/TLS from the host serving both the script and binary.

- `bash install.sh --list`: List available builds.
- `AZCI_VERSION=<version>`: Install a specific version.
- `AZCI_STORE_URL=<address>`: Download binaries from an alternate store URL.

## Run and watch

`azci help` prints the commands with their options. Jobs receive `CI`, `GITHUB_REPOSITORY`, `GITHUB_SHA`, `GITHUB_REF`, `GITHUB_ENV`, and `GITHUB_OUTPUT` like GitHub Actions, and run without network access. Wasmer is fetched automatically from the tool store on the first run.

- `azci`: Open the GUI window.
- `azci run [--use PKG] [--tool NAME] [--engine E] [--node N] [--secret NAME] -- '<cmd>'`: Snapshot the git checkout, start a job, and print its job code (such as `abc-defg-hij`).
- `azci status [CODE]`: List all jobs, or show one job or CI run.
- `azci wait CODE`: Block until a job finishes and exit with its exit code.
- `azci logs CODE [-f] [--tail N] [--since 10m] [--timestamps]`: Print job output (full, last `N` lines, or recent window); `-f` streams live output until completion.
- `azci cancel CODE`: Cancel a job or CI run.
- `azci files CODE`: List files in a job's workspace while running or after completion.
- `azci get CODE <path> [dest]`: Copy a file out of a job's workspace.
- `azci split <steps.txt> [-j N] [--node A --node B]`: Run each line as a parallel job (optionally across multiple nodes) and merge outputs back into one local job.
- `azci artifacts <run> [--to <place>]`: Download artifacts produced by a run.

Logs stream back to the local machine by default. `--logs-to` and `--artifacts-to` redirect outputs to a directory or drive. Failed runs retain logs up to 1 GB per destination. Artifacts totaling over 100 MB stay on the executing node until explicitly requested.

Monitor or trigger runs continuously:

- `azci run ci:push --on-push`: Poll the git remote in a user service and run new commits automatically (`azci uninstall --watcher` removes the service).
- `azci watch [CODE]`: Print one status line per state change across all jobs, a single job, or a run. `--hook COMMAND` runs `COMMAND` when a job ends or fails.

The watcher polls `git ls-remote` every 60 seconds, triggers `ci:push` on new branch commits and `ci:pr` on pull-request updates, cancels superseded runs on the same ref, and ignores commits already present at startup. Override defaults with `--remote`, `--every`, and `--once`.

## Plan

`check` evaluates workflow files triggered by an event and classifies each job as WASM-ready, requiring a native node, missing a store tool, or GitHub-only, printing the exact failing step, cause, and fix. Without remote nodes, `plan` evaluates local capacity only; `--network fake:<file>` simulates a node topology from a config file.

- `azci check [file.yml | ci:push | ci:pr] [--manifest FILE] [--plan] [--json]`: Validate workflow compatibility (defaults to `ci:push`). Exits `0` if runnable, or `3` if any job is blocked.
- `azci plan [file.yml] [--manifest FILE] [--costs FILE] [--network none|fake:<file.toml>] [--explain] [--json]`: Preview node placement and selection reasons for a workflow.
- `azci plan -- '<command>'`: Show node-by-node placement for a single command.

## Workflows

`job` runs the steps of one job in a workflow file without modifying the file. Prior dependency jobs are mocked (`--assume`) rather than executed, publishing steps are skipped, and `--keep-going` continues past step failures.

- `azci job <file.yml> <job> [--assume JOB=DIR] [--native] [--keep-going] [--json]`: Execute a single job from a GitHub workflow file.
- `azci inventory <file.yml>`: Inspect jobs, longest dependency chain, tools, and actions without executing anything.
- `azci export <file.yml> --dir D --job ID...`: Export job steps as shell scripts without running them.
- `azci advise [FILE.yml | FOLDER] [--rules] [--json]`: Suggest workflow and `Cargo.toml` optimizations without modifying files (`--rules` lists checks such as timeouts, caches, incremental builds, `cdylib`/`rlib` separation, and pinned actions).
- `azci context-pack [FOLDER] [--max-bytes N] [--out FILE]`: Bundle text files under a directory into a deterministic summary with byte counts, token estimates, and SHA-384 hashes while excluding and counting secrets, binaries, and oversized files locally.

## Machines

Nodes receive git-tracked files and retain build caches locally between runs. Steps marked `@macos` in a steps file require native execution on an enabled node. A step needs native execution for one of five reasons:

- `wasm-lib-fails`: a library or tool does not execute in WASM today.
- `graphics`: the step requires a real display, GPU, or graphics library.
- `os-sdk`: the step invokes platform SDK tools such as `codesign` or `xcrun`.
- `memory`: the build exceeds the 4 GiB wasm32 guest memory limit.
- `kernel`: the step requires kernel-level features such as mounts.

Node and network management commands:

- `azci node add <user@host> --key <file>`: Install azci on a Linux machine over ssh.
- `azci node ls`: List the nodes and their addresses.
- `azci network create NAME [--name MACHINE]`: Create a mesh network on this host and start its listener (`azci network` inspects it; `azci network remove MACHINE` removes a member).
- `azci join NAME [--lan | --ssh USER@HOST | --at ID@IP:PORT]`: Request membership in `NAME`; an existing member must approve on its side.
- `azci leave`: Disconnect this machine from its network.
- `azci install --ssh USER@HOST --key FILE`: Install `azci` on a Linux host over SSH, start its service, and join it to this network.
- `azci uninstall`: Remove the local service and its firewall rule.
- `azci native allow macos`: Permit native step execution on macOS (`forbid` disables it again).
- `azci node update NAME|--all [--binary FILE] [--dry-run]`: Upgrade `azci` on nodes after verifying signatures and SHA-384 checksums on both sides, running a smoke job, keeping `~/.local/bin/azci.prev`, and waiting for active jobs to drain.
- `azci node ignore-version NAME [--for DAYS | --forever | --clear]`: Suppress version-mismatch warnings for a node.
- `azci node discover`: List LAN peers announcing `azci` (`azci node announce` advertises this host until stopped; `azci node add USER@NAME --lan --host-key SHA256:HASH --key FILE` registers an announced host).
- `azci kvm test [--keep] [--json]`: Check KVM readiness (`/dev/kvm`, CPU flags, user groups, and a 512-byte `qemu-system-x86_64` boot check if installed). `azci kvm setup --print --user NAME` and `azci kvm teardown --print --user NAME` print the commands without executing them.

Commands requiring `/dev/kvm` schedule only onto nodes configured with `kvm = true`; `check` and `plan` report this constraint.

## Your own network

A mesh network connects machines you own to share CI jobs. Each machine belongs to one network at a time, and the creator holds the owner key used to approve new peers. Members discover one another over LAN, SSH, or an explicit peer ID and IP/port.

![Joining a mesh network: the new machine requests access, both hosts compare the 6-digit code and fingerprint, and the owner accepts](/docs-flow/ci/network.svg)

Initialize a network on the first host and join from additional machines:

```
azci network create home
azci join home --lan
azci node requests
azci node accept desktop 123456
```

`join` waits up to 10 minutes while displaying a 6-digit code and key fingerprint. Compare both values on the approving host before accepting. Joining a new network moves a machine off its previous network.

- `azci network create NAME [--name MACHINE]`: Create a network and start the local service. `NAME` uses lowercase letters, digits, hyphens, and dots (up to 32 characters).
- `azci network [--json]`: Show network name, short ID, and member machines.
- `azci network remove MACHINE`: Remove a machine from the network (must run on the owner-key host).
- `azci join NAME [--lan | --ssh USER@HOST [--key FILE] | --at ID@IP:PORT] [--id SHORT] [--name MACHINE]`: Request to join a network (`--id` disambiguates duplicate names).
- `azci node requests`: List pending join requests with codes and fingerprints.
- `azci node accept NAME CODE`: Approve a pending host using its 6-digit `CODE`.
- `azci node refuse NAME`: Reject a pending join request.
- `azci node ask NAME CODE`: Forward a join request seen by a non-owner member to the owner-key host.
- `azci list [--json]`: List SSH nodes and network peers with online status.
- `azci remove NAME --ssh | --mesh`: Remove a host from the list (`--ssh` forgets the local entry while leaving `azci` installed remotely).
- `azci mesh ls`: List network members and reachability (`azci mesh status` prints local key, network, and settings).
- `azci mesh serve [--name NAME] [--port N]`: Run the mesh listener in the foreground instead of as a background service.
- `azci set port N`: Change the listener UDP port (default `7477`, valid range `1024..=65535`) and update the firewall rule.
- `azci set disk-max SIZE`: Cap cache and job storage disk usage (e.g., `20G`, `512M`).
- `azci set relay URL|off`: Configure a custom HTTPS relay URL (`off` by default).
- `azci set compiled-modules local|signed`: Choose between locally compiled modules or the signed precompiled module list (`signed` by default).
- `azci update [--apply | --rollback]`: Show node versions; `--apply` installs the latest owner-signed release after hash/size/smoke verification, and `--rollback` restores `azci.prev`.
- `azci update --publish FILE [--version V] [--target T]`: Sign and publish a release binary from the owner-key host.

Pass `--firewall ask|yes|no` to `network create`, `join`, `set port`, and `uninstall` to prompt before modifying firewall rules, apply automatically, or print the required command instead.

## Forge nodes

A forge node delegates individual commands to GitHub Actions runners via a configured repository. `azci` authenticates solely through the `gh` CLI login and tracks API call budgets.

```
azci forge add github:me/ci --name ci
azci forge run ci main ubuntu-latest 'cargo test'
azci forge wait ci 123456789
azci forge log ci 123456789
```

- `azci forge add github:OWNER/NAME [--name N] [--branch B] [--workflow FILE] [--calls-per-hour N] [--parallel N]`: Register a repository as a forge node (defaults: `1000` API calls/hour, `4` concurrent runs).
- `azci forge ls`: List registered forge nodes.
- `azci forge run NODE REF RUNNER 'CMD' [--artifacts 'GLOBS'] [--codegen] [--lineage NAME]`: Dispatch a command to `remote.yml` on the specified runner and print its run ID.
- `azci forge status NODE RUN`: Show status for a run.
- `azci forge wait NODE RUN [--poll 60]`: Wait for completion (exit `0` passed, `1` failed, `2` still running).
- `azci forge log NODE RUN [LINES]`: Fetch logs for a run.
- `azci forge download NODE RUN DIR`: Download artifacts from a run.
- `azci forge delete NODE run RUN` and `azci forge delete NODE ref BRANCH`: Delete a run or remote branch.
- `azci watch-github RUN --repo OWNER/NAME [--check-every T] [--then-resume]`, or `azci watch-github URL`: Track a GitHub Actions run as a local job using conditional polling (default interval `10m`, clamped between `1m` and `1h`).

## Cache and tools

The compile cache reuses prior build outputs when inputs match. `suggest` recommends cacheable directories such as `node_modules`, `gc` and `purge` evict oldest or all entries, and `sync` replicates missing entries between machines.

Tools in the tool store are WASM-compiled binaries; modified builds note why they were customized. `fetch` populates the local cache, `replicate` mirrors a store, and `AZCI_TOOLS` pins a custom store location.

- `azci cache stats|gc|purge|env|sync|suggest`: Inspect, clean, sync, and configure the compile cache.
- `azci tool ls|fetch|replicate`: List local tools, prefetch from a store, or mirror a store.

## Secrets

A job receives only the secrets it names. The narrowest scope wins: runner, environment, repository, organization.

- `--secret NAME`: Pass a secret into the run (repeatable).
- `--repo R` and `--env E`: Include secrets scoped to that repository or environment.
- `--store NAME`: Read secrets from a specific store for one run.
- `azci secret set NAME [--repo R | --env E | --runner R]`: Store a secret at the given scope.
- `azci secret get NAME`, `azci secret ls`, `azci secret rotate NAME`, `azci secret delete NAME --yes`: Manage stored secrets.
- `azci secret store [use NAME | delete NAME]`: List, select, or remove secret stores.

Local runs execute under runner scope `local`; remote runs use the target node's name.

## Agents

Coding agents launch jobs asynchronously with the same commands, receiving the job code immediately. `azci_run`, `azci_wait`, `azci_logs`, and `azci_cancel` accept a `node` argument matching `--node`.

- `azci mcp`: Expose `azci_run`, `azci_wait`, `azci_logs`, `azci_cancel`, `azci_watch_github`, and `azci_credits` over stdio MCP (`claude mcp add azci -- azci mcp` registers it with Claude Code).
- `azci skill claude [--to FILE]`: Print or write the Claude agent skill instructions.
- `azci hooks trust SCRIPT`: Approve a repository hook script under `.azci/hooks/` (`azci hooks pending` lists unapproved scripts; `azci hooks config` prints `[agent]` settings in `ci.toml`). Hook scripts in `$AZCI_HOME/hooks` (`on-finish`, `on-fail`, `on-lost`) run automatically if present.

## Analysis

Every step records wall time, CPU time, memory usage, and bottleneck waits, exportable as a multi-lane HTML timeline. Telemetry emits numbers and ids only, never a command line, variable, or path, redacts anything resembling a secret, and caps traffic at 2 KB a second per node. Disable metrics via `[metrics] off = true` or `AZCI_METRICS=off`.

Workarounds adapt unmodified workflow steps to run under WASM and report whether behavior is exact or approximated. `workaround ls` lists active rules and `workaround prove` verifies each against fixtures.

- `azci report [run] [--html]`: Summarize run metrics or export an HTML timeline.
- `azci metrics CODE`: Print recorded numeric metrics for a local job.
- `azci workaround ls|prove`: List available workarounds or run their fixture checks.
- `azci explain <run>`: Show which workarounds triggered during a run and why.
- `azci bench machine|time|cost`: Benchmark a node, time a command, or estimate cloud cost from list rates.
- `azci trace record|replay|static`: Record file reads/writes per step and model speculative scheduling.
- `azci regress list|run|tools|baseline`: Validate Wasmer builds (`--engine`, `--stock`, `--candidate`); `run` prints `ok`, `REGRESSION`, `DROPPABLE`, `STILL-NEEDED`, or `SKIP` (exiting `1` on regression), and `baseline --update --yes` updates baselines.

## Credits

Credits pay for Azlin cloud runs and metered storage at the network level. Jobs on your own nodes, team nodes, and forge nodes cost no credits. Charged runs print their cost in the result summary.

```
azci credits
azci credits topup 20 --method card
azci credits limit 20 --project azul
```

New networks start with a monthly spending cap of 5.00 for the network and 5.00 per project. Cloud jobs reserve a hold of 1.5x estimated cost (bounded by balance and caps), halt if exhausted, and refund unused balance on completion. Exceeding a cap or balance fails pre-flight with exit code `9` and prints the command to raise the limit. When metered storage hits zero balance or a cap, writes pause while reads continue.

- `azci credits [--project NAME] [--json]`: Show balance, limits, and recent charged runs.
- `azci credits topup AMOUNT [--method card|sepa|paypal|usdc] [--wait T]`: Purchase credits in the browser and wait for confirmation (default `15m`).
- `azci credits limit AMOUNT [--project NAME] [--yes]`: Set the monthly network or project cap (`--off` disables the limit).
- `azci credits redeem CODE`: Redeem a credit voucher code from a browser top-up.

Raising or disabling a limit requires an owner device and confirmation; agents and app grants can only lower limits.

## Reference

Environment variables read by `azci`:

- `AZCI_HOME`: Base directory for jobs; node state lives under `AZCI_HOME/node` (default `~/.azlin/ci`).
- `AZCI_WASMER`: Path to the `wasmer` binary.
- `AZCI_TOOLS=S`: Override the tool store (database path, directory, or HTTP store URL).
- `AZCI_AGENT=off|on`: Force human-readable (`off`) or agent (`on`) output mode.
- `AZCI_UPDATE_HINT=off`: Suppress node version-skew notices (or `[update] hint = false` in `ci.toml`).
- `AZCI_SERVICE=off`: Skip service installation during `install`, `network create`, and `join`.
- `AZCI_LAN=off`: Disable LAN mDNS/UDP discovery and announcements (or `[lan] off = true` in `ci.toml`).
- `AZCI_METRICS=off`: Disable metric collection and reporting.
- `AZCI_RUSTC_CACHE=off`: Disable the compile cache.
- `AZCI_CREDITS_URL`: Override the token server endpoint (default `https://pay.azlin.io`).

Exit codes: `azci wait` propagates the job's exit code; `azci check` exits `3` on blocked jobs; cloud runs blocked by balance or spending caps exit `9`.
