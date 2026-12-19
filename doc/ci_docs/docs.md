# WASM CI documentation

## Quick start

Azlin CI runs your builds and tests in WebAssembly on machines you own: this computer, servers over ssh, other computers of your network, and the runners of a GitHub repository. One program, `azci`, starts a job, plans where it goes and brings the logs and files back. It reads your GitHub workflow files as they are.

![A job flows from the git checkout through the plan to a machine, and its logs and files come back](/docs-flow/ci/run.svg)

Install azci, run a command, wait for it and read its output:

```
curl -fsSL ci.azlin.io/install.sh | bash
azci run -- 'echo hello'
azci wait abc-defg-hij
azci logs abc-defg-hij
```

`azci run` prints a job code, such as `abc-defg-hij`. Every later command takes that code. To see what your CI files would do here, run `azci check`.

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

The script picks the build for the CPU of this machine. It checks the size and the sha384 of the file. On a mismatch it stops with exit code 1 and changes nothing else. It never uses sudo, starts no service, does not change the shell profile and does not start azci.

The file goes to `$HOME/.local/bin/azci`. A new file is renamed over the old one in the same folder, and the old one stays as `azci.prev`. Run as root, the script installs into the home of root and says so.

The script covers Linux x86-64, Linux arm64 and macOS Apple Silicon. On any other system it says so and stops. It prints what it found, the build it chose with its address, the line `sha384 verified: <hex>`, the place of the file and how to put that folder on the PATH. It trusts TLS and the host, which serves both the script and the program.

- `bash install.sh --list`: Print every build in the list.
- `AZCI_VERSION=<version>`: Install another version.
- `AZCI_STORE_URL=<address>`: Take the files from another store.

## Run and watch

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

To follow jobs as they change:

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
- `azci advise [FILE.yml | FOLDER] [--rules] [--json]`: List what the workflow files and the `Cargo.toml` files of a folder leave on the table, each with the change that answers it. `--rules` prints the rules: a timeout, a cache, incremental builds, a cdylib next to an rlib, a pinned action, and more. The files stay as they are.
- `azci context-pack [FOLDER] [--max-bytes N] [--out FILE]`: Make one text of the text files of a folder, with its size, its tokens and its sha384. The same files give the same bytes. Secrets, binaries and big files are left out and counted. The pack stays on this machine.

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
- `azci node update NAME|--all [--binary FILE] [--dry-run]`: Replace azci on a node. The signed record of the file is verified, the sha384 is checked on both sides and a smoke job runs. The old program stays as `~/.local/bin/azci.prev`. It waits while a job runs there.
- `azci node ignore-version NAME [--for DAYS | --forever | --clear]`: Stop the line that says a node runs another azci.
- `azci node discover`: List the machines of the local network that announce azci. `azci node announce` makes this machine one of them until stopped. `azci node add USER@NAME --lan --host-key SHA256:HASH --key FILE` adds one by the name it announced.
- `azci kvm test [--keep] [--json]`: Tell whether this machine runs a virtual machine with KVM. It reads `/dev/kvm`, the CPU flags and the groups, and boots a 512-byte sector with `qemu-system-x86_64` when that is installed. `azci kvm setup --print --user NAME` and `azci kvm teardown --print --user NAME` print the lines that make or remove a user for a node; azci runs none of them.

A command that needs `/dev/kvm` runs on a node whose nodes file says `kvm = true`. `check` and `plan` say so.

## Your own network

A network is a group of your own machines that share jobs. A machine is in one network. The machine that creates the network holds its owner key and accepts new members. The members find each other on the local network, over ssh, or by a known id and address.

![A new machine asks to join, both screens show the same code, and the owner accepts](/docs-flow/ci/network.svg)

Create the network on the first machine, then ask to join from each other machine:

```
azci network create home
azci join home --lan
azci node requests
azci node accept desktop 123456
```

`join` waits up to 10 minutes. The joining machine prints its code and its fingerprint. A person compares them with the screen of the machine it asked, and accepts there. A machine in another network moves to the new one.

- `azci network create NAME [--name MACHINE]`: Create the network and start the service of this machine. NAME is lower case: letters, digits, hyphens and dots, at most 32 characters.
- `azci network [--json]`: Show the network: its name, its short id and its machines.
- `azci network remove MACHINE`: Take a machine out. It runs on the machine with the owner key.
- `azci join NAME [--lan | --ssh USER@HOST [--key FILE] | --at ID@IP:PORT] [--id SHORT] [--name MACHINE]`: Ask to join. `--id` picks one of two networks with the same name.
- `azci node requests`: On a member: who wants to join, with the code and the fingerprint of each machine.
- `azci node accept NAME CODE`: Accept a machine. CODE is the 6 digits the joining machine shows.
- `azci node refuse NAME`: Turn a machine away.
- `azci node ask NAME CODE`: Send a request from another member to the machine that holds the owner key.
- `azci list [--json]`: List your machines: those installed over ssh, and the members of the network with whether they are there.
- `azci remove NAME --ssh | --mesh`: Take a machine out of the list. An ssh machine is forgotten here and azci stays on it.
- `azci mesh ls`: The members and whether they are there. `azci mesh status` shows the key of this machine, its network and its settings.
- `azci mesh serve [--name NAME] [--port N]`: Run the listener in this terminal instead of the service.
- `azci set port N`: The UDP port of the listener. It is 7477 by default, from 1024 to 65535. The firewall rule moves to the new port.
- `azci set disk-max SIZE`: The most disk the caches and the files of jobs use, such as `20G` or `512M`.
- `azci set relay URL|off`: A relay of your own, an https address. It is off by default.
- `azci set compiled-modules local|signed`: Compile every module on this machine, or take the compiled modules that the signed list names. `signed` is the default.
- `azci update [--apply | --rollback]`: Show which azci each machine runs. `--apply` takes the newest release from a member; it is signed by the owner key, checked by hash and size, and run once before it is swapped in. `--rollback` puts `azci.prev` back.
- `azci update --publish FILE [--version V] [--target T]`: On the machine with the owner key: sign FILE as the release for a kind of machine.

`--firewall ask|yes|no` on `network create`, `join`, `set port` and `uninstall` says what happens to the firewall rule: ask once, run the command, or print it.

## Forge nodes

A forge node is a GitHub repository whose runners run one command at a time. azci signs in with the login of `gh` and reads the credential from nowhere else. It counts its own calls.

```
azci forge add github:me/ci --name ci
azci forge run ci main ubuntu-latest 'cargo test'
azci forge wait ci 123456789
azci forge log ci 123456789
```

- `azci forge add github:OWNER/NAME [--name N] [--branch B] [--workflow FILE] [--calls-per-hour N] [--parallel N]`: Add a repository as a node. The defaults are 1000 calls an hour and 4 runs in flight.
- `azci forge ls`: The forge nodes.
- `azci forge run NODE REF RUNNER 'CMD' [--artifacts 'GLOBS'] [--codegen] [--lineage NAME]`: Start a command of `remote.yml` on a runner and print the run id.
- `azci forge status NODE RUN`: One look at a run.
- `azci forge wait NODE RUN [--poll 60]`: Wait for a run. Exit 0 passed, 1 failed, 2 still running.
- `azci forge log NODE RUN [LINES]`: The log of a run.
- `azci forge download NODE RUN DIR`: The files of a run.
- `azci forge delete NODE run RUN` and `azci forge delete NODE ref BRANCH`: Remove a run or a branch.
- `azci watch-github RUN --repo OWNER/NAME [--check-every T] [--then-resume]`, or `azci watch-github URL`: Watch one GitHub Actions run as a job. It makes one conditional call every 10 minutes by default, from 1m to 1h.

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
- `azci secret set NAME [--repo R | --env E | --runner R]`: Keep a secret, with its scope.
- `azci secret get NAME`, `azci secret ls`, `azci secret rotate NAME`, `azci secret delete NAME --yes`: Read, list, rotate and delete secrets.
- `azci secret store [use NAME | delete NAME]`: List the stores, pick one, or delete one.

A job on this machine is the runner `local`. A job on a node is the runner with the name of the node.

## Agents

A coding agent starts jobs with the same commands. It gets a job code at once, and waits in the background. `azci_run`, `azci_wait`, `azci_logs` and `azci_cancel` take `node`, the same word as `--node`: the machine that runs the job.

- `azci mcp`: Serve the tools azci_run, azci_wait, azci_logs, azci_cancel, azci_watch_github and azci_credits to an agent, on stdin and stdout. `claude mcp add azci -- azci mcp` registers it with Claude Code.
- `azci skill claude [--to FILE]`: Print the skill that tells an agent how to use azci, or write it to a new file.
- `azci hooks trust SCRIPT`: Let a script of a repository (`.azci/hooks/`) run when a job ends. `azci hooks pending` lists the scripts that wait for your trust, and `azci hooks config` shows the `[agent]` settings of `ci.toml`. A script in `$AZCI_HOME/hooks` (`on-finish`, `on-fail`, `on-lost`) runs when it is there.

## Analysis

Every step is measured: wall time, CPU, memory and the longest waits. One HTML file shows a timeline, with a lane for each node and job. The numbers are numbers and ids only, never a command line, a variable or a path. What looks like a secret is dropped. At most 2 KB a second leave a node. Measuring is off with `[metrics] off = true`, or with `AZCI_METRICS=off`.

A workaround is a documented change that lets an unmodified workflow run in WASM. A run says which ones a step used, and whether the result is the same or approximated. `workaround ls` lists them with what each looks for, and `workaround prove` runs a fixture for each one.

- `azci report [run] [--html]`: Show what the numbers of a run say, or write one HTML file with a timeline.
- `azci metrics CODE`: Show the numbered records of a job on this machine.
- `azci workaround ls|prove`: List the workarounds and what each looks for, or run the proof of each.
- `azci explain <run>`: Show the workarounds a run used, and what each looks for.
- `azci bench machine|time|cost`: Measure a machine, time a command, or work out a cost from list prices.
- `azci trace record|replay|static`: Show which files each step reads and writes, and the schedule if steps started early.
- `azci regress list|run|tools|baseline`: Run the cases that guard azci against the Wasmer builds you name (`--engine`, `--stock`, `--candidate`). `run` prints one matrix: ok, REGRESSION, DROPPABLE, STILL-NEEDED or SKIP for each case, and exits with 1 on a REGRESSION. `baseline --update --yes` writes a new baseline.

## Credits

Credits pay for Azlin cloud runs and metered storage. They belong to the network of this machine. Runs on your own machines, team machines and external nodes are free. A charged run adds its cost to its result line.

```
azci credits
azci credits topup 20 --method card
azci credits limit 20 --project azul
```

Every network starts with a monthly limit of 5.00 for the network and 5.00 for each project, switched on. A cloud job takes a hold before it starts: 1.5 times its estimate, within the balance and both limits. The job stops at its hold, and the unused part returns at its end. A job beyond a limit or the balance ends before it starts, with exit code 9 and one line that names the limit and the command that raises it. Metered storage stops taking writes while the balance is empty or a limit is used up; reads go on.

- `azci credits [--project NAME] [--json]`: The balance, the limits and the cost of the latest charged runs.
- `azci credits topup AMOUNT [--method card|sepa|paypal|usdc] [--wait T]`: Pay into the balance in the browser and wait for the payment, 15 minutes by default.
- `azci credits limit AMOUNT [--project NAME] [--yes]`: Set the monthly limit of the network, or of one project. `--off` switches it off.
- `azci credits redeem CODE`: Take the credits of a code from a top-up in the browser.

An owner device raises a limit or switches it off, after a typed yes. An agent or an app grant only lowers it.

## Reference

The variables azci reads:

- `AZCI_HOME`: Where the jobs are kept. The files of the node are in `AZCI_HOME/node`, and in `~/.azlin/ci` when it is unset.
- `AZCI_WASMER`: The wasmer program to use.
- `AZCI_TOOLS=S`: Take every tool from the store S: a database file, a folder, or the address of a host that serves a folder.
- `AZCI_AGENT=off|on`: Answer as to a person, or as to an agent.
- `AZCI_UPDATE_HINT=off`: Leave out the line about nodes that run another azci. Also `[update] hint = false` in `ci.toml`.
- `AZCI_SERVICE=off`: `install`, `network create` and `join` leave the service to you.
- `AZCI_LAN=off`: The announcement and the discovery on the local network are off. Also `[lan] off = true` in `ci.toml`.
- `AZCI_METRICS=off`: Measuring is off.
- `AZCI_RUSTC_CACHE=off`: The compile cache is off.
- `AZCI_CREDITS_URL`: The token server for credits. The default is `https://pay.azlin.io`.

Exit codes: `azci wait` ends with the exit code of the job. `azci check` ends with 3 when a job cannot run. A cloud job over a limit or the balance ends with 9.
