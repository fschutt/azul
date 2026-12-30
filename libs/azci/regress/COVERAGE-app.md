# What the cases of azci itself guard

The cases with `owner = "app"` in `cases/` are kept by the app side. This file lists each bug found and fixed on the way, and the case
that holds it. A line that says "cannot be tested because" gives the reason, and where the fix is held instead.

Run them with `azci regress run --dir libs/azci/regress --engine <wasmer> --case <id>`. A case that needs a guest needs the network of the machine (azci fetches
the bash and coreutils of a guest from the tool store), and says so in `[needs]`.

## Cases

| case | what it holds | guards |
|---|---|---|
| azci-check-ready | `check` on a fixed workflow: ready for the WASM lane, after a job, native node, GitHub-only with the secret and the context named | learnings 19.4.1 |
| azci-check-observed | `check --observed` reads the programs a run started against the reading, `--write-lock` writes the lock | learnings 19.4.1 |
| azci-export-unresolved | `export` writes one script for each step and a line `unresolved: job J, step N: NAME = text` for what it cannot work out | learnings 19.4.2 |
| azci-export-local-action | `export` fills the inputs of a local action in its scripts | learnings 19.4.2 |
| azci-workarounds-prove | every entry of the workarounds has a proof that holds (the eight entries, `path-from-store` and `cxx-link-line` among them) | the workaround ids |
| azci-reasons-closed-list | a program that cannot run in a guest has one reason of the closed list (`os-sdk`, `kernel`) | learnings 12.8.1 |
| azci-job-assume-seed | `job --assume JOB=DIR` is reported as assumed, never as a plain pass | learnings 12.8.2 |
| azci-job-no-seed | an artifact nobody gave stops the job at the download and names the job that makes it | learnings 12.8.2 |
| azci-job-guest-package | a guest gets the tool of a program that its steps run (python3 gives the python of the tool store) | learnings 12.8.3 |
| azci-job-github-env | a value one step writes to GITHUB_ENV is there in the next step | learnings 12.8.4 |
| azci-job-publisher-never | a step that publishes is left out, and the job is no pass | learnings 12.8.5 |
| azci-job-toolchain-approximated | a guest installs no toolchain: rustc and cargo of the tool store stand in, and the job is reported as approximated | learnings 12.8.6 |
| azci-job-step-limit | a step that does not end is stopped at `--step-limit` | learnings 12.8.7 |
| azci-trace-record-opens | `trace record` sees the files a step opens (Wasmer 7 logs `path_open2`, not `path_open`) | learnings 12.7.1 |
| azci-trace-secret-paths | the record holds a path that looks like a secret as a count and never as a name | learnings 12.7.2 |
| azci-trace-cut-not-used | a trace cut at the cap says so and is not used for a schedule (the cap is set to 100000 bytes with `AZCI_TRACE_MOST_BYTES`) | learnings 12.7.3 |
| azci-trace-static-pycache | the reading of scripts finds the rerun that python's `__pycache__` makes, and none with `--ignore __pycache__` | learnings 12.7.4 |
| azci-rustc-cache-other-folder | a crate built at another path and another target folder is a hit of the compile cache, the rlib is the same file | learnings 19.4.3 |
| azci-cache-control-socket | a peer request works from a cache folder of 50 characters: the ssh control socket has a short name (CI runners only: it starts an sshd and puts a key in `~/.ssh`) | learnings 19.4.3 |

## Bugs fixed and where each is held

- ssh control socket too long (`cm-%C`, 40 letters, in a cache folder of a runner): `azci-cache-control-socket` on a CI runner, and the unit test `the_control_socket_of_a_node_is_short_and_fits_where_the_folder_is_deep` in `cache_test.rs`. On another machine the case says SKIP and why.
- The key of the compile cache held the place of the unit, so another checkout missed: `azci-rustc-cache-other-folder` (the build folder and the remapped prefixes), and `rustc_cache_test.rs`. The raw cargo home in a result (`cargo_key`, `all_key`) cannot be a case because a crate that has a dependency needs the registry, and the case has no network of its own for cargo; `rustc_cache_test.rs` holds it.
- The event log written in one line with one write: cannot be tested because a torn line needs several processes at the same moment, and a run of them does not fail reliably. `azci-rustc-cache-other-folder` counts its lines, so a torn log shows there as a count that is too low, not always.
- The two hangs of the tests on macOS (the stand-in for `time` looped on `shift` without arguments): cannot be tested here because the stand-in is a script of a test, and the fault is in bash of macOS only. `cargo test` on macos-15 holds it (run 48968556863).
- The sampler read a step with `ps` on macOS, and takes libproc now: cannot be tested here because the case runner has no Mac in CI and no guest of azci runs on macOS yet. `metrics_mac_test.rs` holds the reader, on macos-15.
- `opened` was 0 in the first trace because Wasmer 7 names the call `path_open2`: `azci-trace-record-opens`.
- The step wrapper wrote GITHUB_ENV after its prelude, and the prelude's `if` truncated it: `azci-job-github-env`.
- A crate in two classes of command (a test and a dev build) was counted twice in the memory reason: cannot be tested as a case because the reason `memory` is found by reading a step that calls `cargo test -p azul-layout`, and a guest has no cargo to run it (the master tool store is not deployed). `job_run_test.rs` holds it (`a_blocker_names_the_reason_of_its_step_and_the_report_counts_them`).
- A guest had no python: a step that runs `python3` failed with exit 79. `job` adds the python of the tool store: `azci-job-guest-package`.
- The cap of the raw trace is a limit that never crashes: the relay stops at the cap, writes a marker, and the record says so. `azci-trace-cut-not-used`, and `secrets_test.rs` for the relay alone.
- A path that looks like a secret is a count in the record: `azci-trace-secret-paths`, and `trace_cmd_test.rs`.

## What no case can show

- Time reads (`clock_time_get`) are not in Wasmer's trace, so a step that asks for the time is not seen by the trace. This is a limit of the trace, not a bug of azci. The static reading does not see them either.
- The real run of `rust.yml` jobs (`analysis/job_e2e.sh`) takes up to an hour on a runner and is a measurement, not a case.
