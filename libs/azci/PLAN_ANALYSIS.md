# What the plan says about rust.yml

Numbers from real runs of `.github/workflows/rust.yml` of fschutt/azul, replayed through `azci plan`. Every
command is at the end of its section. Everything runs on a GitHub runner (nothing is built on the Mac).
Inputs are in `libs/azci/analysis/` (`replay/<run id>/` holds the jobs and seconds of each run).

## 1. Calibration: does the plan predict what GitHub did?

The planner is given the jobs that ran in a real run, their real seconds, and a network that looks like
GitHub (limits: 18 jobs at once, 5 on macOS, plus the jobs of the other runs of the account). It says how long
the run takes. The measured time is the wall time of the real run.

| run | jobs that ran of all | measured (min) | account (min) | error | with a queue (min) | error | with its own waits (min) | error |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 48331573245 | 48 of 122 | 160 | 166 | +4 % | 202 | +26 % | 168 | +5 % |
| 48315972528 | 36 of 110 | 61 | 52 | -14 % | 99 | +62 % | 53 | -14 % |
| 48049451745 | 35 of 110 | 51 | 54 | +5 % | 93 | +83 % | 53 | +3 % |
| 47498704602 | 40 of 108 | 264 | 254 | -4 % | 268 | +2 % | 282 | +7 % |
| 47498680679 | 136 of 142 | 293 | 305 | +4 % | 317 | +8 % | 461 | +57 % |
| 47445997421 | 40 of 107 | 231 | 159 | -31 % | 209 | -10 % | 160 | -31 % |
| 47445935873 | 118 of 127 | 176 | 177 | +1 % | 210 | +19 % | 279 | +58 % |

Mean absolute error: 9 percent for `account` (6 of 7 runs within 15 percent), 30 percent with the median wait of the other
runs, 25 percent with the wait of the run itself (run 48950604581). `account` is the best of the three, and the two variants
that add a wait stay worse: they add the wait to every job, so a chain of jobs pays it at each level. In a real run the wait
comes in a few long stretches.

How it got from 21 to 9 percent: with the limit of 20 jobs at once the mean error was 21 percent and the plan was under
the measurement in six of seven runs. A grid over the knobs of the model (`analysis/calibrate.sh`, `calibrate_table.py`:
the order in which jobs that are ready at once start, longest chain first or the order of the workflow; jobs of the account at
once 12 to 20; of them on macOS 1 to 5) has its best at 18 jobs at once and 5 on macOS, in the order of the longest chain:
9.2 percent. The order of the workflow (`--model fifo`) is no better (9.4 percent). 18 is a fit: the account has other repositories
that take slots, and the number is not in the documentation of GitHub. A leave-one-out check (fit on six runs, predict the
seventh) gives 10.2 percent, and six of seven within 15 percent, so the fit is not only the seven runs. The one run that stays
off is 47445997421 (-31 percent, 72 minutes short). It is a run of the demo apps only, 40 jobs, 574 job-minutes, of which the last
14 are macOS and iOS jobs that started between minute 93 and minute 194 of the run. It started 26 seconds after run 47445935873,
which holds many of the same 5 macOS slots. The waits of macOS in the real runs are large (median hundreds to thousands of seconds,
the largest 7626 s), and the model knows them only as the spans in which other jobs of the account hold the slots. Why this run
waits longer than the spans say is not found. The target of 15 percent is met on the mean, not on every run, and a run in
which macOS jobs queue for hours is predicted too short.

Commands: `bash libs/azci/analysis/replay.sh` (on a runner, prints one RESULT line per run and network), then
`python3 -I libs/azci/analysis/replay_table.py libs/azci/analysis/replay <log>`.

## 2. The cost model of the plan

Over 189 jobs of the replayed runs (139922 job-seconds in all):

| part of a job | seconds | share |
|---|---:|---:|
| setup (checkout, toolchain, caches) | 10092 | 7.2 % |
| fetch of inputs | 1940 | 1.4 % |
| return of outputs | 2420 | 1.7 % |
| the rest (the work itself) | 125470 | 89.7 % |

So moving the work to other machines can save at most the work, and sharing setup can save at most about 7
percent of the seconds. The levers in section 3 confirm it.

## 3. What-if: other machines, other levers

Wall minutes of two runs under different networks. `github` is the account as it was. `own N` is N machines of
your own (8 cores, 1 Gbit/s) for the Linux jobs, macOS and Windows jobs stay on GitHub. Levers: `share-setup` (one
checkout, toolchain and fetch for all jobs on a node), `+cache` (the savings of the compile cache from section 6,
identical units only).

| network | run 48315972528 | run 47498680679 |
|---|---:|---:|
| github | 52.5 | 305.1 |
| github, share-setup | 48.0 | 296.9 |
| github, +cache | | 292.5 |
| github, both + cache | | 266.9 |
| github with a queue | 99.1 | 317.3 |
| own 1 | 55.2 | 449.5 |
| own 2 | 51.6 | 242.1 |
| own 4 and own 8 | 51.5 | 208.0 |
| own 4 and own 8, share-setup | 46.6 | 204.1 |
| own 4 and own 8, both + cache | | 201.3 |

(Run 48951859432 with the account at 18 jobs at once, section 1. The first version of this table had 20 and gave 236.4 for
github, 203.7 for own 4 and own 8. `+cache` here is the saving of identical units of section 6, not the cache of section 10.)

Reading: more machines do not help beyond 4, because the run is held by `max-parallel` of the matrix, by `needs`
edges and by the macOS and Windows jobs, which stay on GitHub (section 12 names the chain). The levers are small (1 to 12
percent each). Four own machines take run 47498680679 from 305 to 208 minutes (32 percent less), because the account
runs 18 jobs at once and the Linux jobs queue behind each other. Run 48315972528 has 36 jobs, mostly macOS, and gains
nothing (52.5 and 51.5 minutes).

Commands: `bash libs/azci/analysis/whatif.sh [run id ...]`, networks in `analysis/networks/`.

## 4. Which job could run where: step classes

`azci check --called` on rust.yml, 98 jobs. Each step is a generator (writes files), builder (compiles), runner
(starts a native file or program) or publisher (upload, deploy, sign). The highest class of a step is the class of the
job. What cannot be said is unknown.

| class | jobs of this class | steps of this class |
|---|---:|---:|
| generator | 22 | 654 |
| builder | 10 | 46 |
| runner | 19 | 115 |
| publisher | 25 | 28 |
| unknown | 22 | 56 |

WASM today: 11 jobs. Cross toolchain: 10 jobs. Of the 19 runner jobs, 11 are Rust tests that could run in WASM,
8 are native (Windows, macOS, GUI).

## 5. Per language

The E2E jobs run 20 languages on 3 systems. `libs/azci/analysis/lang-split.md` has the table by language and
system: setup of its own, shared setup, fetch, compile and test, total. The largest: Fortran on macOS 858 s,
OCaml on macOS 639 s, Kotlin on macOS 463 s, OCaml on Linux 381 s, Kotlin on Linux 261 s. Most of the small
languages (Python, Lua, Ruby, JS) are under 30 s. The split is an estimate from step names and the timestamps of
the language board. Command: `python3 -I libs/azci/analysis/language_split.py <run json> <logs> out.md`.

Apt, run 48924108094: 58 packages in 40 jobs. 8 packages are data or tools only, 2 toolchain, 30 native only, 0
unknown. Deep look: 5 data or store tools only, 5 link-only candidates, 29 native, 1 unknown package.
(`apt-run-48924108094.txt`.)

## 6. Does the compile work overlap?

Unit graphs of every cargo command of rust.yml at the commit of run 47498680679, with `cargo build --unit-graph`:
196 graphs from 241 commands (36 commands do not build, 9 failed). Each unit gets four keys (identical, without
profile, without mode, without both). Seconds of a unit are the step seconds spread over the units by weight, so
they are estimates.

| class | share of 45283 estimated unit-seconds |
|---|---:|
| duplicated work, strict (identical or only profile differs) | 52.3 % |
| of which identical (could be a cache hit) | 13.7 % |
| of which only the profile differs (no hit) | 37.4 % |

A cache of identical units with the order of the jobs as it was saves 104 min of 1696.9 job-minutes (6 percent).
Sharing across profiles is not possible with rustc as it is. The saving is small because the jobs run at the same
time: the producer's step must end before the consumer's starts.

Commands: `bash libs/azci/analysis/unitgraphs.sh <sha>` (on a runner), then
`python3 -I libs/azci/analysis/overlap.py unit-graphs.json.gz rust-run-<id>.json out`.

## 7. Platform split of run 48315972528

36 jobs, 260.2 job-minutes (start to end of each job): `analysis/platform-split-48315972528.md`.

| platform | jobs | job-minutes | share | billed minutes | list price (USD) |
|---|---:|---:|---:|---:|---:|
| Linux | 14 | 76.1 | 29.2 % | 83 | 0.50 |
| Windows | 6 | 54.5 | 20.9 % | 57 | 0.57 |
| macOS | 16 | 129.6 | 49.8 % | 135 | 8.37 |

At list price the run is 9.44 USD. The planning document assumed Linux 2-core for all and got 1.55 USD. A public
repository pays nothing for standard runners. Half of the minutes and 89 percent of the list price are macOS.

## 8. Peak memory of the Rust builds

Measured natively on a GitHub runner (ubuntu-22.04, 4 vCPU, 15988 MB, rustc 1.100.1). The compiler wrapper
(`AZCI_RUSTC_MEASURE`, `rustc_measure.rs`) runs each rustc call behind `/usr/bin/time` and writes one line: the peak
resident set, the wall time, the crate and the profile. Two runs: 48931330565 (set a: five cargo commands of
rust.yml, 2942 calls) and 48931342951 (set b: the shared library of the release, 877 calls, as Build lean libazul).
Set a ran on an AMD EPYC 9V74, set b on a 9V45, at the same time. Tables: `analysis/measure/run-<id>.{json,md}` and
`analysis/measure/all-crates.{json,md}` (the calls of both, by crate). Script: `analysis/measure.sh`, `measure_table.py`.

A call is one rustc process. Over all 3819 calls: median 139 MB, mean 181 MB, p90 257 MB, p99 902 MB, max 7828 MB.
22 calls exited with an error: cargo's probes of build scripts (proc_macro2, thiserror, anyhow), as expected.

Crates over 4 GiB (8 calls, 6 builds of 2 crates):

| crate | profile (command) | peak MB | wall s |
|---|---|---:|---:|
| azul_layout, test | debug (engine-tests) | 7828 | 130 |
| azul_layout, lib | prod-release (dll-prod-shared) | 5346 | 264 |
| azul, cdylib+rlib | prod-release (dll-prod-shared) | 4962 | 166 |
| azul_layout, lib | release (azul-doc-release) | 4859 | 174 |
| azul, cdylib+staticlib+rlib | e2e-dll (dll-e2e) | 4750 | 41 |
| azul, cdylib+staticlib+rlib | debug (dll-dev) | 4558 | 45 |
| azul_layout, lib | e2e-dll (dll-e2e) | 4320 | 326 |
| azul_layout, lib | debug (dll-dev) | 4270 | 73 |

Next: turso_core 2899 MB (prod-release), azul_doc 2842 MB, azul_core 2112 MB (test) and 1805 MB (lib). Others over
1 GiB: azul_css, printpdf, azul_storage, azcloud_kit, webrender, iroh (32 calls of 28 crate builds).

What a whole job needs (one cargo command at a time, concurrent calls added up; the machine's own memory from a sample
every 2 s):

| command | elapsed s | largest call MB | calls at once, upper bound MB | machine peak MB | machine mean MB | samples over 4 GiB |
|---|---:|---:|---:|---:|---:|---:|
| azul-doc-release | 394 | 4859 | 6981 | 4669 | 2154 | 21 of 195 |
| dll-dev | 236 | 4558 | 7451 | 4276 | 1865 | 3 of 117 |
| dll-e2e | 677 | 4750 | 7917 | 6232 | 2714 | 109 of 333 |
| dll-wasm32-check | 73 | 2447 | 3252 | 2204 | 1081 | 0 of 37 |
| engine-tests (--no-run) | 190 | 7828 | 15699 | 9538 | 4613 | 60 of 94 |
| dll-prod-shared | 654 | 5346 | 10458 | 8324 | 2852 | 70 of 325 |

So an average job of this kind needs 1.1 to 4.6 GB on average, and the worst moments are 2.2 to 9.5 GB. A 4 GiB node
cannot build azul_layout or azul in any profile except the wasm32 check. The engine tests (the library tests of five
crates) go to 9.5 GB because azul_layout's test build overlaps with the other test builds.

Critical path (the chain of calls, each reading the output of the one before): 571.6 s over 14 calls for
dll-prod-shared (azul_layout 264.0 s, azul 165.7 s, azul_core 61.8 s, webrender 38.4 s, allsorts 21.2 s); 588.5 s for
dll-e2e (azul_layout 325.8 s); 434.7 s for azul-doc-release (azul_layout 173.9 s, azul_core 91.9 s, azul_doc 89.4 s,
azul_css 77.9 s). azul_layout is the longest call of every path, and it is also the one with the largest
peak. Its two longest calls take 264 s and 326 s.

## 9. The two lanes: wasm and native

A step runs in a Wasmer instance (the wasm lane) or natively. The wasm compiler takes 3.4 times the native time. Its heap is
the native one (measured equal), and a wasm instance holds at most 4 GiB of it. A crate whose compile peaks over that cannot be
built there (section 8: azul_layout and azul). Its step runs natively, on a node with enough memory (16 GB), native steps
allowed and the lockdown.

The plan model has both lanes (`lanes.rs`, `AzCI plan --lanes builtin|<file>`). The numbers are data in `analysis/lanes.toml`,
not code:
- the speed ratio 3.4 and the heap ratio 1.0 (`--wasm-speed-ratio`, `--wasm-heap-ratio`);
- the memory of a wasm rustc process: 0.67 GB of its own besides the heap, and 0.53 GB for the compiled compiler, which all
  processes of a node share (once);
- the cap 4096 MB, the memory of a node for the native lane 16384 MB (`--no-native-lane` turns the lane off);
- the share of the compile seconds that a hit of the compile cache takes away, 0.72 (`--cache-hit-share`, 0 = off; section 10);
- a table of the 11 crates over 1 GiB with peak MB and seconds by what a command does (build, dev, check, test).

A job is priced from its steps. A step that runs a cargo command that compiles is a compile step. Its seconds come from the
step seconds of the cost model (`[steps."<job>"]` in the cost file, from the real run; matched by the name of the step). Only
those seconds take the speed ratio longer on a wasm node. Shell, git, setup and C++ steps stay as measured. A hit of the cache takes its share of
the compile seconds away first. What a crate over the cap takes is priced as measured, natively. A job with a crate over the
cap goes only to a node with the native lane, otherwise it cannot run, and what needs it waits. A hosted runner has the
native lane and no AzCI cache: it runs every step as measured. The jobs that run at once on a wasm node must fit in its
memory: a job holds 4 rustc processes of the typical heap plus the largest crate it compiles, each with its 0.67 GB, and
the node's shared 0.53 GB is taken off once. A job waits for the memory if it is not there.

How many wasm rustc processes fit (heap of the 139 MB median call, the 90th percentile 257 MB, the 99th 902 MB, and
7828 MB, the azul_layout test build): on 32 GB 39, 34, 20 and 3; on 128 GB 161, 140, 83 and 15. A native process of
139 MB would give 235 on 32 GB: the 0.67 GB of each wasm process is what limits them, not the heap.

Result, hours of makespan (run 47498680679: 136 jobs, 51 compile azul or azul_layout; the network is the account of that run
with N own Linux machines of 8 cores and 32 GB with the lockdown instead of the hosted Linux runners; macOS and Windows stay
hosted; run 48951213406, `analysis/lanes.sh`, tables by `analysis/lanes_table.py`). The account has 18 jobs at once (section 1;
the first version of this table used 20, and its hosted figure was 3.94 h; the run took 4.88 h in reality, the plan says 5.08 h now).
Jobs that do not run Rust (macOS and Windows hosted jobs, C++ and Java jobs) keep their seconds, so the floor is the hosted part
(section 12 names the chain):

| mode | hosted GitHub | own 1 | own 2 | own 4 | own 8 |
|---|---:|---:|---:|---:|---:|
| lanes off (every node as measured) | 5.08 | 7.49 | 4.03 | 3.47 | 3.47 |
| lanes on, cache off | 5.08 | 13.17 | 7.51 | 4.90 | 4.21 |
| lanes on, cache 0.72 on the own machines (measured) | 5.08 | 6.90 | 3.71 | 3.47 | 3.47 |
| cache 0.55 (commits that change the engine) | 5.08 | 8.37 | 4.53 | 3.56 | 3.56 |
| cache 0.82 (median commit pair) | 5.08 | 6.03 | 3.49 | 3.41 | 3.41 |
| both sides cached, 0.72 (the hosted runners too; section 11) | 3.43 | 6.90 | 3.71 | 2.52 | 2.50 |
| both sides cached, 0.55 | 3.62 | 8.38 | 4.55 | 2.85 | 2.84 |
| both sides cached, 0.82 | 3.27 | 6.03 | 3.19 | 2.48 | 2.45 |
| lanes on, native lane off | 5.08 | 30 jobs cannot run, 91 more wait | the same | the same | the same |
| speed ratio 2, cache off | 5.08 | 9.85 | 5.34 | 3.56 | 3.56 |
| speed ratio 1.5, cache off | 5.08 | 8.67 | 4.68 | 3.57 | 3.57 |
| speed ratio 2, cache 0.72 | 5.08 | 5.97 | 3.43 | 3.41 | 3.41 |
| speed ratio 1.5, cache 0.72 | 5.08 | 5.65 | 3.43 | 3.41 | 3.41 |

Summed job time (own 8): 28.2 h as measured, 39.5 h with both lanes and no cache, 27.0 h with the cache, 20.3 h with the cache on
both sides. 51 jobs are over the cap, 30 of them run in the native lane on own machines and 21 on hosted macOS and Windows runners.
Without the native lane the 30 Linux ones cannot run and 91 jobs need one of them: 121 of 136 jobs do not start. No job waits
for memory on a 32 GB node with two jobs at once.

The workflow of master (231 jobs, 53 over the cap, 32 of them in the native lane; for 12 jobs the cost model has no step seconds
for the compile steps and the whole job counts as compile, an upper bound):

| mode | hosted GitHub | own 1 | own 2 | own 4 | own 8 |
|---|---:|---:|---:|---:|---:|
| lanes off | 6.78 | 10.75 | 6.55 | 4.46 | 3.76 |
| lanes on, cache off | 6.78 | 16.48 | 9.62 | 6.36 | 4.84 |
| lanes on, cache 0.72 on the own machines | 6.78 | 10.07 | 6.30 | 4.38 | 3.76 |
| both sides cached, 0.72 | 5.93 | 9.91 | 5.99 | 4.04 | 3.00 |
| lanes on, native lane off | 6.78 | 32 cannot run, 107 wait | the same | the same | the same |
| speed ratio 2, cache off | 6.78 | 12.95 | 7.78 | 5.41 | 3.76 |
| speed ratio 1.5, cache off | 6.78 | 11.84 | 7.11 | 5.07 | 3.76 |

What the plan says: the native lane is a hard condition. Without a node that holds 16 GB, allows native steps and has the
lockdown, the Rust jobs of rust.yml do not run at all. With it, the slow compiler costs 21 percent on 8 machines and 76 percent
on 1 machine without a cache (run 47498680679: 4.21 h against 3.47 h, and 13.17 h against 7.49 h). A cache that hits 72 percent of
the compile seconds takes all of that away. The break-even speed ratio is near 2 without the cache: at 2 the plan on 4 or 8 machines is within 3 percent of
the measured one (3.56 h against 3.47 h).

What this model does not know:
- Steps whose names the cost model does not know are priced as whole jobs (`compile_unknown` in the summary line). It is 0 for run
  47498680679 and 12 for master.
- A `cargo test` step counts fully as compile, also the seconds in which the tests run.
- The hit share is the same for every job; a job that builds only the crates that changed gets all of it, one that builds
  azul (a cdylib, never cached) gets less.
- A job whose system is not known (an expression in `runs-on`) may go to a hosted macOS or Windows runner, where it runs unscaled.
- The crate table is two runs of five cargo commands. A crate that is not in it is never counted as over the cap.

Commands: `bash libs/azci/analysis/lanes.sh` (on a runner, after building AzCI), `AzCI plan <file> --lanes builtin
[--no-native-lane] [--wasm-speed-ratio R] [--wasm-heap-ratio R] [--cache-hit-share S]`.

## 10. How much of the compile work a cache hits

Inputs: the 3797 rustc calls of the six measured cargo commands (section 8, the same commit), each with its crate, version,
kind, `-C extra-filename` (the hash cargo makes of package, features, profile, target and compiler), the files it reads,
and its wall time. Two calls are the same unit when all of these are the same. The compile cache holds only `lib` and `rlib`
crates (`rustc_cache.rs`). Build scripts, proc macros, binaries, test harnesses and a crate with a `cdylib` output (azul) are
compiled again. Script: `analysis/cache_share.py`, results `analysis/cache_share/`.

Repeats within one run (the first compile pays, the others hit): 267 of 3797 calls (7.0 percent), 99 of 6163 rustc seconds
(1.6 percent). The cache can take 155 calls and 77 seconds of them (4.1 and 1.2 percent). Almost all of it is `engine-tests` against `dll-dev` (both
use the debug profile: 164 repeats) and the wasm32 check (80). The other commands compile with their own profile, which is part of
the hash. The unit graphs of all 196 cargo commands of run 47498680679 (section 6) say more: 13.7 percent of the estimated
unit-seconds are identical to a unit of another job, and with the order of the jobs as it was a cache would save 6 percent of the job
minutes.

Two consecutive commits: the last 150 pairs of consecutive commits of master before 69a5bb23fc. A pair changes the packages
whose files changed. Their units miss, and so does every unit that reads one of them. The rest hit if its crate is cacheable.
82.2 percent of the rustc seconds are in cacheable crates, so that is the most a pair can hit.

| pairs | number | median | mean |
|---|---:|---:|---:|
| all | 150 | 82.2 % | 71.6 % |
| at most 3 packages changed, no lock file | 124 | 82.2 % | 80.7 % |
| a package of the engine changes (azul-css, azul-core, azul-layout, azul-dll) | 11 | 65.3 % | 54.7 % |
| the lock file, the root Cargo.toml or the toolchain changes (everything misses) | 17 | 0 % | 0 % |

13 pairs change no package at all (everything hits), 49 change azul-doc (2 units miss). The default of `lanes.toml` is the
mean of all pairs, 0.72. The lock file case is the worst case: only the changed dependencies would miss.

What the wrapper cache does on a runner (`analysis/cache_measure.sh azul-layout`, run 48960079622, 4 vCPU, `cargo build --profile dev
-p azul-layout` with its 137 library crates from the registry, `CARGO_INCREMENTAL=0`). The key does not hold the path of the target
folder or of the checkout (below); the checkout and the target folder of each build are different:

| build | seconds | cache lookups |
|---|---:|---|
| plain, no wrapper | 88.9 | |
| the wrapper, empty cache (all crates miss and are stored) | 106.4 (+19.7 percent) | 137 misses, 797 MB stored |
| the wrapper, cache of that build, another target folder | 17.8 (-80 percent) | 134 hits, 0 misses |
| the wrapper, the same cache, a second checkout (another path) and another target folder | 18.6 (-79 percent) | 133 hits, 0 misses |
| the wrapper, the same cache, the same target path after `cargo clean` | 18.6 (-79 percent) | 135 hits, 0 misses |
| the wrapper with `AZCI_CACHE_VERIFY=1` (each hit compiled again and compared) | 101.8 | 137 equal, 0 different |
| the same, in the second checkout | 102.9 | 137 equal, 0 different |

Bytes (`rlib_equal` of 137 rlibs in the folders of the builds, compared file by file with `cmp`):

| two builds | equal | differ |
|---|---:|---:|
| plain against plain, same target path | 137 | 0 |
| plain against plain, two target paths | 117 | 20 |
| wrapper (cold) against wrapper (cold), two target paths | 137 | 0 |
| cold against the hit at another target path | 137 | 0 |
| cold against the hit in a second checkout | 137 | 0 |
| cold against the hit at the same path | 137 | 0 |
| cold against verify at another target path, and in the second checkout | 137, 137 | 0, 0 |

- A hit takes a fifth of the time, at the same target path, at another one and in another checkout. The 17.8 to 18.6 s that remain are
  what the cache does not take: build scripts, proc macros and binaries (150 + 40 passed through in the first three builds) and the work of cargo.
- A cold cache costs 12.8 to 19.7 percent more than no cache (the earlier run of the same script: 102.8 against 91.1, +12.8 percent): the key
  of every crate and the copy of its files.
- What was wrong before (run 48953946144: 93 hits and 41 misses at another target folder, 90.6 s) and what fixed it. The key held the
  folder of the unit's own build, so the key of a crate that reads the folder of its build script (`OUT_DIR`) was not the same in
  two target folders, and 20 of the 137 rlibs held paths that differ between two target folders (serde, serde_core, serde_json, thiserror,
  bincode, fst, hyphenation, unicode-*, allsorts, rust-fontconfig, azul_core, azul_layout, ...). Now: (1) `build_folder` takes the
  folder of the build (`<target>/<profile>`) from the out folder of the unit, in the old layout of cargo (`.../deps`) and the new one
  (`.../build/<package>/<hash>/out`), so the key maps every unit's folder to one word; (2) rustc gets `--remap-path-prefix` for the
  checkout (`/work`), the cargo home (`/cargo`), the target folder (`/work/target`) and the build folder (`/work/target/<profile>`),
  so the files do not hold the path of the machine (the 20 that differed are now equal); (3) a variable the crate reads with `env!`
  whose value is a path of this machine goes into the key as the word; (4) a result that still holds a place (the compile of
  azul_layout has `/home/runner/.cargo/registry/src/.../rust-fontconfig-5.3.0/src/lib.rs` as it is in its rlib, next to the remapped
  form; why rustc leaves that one was not looked into) is kept under a key with the raw cargo home (only a machine with that cargo home reuses it, at any checkout), and under a key
  with every raw place if it holds another place. Before that last step azul_layout (47 s of the 89) was compiled in every build
  (run 48955823296: 67.5 s at another target folder, 133 hits).
- Determinism: two real compiles with the wrapper at two target paths give 137 of 137 rlibs byte for byte equal. The compile again of
  281 hits (one hit of 50 is sampled by default, the verify builds compile all) found 0 different.
- In a WASM guest the paths are already fixed. `runner.rs` mounts the work folder of a job at `/work` and starts in it
  (`--volume <job>/work:/work --cwd /work`), cargo's target folder is `/work/target`, and the per-tool default sets `HOME=/tmp`, so the
  cargo home is `/tmp/.cargo` in every guest. The key and the remap flags see the same four places in every guest (`/work`,
  `/work/target`, `/work/target/<profile>` are their own fixed names, `/tmp/.cargo` is remapped to `/cargo`). A native step of a Mac node
  runs in the job's folder on the host, whose path differs per job; the remap flags make the files equal there too. The wrapper is a
  native AzCI binary: inside a guest it would have to be a WASM build of AzCI, which does not exist and was not tried. Today the
  cache applies to native compiles (a hosted runner, an own machine in the native lane).
- The scope of the measurement: a dev build of one package. A prod-release build, azul (a cdylib, never cached) and azul_layout
  (264 s, one compile) were not measured with the cache.


## 11. The caches of the real workflow, and a fair line

The hosted figure (5.08 h in the plan, 4.88 h in reality for run 47498680679) is the run of rust.yml with the caches it has.
If those caches worked as well as ours, our gain from the compile cache would be counted on one side only. So: what does
rust.yml cache, and what do the real runs show.

What rust.yml has (31 `actions/cache` steps, `.github/workflows/rust.yml`; no `Swatinem/rust-cache`, no sccache, no `RUSTC_WRAPPER`,
no cargo-hakari; `CARGO_INCREMENTAL=0`):
- artifact caches of the whole build output of a job (`target/prod-release`, `target/e2e-dll`, cross and mobile targets,
  `target/azuldbg`, the python extension), with the steps "Check build artifact cache" and "Validate build cache": a hit of the
  exact key skips the build of the job. The key has the hash of `Cargo.lock` and the hash of all the sources of the engine
  (`css/**`, `core/**`, `layout/**`, `dll/src/**`, ...). Any change of a source is a miss of the exact key.
- "Rust build cache" of the test jobs: `~/.cargo/registry`, `target/debug`, `target/release/{deps,build,.fingerprint}`, with the
  key of the hashes of `Cargo.lock` and of the sources, and two fall-back keys (the hash of `Cargo.lock` alone, then the OS alone).
  This is the one that would work like a unit cache: a restore of the older target folder, and cargo compiles what changed.
- tools and data: the azul-doc binary, the generated codegen, cross, cargo-ndk, grcov, cargo-deny, cargo-geiger, cargo-fuzz,
  the Chrome reference images, the Haskell binding, the ICU parity marker, the docs PDF.

What the real runs show (`analysis/hosted_cache.py`, output in `analysis/hosted_cache.txt`; the job lists of six runs from
2026-09-08 to 2026-12-07 have their steps):
- 196 steps that restore a cache. A restore of a build cache of a gigabyte takes tens of seconds, and a lookup that finds
  nothing takes 0 to 2 seconds. 195 of the 196 took 2 seconds or less. The one other is "Build E2E DLL (macos-15)" in run
  47498680679 (5 s), and the job then built azul-dll for 19 minutes and saved a cache: its restore was a fall-back, and the job
  took 4530 s against 4139 s in the run before it. It gained nothing.
- the 27 job logs of that run that are downloaded hold 24 cache lookups: 22 say "Cache not found for input keys", and the keys
  they list are the exact key and the fall-back keys. The two that restored are the Haskell binding of two Windows jobs (a small
  cache, saved by another job of the same run).
- every job saves its cache again at the end: the post steps take 10 to 130 seconds.

So the 5.08 h of hosted GitHub already has the caches that rust.yml has, and they save no compile time in these runs.
The hosted figure is a cold figure, and our cache gain is not counted twice. The reason is not measured in these runs. What is
known today: the cache store of the repository (`gh api repos/fschutt/azul/actions/cache/usage`, 2026-12-12) holds 10.4 GB in 9
entries, all of them `remote-*`, the build caches of our own runner scripts. GitHub keeps 10 GB per repository, drops the least
recently used entries above it, and drops entries not used for 7 days. A run of rust.yml saves about 30 caches of 0.3 to 2 GB, so
one run alone is over the limit, and the fall-back keys find nothing a few days later. The build caches of our own runs
(`scripts/remote.sh`) share this store and push the caches of rust.yml out too.

The fair line: the same cache hit share on both sides (`--cache-both`: the hosted runners take the share off the compile seconds,
no speed ratio). Hours of makespan for run 47498680679:

| cache hit share | hosted GitHub | own 4 | own 8 | own 4 + 2 Macs | own 8 + 2 Macs |
|---|---:|---:|---:|---:|---:|
| none anywhere (as measured: the real caches do not hit) | 5.08 | 3.47 | 3.47 | 2.74 | 2.73 |
| 0.55, both sides | 3.62 | 2.85 | 2.84 | | |
| 0.72, both sides | 3.43 | 2.52 | 2.50 | 2.19 | 1.82 |
| 0.82, both sides | 3.27 | 2.48 | 2.45 | | |

(The first row has the cache on the own machines at 0.72 and none on the hosted ones, as in section 9.) Read it so: with a unit
cache on both sides, hosted GitHub takes 3.43 h and four own machines 2.52 h, 27 percent less. Against the hosted run as it is
(5.08 h) the own machines with the cache are 32 percent faster (3.47 h), but 5.08 to 3.43 h is the gain of a cache, and a cache
could also be built on GitHub. What our side has that a hosted setup does not: the cache is a unit cache with its own store (not
a folder in a 10 GB quota), it hits across jobs of one run (6 percent of the job minutes, section 6), and it is not
evicted. The hit share 0.72 is the one measured from the consecutive commits of master (section 10), for the whole workflow.
For master the same fair line is 5.93 h hosted and 4.04 h on own 4 (3.00 h on own 8).

Commands: `python3 -I libs/azci/analysis/hosted_cache.py <folder of rust-run-<id>.json> [<job logs>]`, `bash libs/azci/analysis/lanes.sh`
(the modes `fair`, `fair55`, `fair82`; `AzCI plan --lanes builtin --cache-both`).

## 12. What ends the plan: the chain behind the floor

All numbers in this section are model output, none is a measurement. Section 20 sets the macOS jobs aside and says what is real.

`AzCI plan` prints "what ends the plan": from the job that ends last, the job it needs that ended last, and so on, with where
each ran, how long it waited for a slot and how long it ran (`Plan::floor_text`; the lines `FLOOR` of `lanes.sh`). For run
47498680679, own 4 and own 8, both lanes, cache 0.72 on the own machines (3 h 27 min and 3 h 28 min):

| job | where | waited | ran | ended (own 4) |
|---|---|---:|---:|---:|
| Supply chain preflight | own, wasm lane | 0 | 1 min 19 s | 1 min 45 s |
| Architecture + release contracts | own, wasm lane | 0 | 45 s | 2 min 43 s |
| Generate bindings (Linux) | own, wasm lane (1 min 13 s native) | 43 s | 11 min 13 s | 15 min 30 s |
| Feature Matrix Check | own, wasm lane | 0 | 6 min 41 s | 22 min 41 s |
| Build azuldbg swap-in (macos-15) | hosted macOS, native | 1 h 30 min | 22 min 10 s | 2 h 16 min |
| Build Binaries (macos-15) | hosted macOS, native | 37 min 50 s | 4 s | 2 h 55 min |
| Build Linux Packages | own, wasm lane | 0 | 12 min 47 s | 3 h 09 min |
| Deploy to GitHub Pages | own, wasm lane | 0 | 6 min 14 s | 3 h 20 min |
| Publish to GitHub Pages | own, wasm lane | 0 | 3 min 49 s | 3 h 24 min |
| Verify documented install (apt) | own, wasm lane | 0 | 3 min 13 s | 3 h 27 min |

Ten jobs, two of them hosted. 1 h 08 min of running and 2 h 08 min of waiting for a slot, all of it waiting for hosted macOS runners
(1 h 30 min and 37 min 50 s). The floor is the macOS pool of the account (5 slots; in the plan, 22 jobs of other runs hold them for 8.6 job-hours in all, and this run has 17 macOS jobs of its own),
not the compile. No job on the chain is over the cap and only 1 min 13 s of it runs in the native
lane. That is why the cache does not move the floor in the lines of section 9: the hosted jobs on it are not cached there (they
are in the fair lines: the swap-in job takes 6 min 14 s instead of 22 min 10 s, waits 44 minutes instead of 90, and the plan
ends at 2 h 30 min). It is also why more own Linux machines do not help from 4 on.

What would move it: own macOS machines. The same plan with 1 and 2 own Macs (8 cores, 32 GB, the speed of a hosted macOS runner,
the lockdown) next to 4 or 8 Linux machines:

| network | cache on the own machines only | cache on both sides |
|---|---:|---:|
| own 4 | 3.47 | 2.52 |
| own 4 + 1 Mac | 3.18 | 2.35 |
| own 4 + 2 Macs | 2.74 | 2.19 |
| own 8 + 1 Mac | 3.17 | 2.47 |
| own 8 + 2 Macs | 2.73 | 1.82 |

The numbers are not monotone in every row (own 8 + 1 Mac against own 4 + 1 Mac): the list scheduler of the plan does not
find the best order, and a few minutes of the differences are order. The next part says which macOS jobs need a real Mac.

### 12.1 The macOS jobs of rust.yml: native or wasm

Run 47498680679 (rust.yml at its commit) had 24 macOS jobs, 495 job-minutes (8 h 15 min). The table says for each what makes it
native (read from the run lines of the job in `rust.yml`; the minutes are the job in that run, wait not included) and whether it
could run in the wasm lane on any node, a Mac node too. "Native" here means: it links against the Apple SDK or runs a Darwin binary,
so it needs `xcrun`, `clang`, `ld`, `codesign` or a window of the system on the node.

| job (macOS) | min | why native, or why not | wasm lane |
|---|---:|---|---|
| Build Python extension (macos-15; runs on macos-15-intel, target aarch64) | 87.2 | `cargo build` of the cdylib for aarch64-apple-darwin (85.5 min), runs the module in Python, codesign (ad hoc, or Developer ID and `notarytool` when the APPLE_* secrets are there) | no, link + sign |
| Build E2E DLL | 75.5 | `cargo build` azul-dll e2e-dll (19.2 min) and the Python extension (53.8 min), both link Apple frameworks | no, link |
| FFI Safety Tests | 43.2 | `cargo build` of azul-dll (9.3), `cargo test` of the macOS backend (9.5) and the leak tests (6.1) run Darwin binaries, ASan with `clang`, Miri (16.2) | no; the Miri step has no `if`, so it runs on Linux too (see below) |
| Build lean libazul | 38.4 | `cargo rustc` cdylib + staticlib (26.9), `clang` syntax checks of C and C++ examples (7.7), `install_name_tool`, `strip`, `codesign` | no, link + sign + SDK headers |
| Cross-Build (x86_64-apple-darwin, target 10.12) | 24.9 | `cargo rustc` prod-release for the other architecture, link | no, link |
| Build azuldbg swap-in | 23.4 | `cargo rustc` (22.1), `install_name_tool`, `strip`, `codesign` | no, link + sign |
| Mobile libazul (ios-arm64, ios-sim-arm64) | 20.9 (11.6 + 9.3) | `cargo rustc` for the iOS targets, `xcrun --sdk iphoneos`, `strip` | no, iOS SDK |
| C FFI Compile | 11.2 | `cargo build` azul-dll (10.0), then `clang` compiles and links a C program against it | no, link + clang |
| AZ_E2E, 7 families (rust 1.9, c-cpp 3.6, scripting-a 41.6, -b 23.4, -c 5.6, x1 18.6, x2 28.0) | 122.7 | starts the app and a window of macOS, toolchains of 20 languages are installed per family (OCaml 5.0 min, Haskell 4.0 min in scripting-a) | no, window + Darwin binaries |
| ICU Parity (icu_macos) | 2.1 | `cargo test` with the macOS ICU backend runs a Darwin test binary | no |
| Verify documented install (brew) | 3.4 | `brew` install of the published formula, only in the deploy mode | no, it is the test of the install |
| Build Binaries | 0.9 | downloads, size gate, imports the macOS Python module, `nm`-style export check | no (the import loads a Darwin library) |
| Generate bindings (macOS) | 15.3 | `cargo build -r -p azul-doc` (10.7) and `cargo run -r -p azul-doc codegen all` (3.6): plain Rust, no SDK, no link of an Apple library | yes, if the tree equals the Linux tree (not checked) |
| Cross-Compile Check (x86_64 10.13, x86_64 10.15, aarch64 11.0) | 24.8 (7.8 + 9.1 + 7.9) | `cargo check --target <apple>` of azul-css, azul-core, azul-layout and azul-dll: nothing is linked, no `cc` runs | yes, with the `rust-std` of the Apple targets in the wasm sysroot (not tried) |
| Dependency tree | 1.5 | `cargo tree` without `--target`: the host decides which platform crates show up | yes, with `--target aarch64-apple-darwin` in the line |

Sums: 453.8 job-minutes (92 %) need a Mac, 41.6 job-minutes (8 %) could run in the wasm lane. Of the 41.6, 15.3 min vanish if the
macOS tree of the bindings is the Linux tree (then the job is a copy of "Generate bindings (Linux)"; one remote run on the Mac
and a `diff -r` of the two trees would show it, it was not done), 24.8 min need the Apple `rust-std` in the sysroot of the tool store
(`cargo check` for a target needs only the metadata of its std), 1.5 min need one flag.

What this says about renting Macs:
- 453.8 job-minutes of macOS work and 5 hosted slots: at best 90.8 min, if the work were cut into equal parts. The longest single job is 87.2 min (the Python
  extension), so the best cannot be better than that; the real plan ended at 2 h 16 min (the swap-in job waited 1 h 30 min for a slot).
- A Mac node takes jobs of the native lane (lockdown, native allowed, 16 GB or more) and, besides, the wasm lane. Of the 24 jobs the node would
  run 21 natively; in wasm only the three small ones above, which no slot shortage makes worth a Mac.
- What the Mac must offer: Xcode command line tools (`xcrun`, `clang`, `ld`, `codesign`, `install_name_tool`, `strip`), the iOS SDK for
  the two mobile jobs (full Xcode, not only the tools), Homebrew with coreutils (`gtimeout` is called by name), rustup with the
  nightly of Miri, Python 3.12, and for the E2E families the setups of the 20 languages. The signing steps make their own keychain in the
  job's temporary folder and need five secrets (APPLE_CERT_P12, APPLE_CERT_PASSWORD, APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD), named by two jobs
  only ("Build lean libazul" and "Build Python extension"). A job gets only the secrets it names, so no other macOS job sees them. Without them both
  jobs sign ad hoc.
- Two things to try before renting: the Miri step of "FFI Safety Tests" has no `if`, so the same tests (`memtest::`, `abi_guard_tests::`)
  run 16.2 min on macOS and on Linux; if nothing in those tests is Darwin code the macOS copy is 16.2 minutes (3 percent of the macOS minutes) for
  nothing. The compile cache of section 10 applies to the native steps too. The build jobs (Python extension 87.2, E2E DLL 75.5, lean libazul 38.4,
  Cross-Build 24.9, azuldbg 23.4: 249.4 min of the 495) would take the hit share on their compile steps. That share was measured on Linux only, not on a Mac.
- The reusable workflow `demos.yml` (called by the dispatch mode "demos") runs 11 to 22 more macOS jobs (libazul for macOS arm64 and Intel, the iOS device and simulator libraries, the app builds, the iOS Simulator boot test): 85 job-minutes in run 48315972528, 353 in run 48331573245. They are native for the same reasons. The jobs `workspace_testbeds` (macos-arm64) and `azdrive_testbeds` (macos) of the present rust.yml are not in run 47498680679; they have no duration yet.

For master (231 jobs) the chain on own 4 is different: "Generate bindings (macOS)" (5 min wait, 14 min), "Build Python extension (macos-15)"
(37 min wait, 1 h 25 min run) and then "Build Binaries (ubuntu-22.04)", which waits 59 min 59 s for a free own machine: master
needs more than four machines at that point. On own 8 it is three hosted jobs again ("Generate bindings (macOS)", "Build
azuldbg swap-in (macos-15)" 1 h 20 min wait, "Build Binaries (macos-15)" 47 min wait), 2 h 13 min of waiting in all.

### 12.2 AzCI on a hosted Mac: what ran, what hung, what it cost

Runs 48953972133, 48965049439, 48967745127 and 48968556863 ran the headless AzCI (build, tests, smoke test, workaround proofs) on `macos-15`.
The machine: Apple M1 (virtual), 3 vCPU, 7.5 GB. The build takes 4 min 36 s (profile e2e-dll).

- Two runs hung. Run 48953972133 was cancelled at the 120 minute limit and lost its log. Run 48965049439 was stopped by a watchdog after 20 min
  and shows the test `a_call_behind_time_leaves_one_line_with_the_peak_the_exit_and_the_time` as the only one still running.
- The cause is in the test, not in AzCI. The test helper `script` starts every stand-in program once with `-vV` to see that it can run. The stand-in
  for `time` looped on `while [ "$1" != "-o" ]; do shift; done`. On Linux `sh` is dash: `shift` without arguments is an error and ends the shell.
  On macOS `sh` is bash: `shift` without arguments only returns 1, and the loop never ends. The stand-in now ends when it has no `-o`
  (commit a3acb1cedf). The tests then take 5.3 s on the Mac.
- One test failed on the Mac: `a_sample_costs_under_one_percent_of_a_core_at_one_sample_a_second` (12.4 ms for a sample, limit 10 ms, 550 tests running at once).
  The sampler read the step with `ps`. A spawn costs on that Mac: `ps` for one process 8.2 ms, `ps -M` 11.1 ms, `ps -axo` 23.4 ms, `df` 9.4 ms,
  `/usr/bin/true` 3.7 ms (run 48967745127, 30 calls each). With the slow reads every fifth sample that is 18.9 ms for a sample, 1.9 percent of a core at one sample a second.
  `ps -p` also showed the first process only: the CPU of what a native step started was not in the sample.
- The sampler now reads libproc (`proc_pidinfo`, `proc_listchildpids`) and `statvfs` on macOS: no spawn, the whole tree of the step, and the counts of a process
  that has ended stay in the sum (as `cutime` does on Linux). `ps` is asked only when libproc says nothing about the first process. Tests: 559 passed on the Mac
  (554 on Linux), the cost test passes, the smoke test is OK (run 48968556863).
- Not measured: the exact cost of a libproc sample (the test only says it is under 10 ms), files read and written by a process on the Mac
  (`rd_bytes`, `wr_bytes`, `open_fds` and the network counters stay 0 there), and AzCI running a job in a guest on a Mac with a real tool store.

## 13. Flags that change the memory of azul_layout and azul

The two crates are over the 4 GiB of a wasm instance (section 8). Which compiler flag lowers their peak, and what does it cost?
The flags are added at run time by the compiler wrapper (`AZCI_RUSTC_FLAGS='azul_layout=-Ccodegen-units=16;azul=...'`, a `-Z` flag
sets `RUSTC_BOOTSTRAP=1` for that child only); nothing in a Cargo.toml changes. Peak is the largest resident set of one rustc call
(`/usr/bin/time`). `warm` is a rebuild of one package in a target folder that has the rest; `cold` is the whole library
(`cargo rustc --profile prod-release -p azul-dll --features=dist --lib`) from nothing. Four runs on three machine types, 4 cores, 16 GB
(AMD EPYC 9V45: layout1 and cold, 9V74: layout2, Intel Xeon 8573C: azul, which is slower); seconds compare only inside a group.
All tables: `analysis/sweep/sweep.md`, the script `analysis/sweep.sh`, tables by `sweep_table.py` and `sweep_merge.py`.

Cold, whole library, EPYC 9V45 (runs 48935860367 for the base, 48949858822 for the variants). Peak MB, seconds of the crate's compile, size of
`libazul.so` (MB):

| variant | azul_layout | azul | libazul.so |
|---|---:|---:|---:|
| base | 5345 MB, 250.0 s | 4966 MB, 174.3 s | 81.5 |
| codegen-units=16 for both | 3900 MB, 190.0 s | 5214 MB, 87.1 s | 84.0 |
| -Zshare-generics for every crate | 5295 MB, 215.7 s | 4510 MB, 102.1 s | 77.9 |
| both of the above | 3783 MB, 162.2 s | 4789 MB, 70.8 s | 79.6 |
| opt-level=s for both | 5406 MB, 189.1 s | 4377 MB, 104.1 s | 74.0 |

Warm, one crate at a time (peak MB, seconds; the base is 4454 MB, 203.6 s for azul_layout on the 9V45 and 4961 MB, 268.3 s for azul on the Xeon):

| variant | azul_layout | azul |
|---|---:|---:|
| codegen-units=16 | 3906 MB, 112.7 s | 5220 MB, 137.5 s |
| codegen-units=4 | 5022 MB, 124.5 s | 6150 MB, 136.7 s |
| opt-level=s | 4145 MB, 185.4 s | 4443 MB, 180.0 s |
| opt-level=1 | | 4444 MB, 198.9 s |
| -Zshare-generics | 4418 MB, 238.3 s (9V74, base 4443 MB, 256.9 s) | 4537 MB, 179.4 s |
| debuginfo=1 | 6628 MB (+49 percent) | 6031 MB (+22 percent) |
| `CARGO_BUILD_JOBS=1` | 6043 MB (+36 percent) | 6851 MB (+38 percent) |
| codegen-units=16 and jobs 1 | 3702 MB | 4933 MB |
| opt-level=2, `-Clto=off`, `-Cembed-bitcode=no`, `-Zthreads=1` | no change (4438 to 4447 MB) | no change (4958 to 4964 MB) |

What it says:
- Only codegen-units=16 brings azul_layout under 4096 MB: 3900 MB cold, 3906 MB warm, 3783 MB with share-generics. The cold build
  of azul_layout without it peaks about 900 MB above its warm rebuild (5345 against 4454 MB, in all three runs; cause not found);
  with 16 units cold and warm agree.
- Nothing brings azul under 4096 MB. The lowest is opt-level=s with 4377 MB (cold). Sixteen units make it 5 percent higher
  (5214 MB), four units 24 percent. So every job that builds `azul-dll` keeps the native lane; a job that builds only azul_layout in
  the profile prod-release would not need it. `lanes.toml` does not model that yet.
- Time: sixteen units take 24 percent off azul_layout cold (250 to 190 s) and 45 percent warm (204 to 113 s); azul takes 50 percent
  off (174 to 87 s cold, 268 to 138 s warm). `libazul.so` is 1.0 MB bigger for azul_layout alone, 1.5 MB for azul alone, 2.5 MB (3.1
  percent) for both. More units give LLVM less to inline across them, so the code differs a little.
- `-Zshare-generics` with 16 units is the best of the tested ones: azul_layout 3783 MB, azul 4789 MB, 70.8 s instead of 174.3 s for
  azul, and a `libazul.so` that is 1.9 MB smaller. It is a `-Z` flag of an unstable compiler. It is not an entry.
- Flags that do nothing for the peak: opt-level=2, lto off, embed-bitcode off, `-Zthreads=1`. Flags that raise it: debuginfo=1,
  fewer parallel jobs.

Where the peak is (`-Ztime-passes`, `rss` after each pass): both crates peak at the end of `codegen_to_LLVM_IR`, before the LLVM passes:
- azul_layout: metadata 2588 to 3593 MB, then `codegen_to_LLVM_IR` 3593 to 4657 MB (the peak, 4.9 s). The LLVM passes take 192 of
  238 s and the memory falls to 2287 MB.
- azul: type check 1826 to 2479 MB, MIR borrow check 2479 to 3359 MB, monomorphization 3714 to 4384 MB, `generate_crate_metadata`
  3395 to 4353 MB (+958 MB in 16 s), `codegen_to_LLVM_IR` 4355 to 5175 MB (the peak, 5.3 s). The LLVM passes take 220 of 271.6 s
  and the memory falls to 2181 MB; the link step 1158 MB.
So the memory is the IR of the whole crate in one unit, built in a few seconds; the long LLVM phase is not where it goes. This fits
what the units do: azul_layout is under the cap once the IR is split, and azul is already at 4384 MB before it makes any IR.

An earlier version of the azul table said the lines of `-Ztime-passes` stop at the resolve pass. That was a mistake of the table
script: the build cache of the runner had restored an older stderr file of the same crate (`azul.28138.stderr`, the format of the
first wrapper), and the script read it instead of the complete new file (`azul.15269.stderr`). `sweep_table.py` now takes the
newest file that ends with `total`.

The workaround entry `codegen-units-native-lane` (`workarounds/workarounds.toml`, status "to confirm", keeps "approximate") adds
`--config=profile.<profile>.package.azul-layout.codegen-units=16` and the same for `azul-dll` to a `cargo build`, `rustc` or
`install` of those two packages in a profile with codegen-units below 16 (prod-release has 1). It does not write a file. The
proof holds (`AzCI workaround prove`). It stays "to confirm" until a run builds the library with the flag as it is applied by
the entry (these measurements set the flag through the wrapper, and cargo's profile override gives the same `-C` flag).

## 14. rust.yml through AzCI: the ready jobs on two runners, against the baseline

What `AzCI check` calls ready. At the commit of this branch rust.yml has 98 jobs (166 after the matrices); 17 are ok, which means
every program and action of their steps is in the tool list: build_dll_linux, codegen_linux, content_state_lint, demos / codegen_linux,
demos / plan, docs_lock, documentation_paths, feature_matrix_check, go, layout_feature_check, no_std_check, npm, release_gate,
supply_chain_preflight, test_lib_e2e_build, test_lib_e2e_total, wasm32_check. 3 are native, 75 missing (apt-get blocks 40, the Windows
runner 17). `check` reads programs and actions only. It does not read what a job needs from other jobs (artifacts), from the network, from
secrets or from the GitHub context. Of the 17: 5 take artifacts, a secret or the context of a run (build_dll_linux, go, npm,
release_gate, test_lib_e2e_total); 2 are jobs of the called workflow demos.yml, which were not read; 2 need the tree of generated bindings
that codegen_linux makes (feature_matrix_check, wasm32_check; the steps of the local action codegen-tree unpack an artifact); 8 need no other job:
content_state_lint, docs_lock, documentation_paths (it checks out a second repository), supply_chain_preflight (a local action),
codegen_linux, layout_feature_check, no_std_check, test_lib_e2e_build. Five of the eight were run (below).

`AzCI export <file.yml> --dir D --job ID...` (new, `export.rs`) writes the steps of a job as scripts the way a runner of GitHub runs them
(a shell for each step, `env` of the job and of the step, `working-directory`, `GITHUB_ENV` and `GITHUB_PATH` carried on, the steps of a
local action opened, a step with an action that is not local left out and said so in the script, a step whose `if` is false or not known
left out), and `D/steps.txt` with a line for each job. `analysis/rust_yml_run.sh` takes such scripts and runs them on one runner.

What was run, and what it is. No runner of GitHub can be reached from another, so a `split --node` over two real runners is not
possible. The two runners are two sets of jobs, A (layout_feature_check, no_std_check) and B (test_lib_e2e_build, wasm32_check), each with
folders and a cache of its own; run 48961859481 ran B and then A on one machine (4 vCPU, 16 GB), so the two sets were measured, not at the
same time, and the wall of the two runners is the larger of the two. Three passes on each set:
P (plain: the script of the job as GitHub runs it, a target folder of its own for each job), W (the compile cache of AzCI on and empty;
the jobs share it), H (the same jobs again with the cache of W, fresh target folders). Seconds are of the job's script (what GitHub
adds around it: a machine, checkout, toolchain, 20 to 25 s, is not in them). Run 48961859481 (AMD EPYC 7763):

| job | GitHub, job in 4 real runs | P plain | W cache cold | H cache warm | peak (largest process) | cache in H |
|---|---:|---:|---:|---:|---:|---|
| layout_feature_check (runner A) | 151 to 220 s | 167.8 s, CPU 212 s | 196.1 s (+17 %) | 32.6 s (-81 %), CPU 55 s | 1287 MB (H: 473 MB) | 124 hits, 0 misses |
| no_std_check (runner A) | 38 to 54 s | 13.4 s | 15.9 s (+19 %) | 2.8 s (-79 %) | 930 MB | 4 hits |
| test_lib_e2e_build (runner B) | not in the runs | 130.4 s, CPU 338 s | 157.3 s (+21 %) | 27.7 s (-79 %), CPU 70 s | 4345 MB (H: 1193 MB) | 217 hits, 0 misses |
| wasm32_check (runner B) | 191 to 220 s | fails at once | | | | the tree of generated bindings is not there |
| wall of the two runners (A, B) | the longest job and a queue | 181 s | 212 s | 35.5 s | | |

The same jobs on an AMD EPYC 9V45 (run 48959207920): layout_feature_check 117.3 s plain, 141.1 s cold, 33.2 s warm (120 hits of 124);
no_std_check 9.8, 12.3, 2.0 s. A machine of another type changes the seconds by 40 percent (167.8 against 117.3 s), so the figures compare
only inside a run.

- What moves the wall is the cache, and only when it stays between runs. Run on a warm runner one after the other, the jobs take about
  what GitHub takes for them (the two jobs of A take 181 s one after the other; GitHub takes 151 to 220 s for the first alone and 38 to 54 s for the
  second, each on a machine of its own), so the placement does not speed these jobs up. The cache costs 17 to 21 percent more the first time and takes 79 to 81 percent off when it hits.
- Across the jobs of one run the cache hits nothing: in W the second job of a runner has 0 hits (no_std_check: 4 misses) and wasm32_check
  would not share with layout_feature_check either (other targets). That is what the unit graphs said (section 6, 13.7 percent identical).
  The 124 and 217 hits of H are the same jobs run again, as a second run of the same commit or a run of the next commit (section 10).
- The peak of memory is `time -v` of the whole script: the largest process, a rustc (the e2e test binary: 4.3 GB, 246 MB binary).
  CPU is user plus system seconds of all processes.
- Two things the run showed in the compile cache: a check (`--emit=dep-info,metadata`) of a crate that lists several library types
  (azul-layout: rlib, staticlib, cdylib) was passed through and compiled in every pass; it is cached now. And the lines of the event log
  were torn when two compiles ended together (a note that had the next line's time in it, which made one `hits saved` figure 1.5 x 10^12 s):
  each line is written in one write now.

The part that runs through AzCI. The python steps of two jobs (content_state_lint 11 steps, docs_lock 1) run in the WASM guest
(`wasmer/bash`, `python/python`) on two ssh nodes of the runner of the test (`split --node all`, two at a time, run r1797071739-5720; the
numbers are `AzCI report`). 12 steps, 7 passed, 5 failed, wall 39.6 s (41.3 s with the start of the nodes), the steps added up 39.9 s, so a
speed-up of 1.0x: the steps are short and the machine has 4 cores. The same scripts native on the runner one after the other (a runner of
GitHub): 10 passed, 2 failed (below).

| step | native | WASM (wall, peak) |
|---|---:|---|
| preflight_contracts.py (content_state_lint.2) | 1.3 s, 82 MB | 3.9 s, 292 MB (3.0x) |
| check_job_graph.py + tests (.7) | 1.9 s, 21 MB | 7.3 s, 265 MB (3.8x) |
| panic_surface.py (.9) | 0.6 s, 12 MB | 1.4 s, 220 MB (2.3x) |
| docs_lock.py ci | 0.0 s | 0.2 s, 13 MB |
| the three `grep` steps (.11 to .13) | 0.0 s | 0.1 to 1.7 s |

Why 5 of 12 did not pass in WASM. (a) `content_state_lint.4` (`demo_apps.py check`, 0.9 s): it fails natively too, in the same way:
"AzCI is a package of the workspace (libs/azci) but not in scripts/demo_apps.toml". That is a finding about this branch, not about AzCI
the runner: when the AzCI package lands on master, `content_state_lint` is red until the app has a row in `scripts/demo_apps.toml`
(platforms, or a line in `known_failing`). That entry is the owner's to choose, so it is not made here. (b) `.5` (`pip install pillow`, 1.6 s): the python
of the guest refuses pip (PEP 668, an externally managed environment) and the guest has no network; natively it passes (20.4 s). (c) `.8`
(`check_public_tree.py`, 0.3 s): no `git` in the guest (`FileNotFoundError: 'git'`); natively it passes (28.1 s). (d) two test steps:
`.10` (`test_sign_release`, 14.4 s, 672 MB, 13 of 23 tests fail; natively 3.0 s and it passes) and `.6` (4.7 s, 3 errors in 43 tests; it fails
natively too, 1 failure, so part of it is not the guest). The cause of each test was not read. The steps that pass read files only.

The report of the run (`AzCI report r1797071739-5720`): 12 steps on 2 nodes, 43 samples, 38.9 s from the first to the last record; peak resident
set of a step 13 to 672 MB, threads 1 to 32 (wasm python), CPU mean 0 to 164 percent of a core; "where the run was stuck: nowhere"; waits in
all: queue 219.3 s (12 steps, 2 at a time), tool download 0, cache 0; the sampler used 0.2 s of CPU on the nodes, 0.60 percent of the step time.

What is not done, and why. The cargo jobs did not run through the WASM guest: (1) the master tool store (tools.azlin.io) is not deployed,
so a runner cannot get the WASM rustc and cargo of the store; (2) the guest has no network, so cargo cannot fetch crates; (3) the WASM
rustc has only the WebAssembly and Cranelift backends, no LTO, and a sysroot of three targets (wasm32-wasip1, wasm64-wasip1, x86_64
linux), while wasm32_check and no_std_check check wasm32-unknown-unknown and aarch64-unknown-none; (4) the compile wrapper is a native
program. So the cargo part above is native steps with the wrapper of AzCI, and the part through AzCI is the python steps. AzCI records
numbers (`report`) only for jobs it starts in a guest; the `time -v` figures of the native part are not in a report. `check` should say
that a job needs an artifact, the network, a secret or the context of a run; it does since section 15.

## 15. What a job needs besides its programs

`check` said "ok" for a job whose tools are in the store, and the job could still fail at the first step: `wasm32_check` reads the
bindings tree of another job (`TREE_PATH` unbound without it). `check` now reads five more kinds of need and says for each job
one of: ready, ready after JOB, needs network, needs secret X, needs context Y. `--json` has the same under the key `ready`
(the list of ready jobs, the groups, and for each job the state, the tools and the sets `after`, `network`, `secrets`, `context`).
The text of `check` folds this into one verdict for each job (ready for the WASM lane, needs a store tool, needs a native node,
GitHub-only) and names every blocker by step number, command or action, reason and fix (`verdict.rs`).

- ready after JOB: a `download-artifact` step (the name or a pattern, also through a local action: `./.github/actions/codegen-tree`
  with its `inputs.os` and its default `path`), or a `${{ needs.JOB.outputs.x }}`, or the whole `needs` context (`toJSON(needs)`).
  The producer is the job whose `upload-artifact` has the name. A name that is made up when the job runs (`steps.x.outputs.name`)
  counts as a producer only when no other job has the name: in rust.yml the pyext job uploads one such name, and without this rule it
  was a producer of every artifact.
- needs network: `curl`, `wget`, `ssh`, `scp`, `rsync`, `gh`, `aws`, `docker pull` or `push`, `pip install` (also `python -m pip`, `uv`,
  `poetry`), `npm`, `yarn`, `pnpm` (install, publish, view, login), `git clone`, `fetch`, `pull`, `push` and `submodule update`, `cargo
  fetch`, `install`, `publish`, `vendor`, `update`, `add`, `rustup install` or `update`, `apt-get update` or `install`, `go get` or
  `mod`, a checkout of submodules or of another repository, and a `download-artifact` of another run. `cargo build` and `cargo test`
  are not counted: the registry comes from the cargo home of the node. `dtolnay/rust-toolchain` with `targets:` is not counted either.
  What a Python program opens is not read.
- needs secret X: the name in `secrets.X`, in the `env` of the workflow, the job or the step, in a `run` text or in a `with`. Never a value.
- needs context Y: a `${{ }}` part that AzCI cannot work out (`github.run_id`, `vars.X`, an `inputs.x` that no step passes), a
  `$GITHUB_*` or `$RUNNER_*` variable that a node does not set (`GITHUB_STEP_SUMMARY`, `GITHUB_REF_NAME`), or a download of an
  artifact that no job of the file makes.

A run is judged as a push, unless `--event` and `--input` say another run (section 25). `github.event_name` is `push` and the names under
`github.event.inputs` are empty, as they are on GitHub for a push. Without that, the line `CACHE_BUST: ${{ github.event.inputs.cache_bust == 'true' && github.run_id || '' }}` in the `env` of
the workflow made every job of rust.yml "need context". A part that the scope can work out asks for nothing: with the input empty the
expression is `''` and does not read `github.run_id`. `export` fills the same way: `CACHE_BUST` is exported empty, and a variable that
cannot be worked out is not exported and is told on a line `unresolved: job J, step N: NAME = text` (the script gets a comment).

rust.yml (98 jobs, 166 after the matrices) with the sample manifest of 44 tools, run 48972459473 (584 tests pass): ready 4
(`codegen_linux`, `layout_feature_check`, `no_std_check`, `test_lib_e2e_build`), ready after another job 4 (`wasm32_check` and
`feature_matrix_check` after `codegen_linux`, `test_lib_e2e_total` after `test_lib_e2e`, `release_gate` after the 61 jobs it
lists), needs network 3 (`build_dll_linux`: submodules, `content_state_lint`: pip, `supply_chain_preflight`: cargo vendor), needs
secret 2 (`docs_lock`: DOCS_LOCK_HASH, `npm`: NPM_TOKEN), needs context 2 (`documentation_paths`: GITHUB_STEP_SUMMARY and a
checkout of docproof; `go`: GITHUB_REF_NAME, the secret AZUL_GO_PAT and `git push`), tools not ready 65. The three jobs of the task
stay ready, and `wasm32_check` is "ready after codegen_linux" (it was `ready after build_pyext, codegen_linux` in the run before
the rule for made-up upload names, and "needs context" for every job in the run before the push model). `release_gate` reads
`toJSON(needs)`, so it waits for the jobs of its `needs:`.

What this does not read: the network use and the context of a Python program, a script file that a step starts through a variable, a
`uses:` of a reusable workflow (its jobs are read with `--called`), the `if:` of a step (a step that is skipped still counts), and
whether a secret is given on the node (only that the job names it).

## 16. The compile cache between two nodes over ssh

The cache only helps if it lasts between runs. The question: does a second machine hit what a first one built, over the `CacheStore` of
ssh, for the same commit and after a one-crate change? Script `analysis/cache_ssh.sh`, run 48972755035 (commit `d3d840d`). A GitHub runner
cannot reach another runner, so the two machines are two ssh servers on one runner (ports 2201 and 2202). Each serves its own cache folder
(`SetEnv AZCI_CACHE_DIR` in its sshd), so `AzCI __cache` on node a reads another store than on node b. The requests, the framing, the
digest checks and the strict mode are those of two machines. The network between them is the loopback: its bytes are counted, its time
is not a real link's. Every build is `cargo build -p azul-layout` (dev profile, 137 rlibs) in a fresh checkout path and a fresh target
folder. Runner: 4 cpus, AMD EPYC, 16 GB, rustc 1.100.1.

| build | what it is | seconds | hits | misses | where the hits came from |
|---|---|---|---|---|---|
| P | plain cargo, no wrapper | 53.1 | | | |
| L0 | wrapper, empty store, no peer | 62.0 | 0 | 137 | |
| A1 | node a, empty store, peer b: builds cold and pushes | 67.2 | 0 | 137 | |
| B1 | node b, another path, no peer | 9.5 | 135 | 0 | 135 local (what a pushed to b) |
| C1 | node c, empty store, peer a, another path | 15.4 | 135 | 0 | 135 from node a over ssh |
| C2 | node c, one crate changed (azul-layout), peer a | 41.8 | 133 | 1 | 133 local; the changed crate compiled in 27.8 s, pushed to a |
| A2 | node a, the changed commit, no peer | 9.7 | 135 | 0 | 135 local (the entry c pushed is there) |

- The wrapper costs 17 percent when the store is empty (62.0 against 53.1 s), the push to a peer 8 percent more (67.2 s). The warm build is
  a sixth of the plain one (9.5 s for B1, 15.4 s for C1, which also moves 797 MB over the loopback: 5.9 s more).
- All 137 lookups of the warm builds are served by the cache: 135 are hits, and 2 are hits that AzCI compiled again on purpose to check
  them (one in 50: `verify-ok`, in B1 `hyphenation` and `tfd`), so they cost a compile and are equal. The 98 passed-through lookups in
  the stats are binaries and proc-macros, which are not cached.
- A hit gives the same bytes: the 137 rlibs of A1 and of C1 (another node, another path) are equal, byte for byte, and so are those of A1
  and B1. Over the three stores 9 entries were compiled again to check: 9 equal, 0 different.
- After a change of one crate, the second machine compiles that crate only (1 miss, 27.8 s) and hits the rest; the result is pushed, and
  a third build on another machine (A2) hits it: 9.7 s.
- The stores: a and b hold 797 MB each after the first build (137 entries, 409 files); c has 1095 MB after the changed one. A cache folder
  of a dev build of azul-layout is as large as its target folder (debug info), which is why the cache limit is a tenth of the disk and
  entries are evicted by use.

The first run of the script (48971684367) found a bug, and it stayed unfixed in no earlier test: ssh binds its control socket to the path
`<cache folder>/ssh/cm-%C` (`%C` is 40 letters, and ssh adds a dot and 16 more), and a Unix socket path holds 103 bytes. On a runner
(`/home/runner/work/_temp/azci-cachessh/cache-a/ssh/...`) it was too long, every peer request failed, and with `AZCI_CACHE_STRICT=1` every
build stopped with the error (a configured peer that fails is an error, as it must be). The name is `cm-<12 letters>` now and a folder that
is too deep for any name gets no multiplexing (each request makes its own connection). Plain numbers of that first run: P 73.6 s, L0 89.6 s.

What is not shown: two machines on a real link (the time of 797 MB over a wire is the link's), more than two nodes at once, and a
prod-release build. The nodes of the mesh design find each other without a node list; here a peer is a name in the node store.

## 17. AzCI under the gates of the repository: what a landing needs

The question: may `libs/azci` use `unsafe` and the new `libc` dependency, and what do the lints of the repository need for a new
package, so that the landing after the restructure is one list. Nothing was changed outside `libs/azci` and `Cargo.lock`.

Run 48970660318 (`cargo test -p azlin-srcgate`, commit `fd1fac8`): all 35 gate binaries pass. No gate reads `libs/azci`: the roots of
the gates are `examples`, `core`, `css`, `layout`, `doc`, `dll/src` and the crate folders they name. To see what would fail if the
tree were a root, run 48970992974 copied `libs/azci` to `examples/azul-azci-probe` and ran the same tests with `--no-fail-fast`: 34
binaries pass, one fails.

- `keyring_lazy_gate` (`an_app_builds_and_asks_a_keyring_only_where_the_list_says`): two findings, `src/keychain.rs:90` and `:99`,
  both `AppKeyrings::closed_in(KEYRING_SERVICE, why)` (rule `keyring-built-by-an-app`). The list is `ALLOWED` in
  `libs/srcgate/tests/keyring_lazy_gate.rs`: one `Allow::rule("<path>/azci/src/keychain.rs", BUILT, "<reason>")`. The
  reason: `Keyrings::for_command` makes the gate and opens it at once (a command the person typed), `Keyrings::closed` leaves it
  closed until the person acts (the window; nothing asks yet). A file that is on the list and stops using the rule fails the gate,
  so the row goes with the code. The gate has `ROOTS = examples` with 500 files at least: after the restructure its root must
  name the new folders, and then the row is needed. The other rules of that gate (`keyring-asked-by-hand`,
  `gate-opened-at-construction`) find nothing in AzCI: it calls the keyring only through the gate.
- The other 34 binaries pass with the AzCI sources inside `examples/`. Among them are the gates whose root is the whole tree:
  `crypto_gate` (AzCI has no primitive crate; the hash is `azlin-crypto`), `azl1_layout_gate`, `azlin_handle_gate`, `chose_gate` and
  `confirm_purge_gate`. `env_gate` does not read `examples/` (its roots are the engine crates), so the many env reads of a command
  line program are not counted.

`unsafe`: allowed. No gate, script, `deny` or clippy rule forbids it in an app. Twelve crates of `examples/` use it, and several
forbid it for themselves only. `cargo-geiger` runs on the manifest of `dll` only and does not fail a run (`continue-on-error`).
AzCI has `unsafe` in one file, `src/metrics_mac.rs` (6 mentions: the libproc and statvfs calls, macOS only).

`libc`: allowed. It is a dependency of `azlin-cloud-kit`, `azlin-deliver`, `azlin-storage` and `dll` already, `supply-chain/config.toml`
has `[[exemptions.libc]]`, and `Cargo.lock` has the edge `AzCI -> libc` (committed on the branch). The dependency is for macOS only
(`[target.'cfg(target_os = "macos")'.dependencies]`).

What the other lints need, run on the tree of the branch (commit `fd1fac8` and the later ones):

- `scripts/preflight_contracts.py`, `scripts/check_public_tree.py`, `scripts/panic_surface.py`, `scripts/site_screens.py check-data`,
  `scripts/ci/check_job_graph.py check`: pass.
- `scripts/demo_apps.py check`: failed while the package was called `AzCI` ("AzCI is a package of the workspace but not in scripts/demo_apps.toml": the check
  lists every workspace package whose name matches `Az[A-Z][A-Za-z0-9]*`, and refuses the `link-static` feature of `azul-dll`). The owner chose the
  rename: the package is `azlin-azci`, the pattern does not match, no row is needed, and the demo gate and the naming contract do not apply.
  It passes since the restructure (see below).
- The root `Cargo.toml` `members` list has `"libs/azci"` already; after a move it is the new folder.
- `iso/lints/clippy.toml` (the disallowed methods such as `Path::exists`) is read for the crates the azul-apps lane names; AzCI is not
  one. The `clippy` job covers `azul-core`, `azul-css`, `azul-layout` and the panic-family crates, not AzCI. `documentation_paths`
  (docproof) was not run: it needs the pinned checkout of the checker.
- Tests of AzCI run in `cargo test -p azlin-azci`; there is no job for it in rust.yml. The runs of this branch use
  `scripts/remote.sh` with `--profile e2e-dll --no-default-features --features test-hooks,metrics-db`.

After the restructure (2026-12-12 evening). The package is `azlin-azci` in `libs/azci`, the binary is `azci`, the root `Cargo.toml` has the member line and
`Cargo.lock` has the `azlin-azci` entry (18 lines). Run 48985065562: `python3 scripts/demo_apps.py check` passes (34 apps, +1 QA-only, 220 built files: the package name
does not match `Az[A-Z]` any more). `cargo test -p azlin-srcgate` had one red test, `keyring_lazy_gate`, with the two findings of `keychain.rs`; the row is now in the
`ALLOWED` list of the branch (commit 7f06d0b214) and run 48987366477 is green (37 test binaries, 0 failed). The gate roots on master are `apps`, `libs` and `examples`, so no root line is needed.
The landing list is now: (1) the row in `keyring_lazy_gate.rs`; (2) the member line and `Cargo.lock`; (3) nothing for `unsafe` and `libc`.

## 18. What does not work, or is not known

- The queue time of hosted runners is only in the model as the spans in which other jobs of the account hold the slots, and
  the 18 jobs at once is a fit (section 1). Run 47445997421 is 31 percent short, and the cause is not found.
- Seconds of a compile unit are estimates (section 6). Nine unit graphs failed.
- Whether a Rust test job runs in WASM is a guess from its steps, not a test. The first run of rust.yml steps through AzCI (section 14)
  did the python steps only; no cargo job ran in a guest.
- The cache saving in the plan is computed from commit pairs and step times. The wrapper cache itself is measured for one dev build
  and three check or test builds (sections 10 and 14): a fifth of the time when it hits, 13 to 21 percent more when cold. A prod-release
  build with the cache is not measured. The hit share 0.72 is not a measured speed-up of a run.
- The fair line (section 11) gives the hosted runners the same hit share. Nothing says that rust.yml could reach it with
  `actions/cache` alone: its whole-folder keys miss on every change, and its store is 10 GB.
- The codegen-units entry is "to confirm": the flag was set through the wrapper, not through the profile override that the entry adds.
- The model does not know that 16 codegen units take azul_layout (build class) under the cap, while azul stays over.
- Prices are web figures dated 2026-12-12 (`analysis/prices.json`), to be checked on the order pages.
- Whether the bindings tree of the macOS job equals the Linux one is not checked (section 12.1).
- Why rustc leaves the cargo home as it is in one place of the azul_layout rlib after `--remap-path-prefix` is not known (section 10).

## 19. The e2e jobs of rust.yml through `azci job`, and the traces

Commit `981961a530` and the runs named below. The question of task 5: which jobs of rust.yml run through `azci job`, where (a guest or
native), how long they take against GitHub, and what stops the rest. The rule of the owner (flow 12.8): native only when it cannot
be avoided, and then one reason of a closed list: `wasm-lib-fails` (with the library and a run id), `graphics`, `os-sdk`, `memory`,
`kernel`. Anything else is written "unknown, needs a look" with the error. A job whose needs or files are assumed is never "passed": it is
"assumed". A step that publishes is never run.

### 19.1 One line for each job

GitHub time: the range of the jobs of the same name in the seven runs of the cost file. The machine is the runner of GitHub that
runs the remote jobs (4 vCPU, 16 GB; Intel Xeon 8370C in run 48979032632, AMD EPYC 9V74 in run 48986262039).

| job | GitHub | native (run 48979032632) | guest (run 48986262039, before a fix) | what stops the guest |
| --- | --- | --- | --- | --- |
| test_lib_e2e_build | 180 s | ran, 121.9 s, assumed | ran partly, 6.7 s, failed | step 3: cargo is not in the guest; reason memory (azul_layout 7828 MB over the 4096 MB of a wasm instance, runs 48931330565, 48931342951) |
| test_lib_e2e, slice 1 | 269 to 468 s (slice 1: about 288 s) | ran, 470.7 s, assumed | ran partly, 4.0 s, failed | step 2: `sudo` is not in the guest (apt-from-store matches); step 3 the test binary is an artifact nobody gave; step 4: `chmod` is not in the guest |
| codegen_linux | 937 to 970 s | ran, 894.8 s, assumed, approximated | ran, 10.3 s, failed | steps 4, 6, 7, 8: cargo is not in the guest, reason memory (azul_layout 5346 MB); step 10: `tar` is not in the guest |
| e2e_headless | 183 to 365 s | ran, 345.0 s, assumed | ran partly, 14.9 s, failed | step 3: `sudo`; step 5: the azul-doc binary is an artifact nobody gave; step 6: `chmod`; step 7: the program of step 5 is not there |
| test_lib_e2e_total | 17 s | not run | ran partly, 18.9 s, failed | the six slice summaries are artifacts nobody gave; the check itself ran and says 0 of 7485 scenarios accounted |
| export_code_e2e | 793 to 1154 s | not run | ran partly, 12.0 s, failed | `sudo`, `tar`, cargo (reason memory: azul 4962 MB, azul_layout 5346 MB), `cc`, and the codegen tree is an artifact nobody gave |
| build_dll_e2e (ubuntu-22.04) | 1220 to 2305 s | not run | ran partly, 46.6 s, failed | 9 blockers: `sudo`, `tar`, cargo (memory), `df`, `vm_stat`, `awk`, the action actions/setup-python; step 3 was a false failure, see 19.2 |
| e2e_native (ubuntu-22.04, 1 of 7 cells) | 227 to 1442 s | not run | ran partly, 9.9 s, failed | `sudo`, `tar`, the prebuilt DLL is an artifact nobody gave, the conformance programs need the codegen of the job before |
| e2e_native_expensive | not in the cost file | no Linux cell | no Linux cell | `azci job` says "no job e2e_native_expensive that runs on Linux" and stops |

All guest times are the time until the job ends with the steps that could not run marked. They are not times of the work: no job did
its work in a guest. The native times are times of the work, with the files of the jobs it waits for assumed.

What the native runs say:
- test_lib_e2e_build, codegen_linux, e2e_headless: 121.9 s against 180 s, 894.8 s against 937 to 970 s, 345.0 s against 183 to 365 s.
  All three are inside or near the range of GitHub. The step "Build the e2e_json test binary" is 121.6 s of the 121.9 s. The job
  runs as a native step because of memory: no wasm instance holds azul_layout.
- test_lib_e2e, slice 1: 470.7 s against about 288 s for the slice on GitHub. The step "Run slice 1" is 467.5 s. This is 1.6 times
  as long, on the same type of runner. The steps are native with the reason "unknown, needs a look". The cause of the 1.6 times is the
  runner: it is not the commit, not the number of scenarios and not AzCI. The same tree (commit b8d8bcb3f8, the commit of GitHub run
  48547370537) gave the same tally here as there (`total=7537 ran=1257 passed=1231 xfailed=26`), so the work is the same. Through
  `azci job` the slice took 506.0 and 511.6 s and run directly 517.4 and 491.8 s, so AzCI adds 0 to 3 percent. And in that one GitHub run
  the six slices, which hold the same kinds of scenarios and cost about the same (scenario i of the sorted list goes to slice i % 6 + 1),
  took 240, 247 and 259 s on three runners and 373, 414 and 438 s on the other three: a spread of 1.8 times between runners of one run,
  of which slice 1 had the quick end. The 489 to 533 s measured here on an AMD EPYC 7763 are 1.1 to 1.2 times the slowest slice of
  GitHub. What is shown: the time of this slice depends on the runner by a factor near 2, and AzCI does not add it. What is not shown:
  which processor or neighbour made the quick runners quick (the log of a GitHub job does not name the processor; `slice_compare.sh` prints it for our own runs,
  and both runs of it so far were on an EPYC 7763).
- The artifacts are collected: 246 MB (the test binary) and 367 MB (the azul-doc binary) with `--collect`, and given to the jobs after
  them with `--assume`. Those jobs report "assumed", never "passed".

### 19.2 What the guest runs found, and what was changed

- The guest has few programs. The missing ones, in the order they stop a step: `sudo`, `cargo`, `chmod`, `tar`, `awk`, `df`, `cc`,
  `vm_stat`. The store lists `coreutils`, `tar`, `awk`, `rustc`, `cargo` and `clang` as tools (the sample list, 44 tools), so
  most of them are a `--tool` away once a master store serves them; the runs above used an empty master on purpose. Part T of
  `analysis/job_e2e.sh` runs five of these jobs again with those tools (19.4).
- `sudo` is not meaningful in a guest. The workaround `apt-from-store` matches the font step (sudo apt-get install of packages that are
  data) and no other `sudo` step.
- A false failure found: step 3 of build_dll_e2e is `if [ "${{ steps.build-cache.outputs.cache-hit }}" != "true" ]`. The step of the
  cache is not run here, so its output was never filled, and bash stopped with "bad substitution". Fixed after the run: a step
  `actions/cache` (or `actions/cache/restore`) with an id gives `cache-hit` the value `false` to the steps after it, since nothing is restored
  here. An output that no step gave stays as written and is said on a line "unresolved".
- A guest step that needs Python gets the package `python/python` since commit 6e410d21b8 (the first smoke job stopped with
  `python3: command not found`, exit 79).
- `e2e_native_expensive` has no Linux cell. It is a job for a Mac and cannot be tried on this runner.

### 19.3 The reasons, counted

Over the nine guest reports there are 36 blockers: reason memory 8 (azul_layout or azul over the 4096 MB of a wasm instance), `unknown,
needs a look` 28 (the missing programs above, the artifacts nobody gave, an action that is not run). No blocker was `wasm-lib-fails`,
`graphics`, `os-sdk` or `kernel`. A blocker "unknown" with the text "the program X is not in the guest" is not a reason of the
closed list: it says the guest base lacks a program, and the next step is the tool of the store. A workaround entry matches in two
places: `apt-from-store` for the fonts, and `rustc-wrapper-cache` for the codegen unit tests (it matches the cargo command, and
the cargo is the missing piece).

### 19.4 Part T: the same jobs with the tools of the master store

Run 48987891269 (commit `396369c9bb`). The master store `https://tools.azlin.io/v1` does not resolve from a runner (`curl: (6) Could not
resolve host`; the probe of the script says http 000). The five jobs of part T stop at once, with exit 2 and the line `tools: https://tools.azlin.io/v1/index.json:
curl: (6) Could not resolve host: tools.azlin.io`. That is the right answer: a configured store that fails is an error, there is no
fallback to nothing. So the question "how far does a guest get with `coreutils`, `tar` and `awk`" has no answer yet. It needs the master up, or
a store folder on the runner (`AZCI_TOOLS=<folder>`). Blocked here; I stop at this result.

Part T with a store built on the runner (`job_e2e.sh own`, run 49003754964 on commit 463dd69edc, an EPYC 7763). `ingest.sh` makes coreutils 1.0.27, tar 1.35.0
and awk 20261106 in 23 s, `upload.py` writes them into a database file (identity), `AZCI_TOOLS` names it, and the eight guest jobs run with
`--tool coreutils --tool tar --tool awk`. The tools are taken from the store ("tools: this run uses coreutils 1.0.27" and the two others). The jobs have 35 blockers
against 36 without a store (run 48986262039). Those that say "the program X is not in the guest" go from 23 to 18. What the store cured is `tar`
(5 blockers). What stays: `cargo` 7 and `cc` 1 (a toolchain, no tool in the store), `sudo` 6 (the fonts step; apt is the workaround `apt-from-store`),
`chmod` 2 (the coreutils package of the store has no `chmod`), `df` 1 and `vm_stat` 1 (a macOS program in a step of a Linux job). The other 17 blockers are
the artifacts nobody gave (4) and steps that need `target/codegen`, a file of such an artifact or an action that is not run (13). So awk and coreutils (for what they have) are in the guest now,
and the next blockers are the toolchain, `sudo`, and `chmod`. No job passed in the guest, as before.

Part G of the same run, after the change of 19.2: build_dll_e2e has 8 blockers instead of 9, and its step 3 passes in 0.1 s. The other
eight guest reports have the same blockers as before (655 tests pass, 0 fail).

### 19.5 Traces for the speculation idea (task 6)

`azci trace record|replay|static` and `azci split --speculate`. The record keeps for each step the paths it read, wrote, listed and
asked about, and counts of syscalls, never a command line, a variable or a secret name (a path that looks like a secret is a count).
The raw trace of a step is cut at `AZCI_TRACE_MOST_BYTES` (default 256 MB, range 4 KiB to 4 GiB, a bad value prints a diagnostic and
takes the default); a cut trace says so, and is not used for a schedule. Wasmer 7.6.0 logs a file open as `path_open2`, and does not log
`clock_time_get`.

Run 48977811031, twelve python steps of rust.yml jobs: the reading from the scripts alone (`trace static`) finds all six
reruns that the trace finds (steps 4 to 9) and two more (steps 2 and 3, a conservative guess). The wall time is 28.5 s from the
scripts and 25.1 s from the trace. A real `split --speculate` runs the same six steps again and is at 0.4 to 0.5 times the speed of
the serial run. So the static reading is the one to rely on; the trace is the check of it. On the three native jobs of 19.1 the static
reading finds: test_lib_e2e_build one step that stands; codegen_linux five steps, 893.9 s serial, steps 2 to 4 wait for each other
because cargo writes `target`, step 5 alone, gain 0.0 s; e2e_headless three steps, two of them alone, gain 0.0 s.

### 19.6 `azci regress`

The runner for our own cases, in the format of `regress/case-format.toml` of the tools side. 19 cases of the app (`libs/azci/regress/cases`, kind
`fact`), all `ok` on the official Wasmer 7.6.0 in 66 to 91 s (runs 48985065562, 48986246821). They guard: `check` and `--observed`, `export`,
the workarounds (`workaround prove`), the closed list of reasons, `azci job` (assume, no seed, guest package, GITHUB_ENV, publisher never,
toolchain approximated, step limit), the trace (records opens, secret paths, cut not used, `__pycache__`), the compile cache in another
folder, and the ssh control socket. The table is `regress/COVERAGE-app.md`. First run: 15 `ok`, 4 `REGRESSION` (the expected text of four cases was a
guess; the output of a real run is the reference). Deviations from the case format, to tell the tools side: an output line `SKIP <reason>` with exit 0 is
a SKIP; `{azci}` and `$AZCI_BIN` name the program; a time check has a slack of 1 s (baseline seconds round to 0.0 for a smoke of 0.1 s); keys that
the format does not name are refused (INVALID, exit 2); `regress baseline --update --yes` is the only writer of `baseline.toml`.

### 19.7 What does not work, or is not known (additions to section 18)

- No job did its work in a guest. The guest lacks coreutils, tar, awk and cargo until a store gives them (19.4). The cargo jobs of rust.yml stay
  native for memory.
- Slice 1 of test_lib_e2e takes 1.6 times as long natively as on GitHub. The cause is the runner (19.1): the six slices of one GitHub run
  took 240 to 438 s. Which processor made the quick ones quick is not known.
- The jobs export_code_e2e, build_dll_e2e and e2e_native were not run natively: they need the files of other jobs, and each takes 800 to 2300 s on GitHub.
- `${{ steps.X.outputs.Y }}` of a step that ran (written to `GITHUB_OUTPUT`) is not read back for the later steps. The cache steps are the only ones answered.
- A `plan` table with a node name over 14 characters pushed the columns out of line (fixed). A made-up node with `speed = 1.0` was read as
  one thousandth of a core and gave a plan of 443 hours (the unit is thousandths; a value below 10 is refused now).

## 20. The plan with the hosted macOS jobs set aside

The owner asked two things. What does the plan say when the macOS jobs are not in it? And was the 3.5 h of section 12 measured?

It was not. The 3.47 h of section 12 is model output: four own Linux machines, the hosted macOS pool of the account (5 slots, other runs
holding them), cache 0.72 on the own machines. Section 12 reads as if it were a floor of the run. It is the floor of that model. No run
has measured it, and no run has ever run without macOS.

### 20.1 What is real

These are measured on GitHub, from the start and the end of each job of run 47498680679. Nothing here is simulated.

| real, run 47498680679 | |
|---|---:|
| wall time of the run | 4.89 h (17599 s) |
| jobs | 142 |
| job time in all | 28.15 h |
| of it the 24 jobs that need a Mac | 8.25 h |
| of it the other 118 jobs | 19.89 h |
| last Mac job ends at | 4.81 h |
| last other job ends at | 4.89 h |
| most Mac jobs at once | 5 |
| longest job | 87 min (a macOS job) |

The Mac jobs are found by name: `macos`, `ios-`, `icu_macos`, `darwin` and `(brew)`. These are the 24 jobs that the model leaves out (20.5):
19 of them have `macos`, `ios-` or `icu_macos` in the name, and five do not (the three cross checks and the cross build for `darwin`,
and the `brew` check of the documented install, which runs on a Mac). The run ended with jobs that need a macOS build (`Build Binaries
(macos-15)` ended at 4.07 h; the deploy jobs behind it ran until 4.89 h). So even in the real run the Mac jobs ended before the
run did, and the jobs behind them decided the end.

### 20.2 What the model says

Every other number in this section is MODEL OUTPUT, not a measurement. The mean absolute error of the model against the real wall time
is 9 percent over seven runs, six of them within 15 percent (section 1). That error is for the hosted plan of runs that happened. A cell
with own machines, a speed ratio of the wasm lane or a cache share has this error and the error of its assumptions on top. Nobody has
measured those machines. Read a cell as 9 percent or worse, and read the differences between neighbours that are smaller than that as
nothing.

How macOS is left out: FILTERED. The network has no macOS node (`analysis/nomac_network.py` removes it and its pool). `plan
--skip-unrunnable` does not place a job that no node can take, and does not hold back the jobs that wait for it: they start as if it
had passed at once. The jobs of the other runs of the account stay in the plan as busy spans of the Linux pool. The hosted slots are not
unlimited. Without `--skip-unrunnable` the plan would hold the jobs behind a macOS job back for ever.

Cells: wall hours / machine hours. Wall is the end of the plan (`makespan_s`). Machine hours is the sum of the seconds of the placed jobs
on the machines they ran on (`summed_s`), so it counts a job once, however many cores it takes. The wasm speed ratio is how many times
longer the compile steps of a job take in the wasm lane than their native seconds (section 9); the native lane is on, so a job that is
over the cap of the wasm lane or needs the native lane runs native. The cache share 0.72 is the share of the compile work a cache hits
(section 10), on the own machines. An own machine has 8 cores, 32 GB, a 1 Gbit link and the speed of a hosted core.

Check against the real run: the model puts the hosted run with macOS at 5.1 h wall and 28.3 h of job time. The real run took 4.89 h
and 28.15 h (+4 percent and +0.5 percent). With macOS set aside it puts the other 112 jobs at 20.0 h; the real figure for the other
118 jobs is 19.89 h (+0.6 percent). The run has 142 jobs and the model 136: six jobs of the run are not among the 136 of the model.

#### run 47498680679

| hosted runners of GitHub, the speed they have | wall h / machine h | jobs placed | jobs left out |
|---|---:|---:|---:|
| with macOS (the model of section 1) | 5.1 / 28.3 | 136 of 136 | 0 |
| macOS set aside | 3.6 / 20.0 | 112 of 136 | 24 |

Own machines instead of the hosted Linux runners, macOS set aside, cache off. Rows: own machines (8 cores, speed of a
hosted core). Columns: how many times slower the wasm lane compiles than the native one.

| own machines | ratio 3.4 | ratio 2.5 | ratio 2.0 | ratio 1.5 | ratio 1.0 |
|---|---:|---:|---:|---:|---:|
| 1 | 13.2 / 31.2 | 11.0 / 27.0 | 9.9 / 24.6 | 8.7 / 22.3 | 7.5 / 19.9 |
| 2 | 7.5 / 31.2 | 6.3 / 27.0 | 5.6 / 24.6 | 4.8 / 22.3 | 4.0 / 19.9 |
| 4 | 4.9 / 31.2 | 3.9 / 27.0 | 3.4 / 24.6 | 2.9 / 22.3 | 2.3 / 19.9 |
| 8 | 4.2 / 31.2 | 3.2 / 27.0 | 2.7 / 24.6 | 2.3 / 22.3 | 2.1 / 19.9 |

Own machines instead of the hosted Linux runners, macOS set aside, cache 0.72. Rows: own machines (8 cores, speed of a
hosted core). Columns: how many times slower the wasm lane compiles than the native one.

| own machines | ratio 3.4 | ratio 2.5 | ratio 2.0 | ratio 1.5 | ratio 1.0 |
|---|---:|---:|---:|---:|---:|
| 1 | 6.9 / 18.7 | 6.3 / 17.6 | 6.0 / 16.9 | 5.6 / 16.2 | 5.3 / 15.6 |
| 2 | 3.7 / 18.7 | 3.4 / 17.6 | 3.2 / 16.9 | 3.1 / 16.2 | 2.9 / 15.6 |
| 4 | 2.1 / 18.7 | 2.1 / 17.6 | 2.1 / 16.9 | 2.1 / 16.3 | 2.1 / 15.6 |
| 8 | 2.1 / 18.8 | 2.1 / 17.6 | 2.1 / 16.9 | 2.1 / 16.3 | 2.1 / 15.6 |

The same with the hosted macOS runners left in (ratio 3.4), to show what the filter changes:

| own machines | cache off | cache 0.72 |
|---|---:|---:|
| 1 + hosted macOS | 13.2 / 39.5 | 6.9 / 27.0 |
| 2 + hosted macOS | 7.5 / 39.5 | 3.7 / 27.0 |
| 4 + hosted macOS | 4.9 / 39.5 | 3.5 / 27.0 |
| 8 + hosted macOS | 4.2 / 39.5 | 3.5 / 27.0 |

Left out of the own-machine cells: 24 of 136 jobs; 30 jobs use the native lane, 51 are over the cap of the wasm lane.

#### workflow of master

| hosted runners of GitHub, the speed they have | wall h / machine h | jobs placed | jobs left out |
|---|---:|---:|---:|
| with macOS (the model of section 1) | 6.7 / 43.8 | 231 of 231 | 0 |
| macOS set aside | 6.2 / 34.8 | 203 of 231 | 28 |

Own machines instead of the hosted Linux runners, macOS set aside, cache off. Rows: own machines (8 cores, speed of a
hosted core). Columns: how many times slower the wasm lane compiles than the native one.

| own machines | ratio 3.4 | ratio 2.5 | ratio 2.0 | ratio 1.5 | ratio 1.0 |
|---|---:|---:|---:|---:|---:|
| 1 | 17.0 / 46.4 | 14.8 / 42.0 | 13.5 / 39.6 | 12.3 / 37.1 | 11.2 / 34.7 |
| 2 | 10.1 / 46.4 | 8.7 / 42.0 | 8.0 / 39.5 | 7.3 / 37.1 | 6.6 / 34.6 |
| 4 | 6.1 / 46.4 | 5.4 / 42.0 | 5.0 / 39.5 | 4.6 / 37.1 | 4.2 / 34.6 |
| 8 | 4.9 / 46.4 | 3.9 / 42.0 | 3.7 / 39.5 | 3.4 / 37.1 | 3.0 / 34.6 |

Own machines instead of the hosted Linux runners, macOS set aside, cache 0.72. Rows: own machines (8 cores, speed of a
hosted core). Columns: how many times slower the wasm lane compiles than the native one.

| own machines | ratio 3.4 | ratio 2.5 | ratio 2.0 | ratio 1.5 | ratio 1.0 |
|---|---:|---:|---:|---:|---:|
| 1 | 10.6 / 33.3 | 10.1 / 32.1 | 9.8 / 31.4 | 9.5 / 30.7 | 9.3 / 30.0 |
| 2 | 6.3 / 33.3 | 5.8 / 32.1 | 5.8 / 31.4 | 5.6 / 30.7 | 5.4 / 30.0 |
| 4 | 4.0 / 33.3 | 3.9 / 32.1 | 3.8 / 31.4 | 3.9 / 30.7 | 3.8 / 30.0 |
| 8 | 2.9 / 33.3 | 2.8 / 32.1 | 2.7 / 31.4 | 2.7 / 30.7 | 2.7 / 30.0 |

The same with the hosted macOS runners left in (ratio 3.4), to show what the filter changes:

| own machines | cache off | cache 0.72 |
|---|---:|---:|
| 1 + hosted macOS | 16.5 / 55.4 | 10.1 / 42.3 |
| 2 + hosted macOS | 9.7 / 55.4 | 6.2 / 42.3 |
| 4 + hosted macOS | 6.4 / 55.4 | 4.4 / 42.3 |
| 8 + hosted macOS | 4.8 / 55.4 | 3.8 / 42.3 |

Left out of the own-machine cells: 28 of 231 jobs; 32 jobs use the native lane, 53 are over the cap of the wasm lane.


### 20.3 What the tables say

1. Without macOS, on the hosted runners, the model says 3.6 h for run 47498680679 (the real run took 4.89 h with it). The 3.5 h of section 12
   was never a macOS-free number: it is own 4 with macOS in. With macOS set aside and the same four machines and the cache, the model
   says 2.1 h.
2. With the cache at 0.72 the wall time is 2.1 h from four own machines on, whatever the ratio. With the cache off it follows the
   ratio: with four machines 4.9 h at 3.4, 3.4 h at 2.0, 2.3 h at 1.0. So below four machines the machines decide, and from four on the
   chain of jobs that needs each other does, as far as the model goes.
3. Without the cache the wasm lane costs machine time: at ratio 3.4 31.2 h, against 20.0 h on the hosted runners (+56 percent). The cache
   0.72 takes it to 18.7 h, which is below the hosted figure. At ratio 1.0 it is 19.9 h, the hosted figure, as it must be.
4. With macOS left in (the last table of each block) four own machines and no cache are at 4.9 h, the same as without it. With the cache
   they are at 3.5 h, against 2.1 h. So macOS is the floor only once the cache has brought the Linux jobs down.
5. The workflow of master was never run as a whole, so there is no real run for it and no calibration. 32 of its 231 jobs have no
   measured seconds and take the median of the others. Read its cells as a shape, not as hours.

### 20.4 The chain behind the 2.1 h

The cache cells of 20.2 do not move from four own machines on. Something other than the Linux compile decides the end. This is what it is.
The cell is four own machines, ratio 2.0, cache 0.72. Eight machines at ratio 1.0 end one minute later (2 h 05 min) with the same chain. The plan
(`bash analysis/nomac.sh 47498680679 detail`, run 48992510839) ends at 2 h 04 min, and the jobs that end it are these nine, each waiting
for the one before it. Left: the same job in run 47498680679, REAL (from the start and end of each job on GitHub; "ready" is the end of
the last job it needs). Right: MODEL OUTPUT (the seconds of a job are the measured seconds of that run).

| job | real: ready | real: started | real: ran | real: ended | model: ready | model: waited | model: ran | model: ended |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Supply chain preflight | - | 4 s | 1 min 43 s | 1 min 47 s | 0 s | 0 s | 1 min 19 s | 1 min 45 s |
| Architecture + release contracts | 1 min 47 s | 11 min 42 s | 57 s | 12 min 39 s | 1 min 45 s | 0 s | 45 s | 2 min 43 s |
| Generate bindings (Windows), hosted | 12 min 39 s | 20 min 15 s | 16 min 24 s | 36 min 39 s | 2 min 43 s | 52 s | 15 min 29 s | 20 min 03 s |
| Build Python extension (windows-2022), hosted | 1 h 16 min (a) | 2 h 08 min | 44 min 53 s | 2 h 53 min | 20 min 03 s | 8 min 49 s | 42 min 59 s | 1 h 13 min |
| Build Binaries (windows-2022), hosted | 3 h 40 min (b) | 3 h 43 min | 1 min 08 s | 3 h 44 min | 1 h 13 min | 16 min 59 s | 4 s | 1 h 32 min |
| Build Linux Packages | 4 h 04 min (c) | 4 h 14 min | 14 min 01 s | 4 h 28 min | 1 h 32 min | 0 s | 12 min 47 s | 1 h 46 min |
| Deploy to GitHub Pages | 4 h 28 min | 4 h 28 min | 11 min 23 s | 4 h 40 min | 1 h 46 min | 0 s | 6 min 14 s | 1 h 57 min |
| Publish to GitHub Pages | 4 h 40 min | 4 h 40 min | 3 min 50 s | 4 h 44 min | 1 h 57 min | 0 s | 3 min 49 s | 2 h 01 min |
| Verify documented install (apt) | 4 h 44 min | 4 h 48 min | 3 min 38 s | 4 h 52 min | 2 h 01 min | 0 s | 3 min 13 s | 2 h 04 min |

(a) Feature Matrix Check, which waited for the macOS bindings. (b) Build Python extension (macos-15). (c) Build Binaries (macos-15).
The last job of the real run, Verify documented install (cargo), ended at 4 h 53 min.

What the table says:

1. The chain is the hosted Windows chain, then the packaging and deploy tail. Three of the nine jobs run on hosted Windows runners. They
   run 58 min 32 s in the model and wait 26 min 40 s for a slot, 1 h 29 min together. The Linux jobs that compile (the bindings, the
   tests, the feature check) are not on it: with the cache they end before the Windows jobs do.
2. A Windows job cannot run on an own Linux machine, in either lane. The model gives these jobs the seconds they took on GitHub, on the
   hosted pool, whatever the ratio and the cache are. So the ratio and the cache do not touch three of the nine jobs, and the tail
   (Build Linux Packages and after, 26 min of running) has no cargo command in it: it packs, deploys and verifies files. The ratio has nothing to act on.
3. The waits are not the model's choice. The pool `gh` has 18 slots for the Linux and Windows runners of the account, and the model
   fills it with the jobs that the other runs of the account held at that time (the spans of `account.toml`). The two long waits are
   8 min 49 s for Build Python extension (windows-2022) and 16 min 59 s for Build Binaries (windows-2022).
4. The real run waited longer. Build Python extension (windows-2022) started 51 min after the last job it needs had ended (real; the
   model: 8 min 49 s), and the real chain ran through macOS: Build Python extension (macos-15) ended at 3 h 40 min and Build Binaries
   (macos-15) at 4 h 04 min. With macOS set aside the real chain would have been the Windows one, which is what the model shows. The
   real run has no number for that, because it has never run without macOS.
5. What the ratio is worth once the cache is on: nothing from four own machines on, at any ratio between 1.0 and 3.4, because the 2 h 04 min
   are Windows jobs, waits for slots of GitHub and a tail without a compile. Below four machines the machines decide again: one machine
   takes 6.9 h at ratio 3.4 and 5.3 h at 1.0, two machines 3.7 h and 2.9 h (20.2). Without the cache the Linux compile is the chain at
   four machines (4 h 54 min at ratio 3.4: Generate bindings (Linux) 39 min 37 s, DLL tests + feature check 1 h 37 min, Azlin + support
   crate tests 1 h 31 min, then the same tail) and then the ratio is worth 4.9 h against 2.3 h.

6. What the floor is made of, by taking its parts away one at a time (`bash analysis/nomac.sh 47498680679 floor`, run 48997390414, cache 0.72;
   MODEL OUTPUT; the minutes are the end of the plan). "Spans" are the slots that other runs of the account held at that time. "Own
   Windows" is one own Windows machine (8 cores, 32 GB, native) that a Windows job takes before a hosted runner.

   | machines, variant | ratio 3.4 | ratio 2.0 | ratio 1.0 |
   |---|---:|---:|---:|
   | 4 own, as the account is | 2 h 07 min | 2 h 04 min | 2 h 05 min |
   | 4 own, without the spans of other runs | 2 h 09 min | 1 h 56 min | 1 h 41 min |
   | 4 own, one own Windows machine | 2 h 10 min | 1 h 58 min | 1 h 57 min |
   | 4 own, without spans, one own Windows machine | 2 h 10 min | 1 h 55 min | 1 h 52 min |
   | 8 own, as the account is | 2 h 07 min | 2 h 04 min | 2 h 05 min |
   | 8 own, without the spans of other runs | 1 h 48 min | 1 h 41 min | 1 h 38 min |
   | 8 own, one own Windows machine | 1 h 58 min | 1 h 58 min | 1 h 57 min |
   | 8 own, without spans, one own Windows machine | 1 h 53 min | 1 h 53 min | 1 h 53 min |
   | 4 own, without spans, three own Windows machines | 2 h 09 min | 1 h 56 min | 1 h 41 min |
   | 8 own, without spans, three own Windows machines | 1 h 48 min | 1 h 41 min | 1 h 38 min |

   Three things follow. The waits for the slots of the account are worth 8 to 27 minutes once the Linux machines are fast enough (none at four
   machines and ratio 3.4): 2 h 04 min becomes 1 h 41 min at eight machines and ratio 2.0, and 1 h 38 min at ratio 1.0. What stays when they are gone is the chain itself, 1 h 38 min at the best, and it is the chain of
   the table above: the hosted Windows jobs and the tail. One own Windows machine does not make it shorter, it makes it longer (1 h 38 min
   becomes 1 h 53 min at eight machines). The likely reason is that the Windows jobs of the run then stand in the queue of one machine, where
   the hosted runners take them side by side. The cells with three own Windows machines (run 49000609219) show it: they end exactly where the cells
   without any own Windows machine end, 1 h 41 min and 1 h 38 min, so three machines take the Windows jobs of the run side by side and add nothing
   to the chain, and the one machine was the queue. Eight own machines against four change the end only without the spans (1 h 56 min against 1 h 41 min at ratio 2.0);
   with the spans of the account the two end together, 2 h 04 min, because the Windows jobs wait for the same slots.
   For the workflow of master (231 jobs, 28 left out) the same cells give 4 h 00 min to 3 h 50 min on four machines and 2 h 52 min to 2 h 39 min on eight,
   so there the number of machines still decides, and the best cell is 2 h 21 min (eight machines, no spans, three own Windows machines, ratio 2.0;
   four machines with three Windows machines and ratio 1.0 end at 2 h 37 min).

### 20.5 The 24 jobs that are left out

The plan leaves out 24 of the 136 jobs of run 47498680679 (28 of 231 for the workflow of master). Every one of them needs a Mac. The
network of these cells has no macOS node, so no node takes them, and `--skip-unrunnable` lets what needs them go on as if they had
passed. `bash analysis/nomac.sh 47498680679 detail` lists them (run 48994329449). The plan text used to give the reason of the first
node it asked, "gh-linux-3: it runs only linux jobs", for a macOS job. That sentence says which node was asked first, not why. When no
node has the system of a job, the plan now says "no node runs macos jobs".

The jobs, with the seconds they took in run 47498680679 (REAL, from the start and end of each job on GitHub). 24 jobs, 8.25 h.

| group | jobs | real hours |
|---|---:|---:|
| Generate bindings (macOS) | 1 | 0.26 |
| Cross-Compile Check (x86_64-apple-darwin, twice), Cross-Compile Check (aarch64-apple-darwin), Cross-Build (x86_64-apple-darwin) | 4 | 0.83 |
| The build chain on macos-15: Build lean libazul, Build azuldbg swap-in, Build Python extension, Build Binaries, Build E2E DLL | 5 | 3.76 |
| Tests and checks on macos-15: FFI Safety Tests, ICU Parity (icu_macos), C FFI Compile, Dependency tree, AZ_E2E c-cpp, rust, scripting-a, scripting-b, scripting-c, scripting-x1, scripting-x2 | 11 | 3.01 |
| Mobile libazul (ios-arm64, ios-sim-arm64) | 2 | 0.35 |
| Verify documented install (brew) | 1 | 0.06 |

For master the four more are Demo apps / Generate bindings (macOS), Demo apps / Boot test (iOS Simulator), AzWorkspace testbeds
(macos-arm64) and azdrive test beds (macos). Master has never run as a whole, so these four have no real seconds.

Nothing else is left out: no job is dropped for a missing tool, for memory, or for a lane (`--assume-runnable` takes every program
for there, and the native lane takes the jobs over the cap of the wasm lane). So the 24 are the price of the filter and nothing more.

## 21. `azci wait`, `watch` and the estimate: a caller that does not poll

An agent that starts a job must not ask for its state again and again. Every look costs a call and says nothing new. Three commands now
give it one answer, or one short line for each change. The outputs of every block below are real: `analysis/real_outputs.sh`, run
48992510839 (a runner, 4 cpus; nothing simulated, no node). The brief `azci_real_outputs_2026-12-12.md` has them in full.

### 21.1 What is built

| command | what it does |
|---|---|
| `azci wait <job>... [--any \| --all] [--timeout 90s\|30m\|2h] [--json]` | prints nothing while it waits and one answer at the end. A failed job comes with its failed step, its exit code, the last 20 lines of the log of that step and the command for the whole log. Exit 0 passed, the exit code of the job (1 if it has none) failed, 130 cancelled, 10 still running |
| `azci watch [<job>...] [--json] [--timeout T]` | one short line for each change of a job: queued, started, step N done, failed, finished. The id comes first. Exit 0, 1 or 10 |
| `azci run --json` | one line at once: id, state, node, place in line, slots, `over_slots`, the estimate in minutes and what it rests on |
| `azci run --and-wait` | waits up to 120 s (or `--timeout`) and prints the answer of `wait` |
| `azci install claude [--to FILE]` | prints the skill text; `--to` writes it to a file that does not exist yet |
| steps file of `azci job` | each step of a workflow job is written when it ends; `wait` names the failed step and reads the log of the guest that ran it |

A timeout is read as `90s`, `30m`, `2h` or a number of seconds. Less than a second is a second, more than a day is a day, and the answer says
that it was changed. A wait for more than 64 jobs is refused. JSON lines keep the id first, and the answer of `wait` starts with the state.

Lines of the real run:

```
$ azci run --json -- echo hello
{"id":5,"state":"queued","node":"here","position":0,"slots":1,"over_slots":false,"eta_min":0.1,"basis":"the median of 1 earlier passed run of this command"}
$ azci wait 8 9 --timeout 1s --json
{"state":"running","jobs":[{"id":9,"state":"passed","exit":0,"ms":58}],"running":[8],"exit":10}
$ azci watch 13
13 step 1 done 0.2 s: First step
13 step 2 failed 0.1 s: Second step
13 step 3 not run 0.0 s: Third step
13 failed exit 4 at step 2 "Second step": azci wait 13
```

### 21.2 The estimate

The estimate is the median of the earlier passed runs of the same command on this machine. A command that never ran has no number, and says
so. `position` is the number of jobs that run ahead of it now, `slots` the number of jobs this machine runs at once (`plan::slots_here`:
cores divided by the cores a job asks for), and `over_slots` says that the job is past what the machine takes at once. There is no
queue: every job starts at once. The fields tell the caller, they do not hold a job back.

### 21.3 What is not built

- A queue (`planning/ci-mesh-cli.md`: at most 2 jobs at once, the third waits).
- `--json` and `--and-wait` with `--node`: they are refused.
- Step events for a plain `azci run`: it has one step. Only `azci job` in a guest writes the steps file.
- `azci watch` follows jobs, not a run of a workflow, and `install git-hook`, `enable`, `repos`, `mcp` and the other targets of `install` do not exist.
- `azci install claude` does not touch the settings of Claude Code and does not look for `.azlin/ci.toml`.

### 21.4 Tests

`follow_test.rs` has 26 tests, `job_run_test.rs` one more. They cover the timeout words and their limits, the order of answers (`--any`, `--all`, a lost job,
a cancelled job), the digest of a failed step in text and JSON, the singular "the last line of its log", the order of the JSON keys,
the events of `watch` and its end, the estimate (median, position, slots, a command that never ran) and the skill text. Counts of run 48992510839
(headless): 680 passed, 0 failed. After the removal of the two unused modules (section 22) the counts of run 48997390414 are 671 headless and 678 with the default features, 0 failed.

## 22. Code not landed

Two modules were taken out of the crate because no command calls them: `shadow.rs` (the record of a shadow run) and `run_state.rs` (the
result model of a step with `--strict` and `--best-effort`), each with its test file. Commit 71f258ae70 on master still holds them,
so they come back when the command that uses them is built. The only part of `run_state.rs` that a command used, the line "ran with 3
workarounds (2 same, 1 approximated)", is now in `workaround_cmd.rs`.

The shadow run is a later item, and it is the right way to prove parity for rust.yml: GitHub and AzCI run the same commit, and the
record lists what differs. It needs four things.

1. The facts of the GitHub run for each job: the conclusion, the result and seconds of each step (`gh api` for the jobs of the run), the
   test counts read from the log of the step, the names of the files of the artifacts, and the footprint (wall seconds, CPU seconds,
   peak memory, disk).
2. The same facts from an AzCI run of the same commit: `azci job` for each job of the workflow with `--json-to` and `--collect`, and the
   metrics of the run.
3. The record (one format, one number, a reader refuses another) and its diff: exit code, test counts, the files of the artifacts,
   the footprint. Each difference names the workarounds the step ran with, because a difference is a bug of one of them.
4. A rule for promotion: a workaround goes from approximated to same only when shadow runs of real workflows agree.

`Recorder::workaround`, the write side of the events that `azci explain` reads, was built in tests only, so `azci explain` of a real run said
"ran with no workarounds". `azci job` now calls it: when the steps that ran (passed or failed) came across entries, the job makes a record of its
own (here, or in the place of `--metrics-to`), with one event for each step and entry (same, approximate, or not available yet), and says
`run <id>: ... azci explain <id>`. A job that came across none makes no record. `azci run` and `azci split` run command lines, not workflows, and match no
entries, so they have none to record. The entries are matched against the workflow, not applied by the run: what the record says is what the steps
that ran would use.


## 23. The tools store: the client side

The store keeps the bytes of a tool as they are (`identity`) or packed (`azc1`, the container of azlin-compress, or `zstd`, plain frames). The
digest of a tool is always the sha384 of its plain bytes. The row says how the bytes are kept: `encoding` (default `identity`), `stored_size`
(default `size`) and `chunks`, which count the stored bytes. The folder the Worker serves is `index.json` and `blobs/sha384-<hex>`, named by the
plain digest. A table `artifacts` carries compiled modules (key columns, `digest`, `size`, `stored_size`, `encoding`, `chunks`). The schema and the
upload are the tools agent's (`libs/azci-tools/upload.py`, learnings note 26.1). This section is the client. Every number says the run it is
measured in. The runs are on GitHub runners of 4 vCPU (AMD EPYC 7763 or 9V74): 49013600979 (commit ae5a89a673, with the tests, the sizes and the
first sample of the first job) and 49018318004 (commit 9746a4a192, the same Rust tree, with the digest lines of 23.4).

### 23.1 What is built

- `encoding.rs`: `decode_into` reads a stored stream of any of the three encodings and writes the plain bytes. It stops at 4 GiB of plain bytes
  (`LARGEST_PLAIN`). A zstd window above 2^27 is refused. A container with a transform is refused ("a container with a transform is not taken for a tool").
  A stream that is cut off, has bytes after its end, is damaged, or is not of the named encoding is refused with a message. Nothing panics.
- Every place that takes a tool in checks the sha384 of the plain bytes after the decoding. A store (folder, database) keeps the stored stream and
  checks it by decoding; a node keeps plain files in `tools/blobs`, whatever the store keeps. `Web::chunk` cuts its ranges over `stored_size`.
  A row with no usable `chunks` or `stored_size` (none, more than 8192 chunks, over 4 GiB) is refused.
- Chunk keys in a database: the digest for `identity`, `<encoding>:<digest>` for the others, as the tools agent wrote them, so that a repack is one UPDATE.
  When a copy lists a tool in a new form, the database drops the chunks of the same bytes in the other forms, unless another listed tool or artifact
  still asks for that form (two tools with the same bytes share a key), and says how many ("dropped 3 chunks of the old form of ..."). A copy of
  a whole store does the same for the artifacts that its table replaced. A folder keeps one blob under the digest, so it has nothing to drop.
  A fetch that fails keeps the chunks it has (the next try goes on); a fetch whose check fails removes them and tries once more from scratch.
- `azci tool pack <file> --encoding azc1|zstd|identity --out <file> [--level N] [--window-log N]` writes the packed form and prints one line:
  `sha384:<hex> <stored size> <encoding>`. It unpacks what it wrote and compares the sha384 before it renames the file into place. It refuses
  a missing or empty file, a file over 4 GiB, an output equal to the input, and a level or window out of range (zstd levels 1 to 22, azc1 1 to 19,
  window 10 to 27, zstd only). Default: level 19, window 27. `upload.py` reads the line and takes the program through `AZCI_PACK`.
- `azci tool replicate` of a whole store copies the blobs of the table `artifacts` as they are kept, and says `copied artifact <module> <compiler> (<target>)`.
  A copy by name does not touch artifacts.
- `bring_artifact` (`artifact.rs`, `replicate.rs`) takes the compiled module of one machine: the row whose `module`, `engine`, `patch_set`, `compiler` and
  `settings` are the ones asked for, whose `target` is the machine's, and whose `cpu` is the best baseline the machine runs. A machine knows its target
  (`runtime::target`: Linux x86_64, Linux aarch64, Apple silicon) and reads its baseline from the flags of `/proc/cpuinfo`. There are two, the ones of the
  tools agent's note 26.2: `x86-64-v3` on x86_64 (the twelve features sse2, pni, ssse3, sse4_1, sse4_2, popcnt, avx, avx2, bmi1, bmi2, fma, abm; a CPU that lacks
  one, or a machine that does not say, takes no artifact) and `armv8-neon` on aarch64 (Advanced SIMD, which every 64-bit Arm machine has, Apple silicon
  included). The older names (`x86-64-v2`, `x86-64`, `armv8.2-a`, `armv8-a`) are no baseline any more, and a row that names one is nobody's. An x86_64 node never takes an arm64
  artifact and the other way round. With no store of its own, only the row that is taken is copied from the master into the cache. The plain bytes are laid out as
  `<folder>/blobs/sha384-<hex>`, checked as every tool is. `azci tool artifact --module M --engine E --compiler C --settings S [--patch-set P] --to FOLDER` calls it
  and prints the file; no artifact is an error. The compiler of a lookup is exact (`Compiler::Exactly`, the command) or the newest of a family (`Compiler::Newest("llvm-")`,
  the run, 23.6). `BASELINES` in `artifact.rs` is the one table to change if the tools agent writes others.
- The address of a store is on no command line and in no message (`location.rs`). `curl` reads `url = "…"` and the range from its stdin (`--config -`),
  a message names the file (`the tool store (index.json): …`), the text that `curl` or the libsql server answers has the address and the host replaced
  by "the tool store", and `replicate` does not print an address as the place of a copy. An address with a space, a quote, a backslash, a control
  character or a user name in it is refused. Tokens already went to `curl` on stdin (`azlin-secrets`). The help text still names the default master.
- Tests (`encoding_test.rs`, `pack_test.rs`, `artifact_test.rs`, `location_test.rs`, and `replicate_test.rs`) against a folder store of identity, zstd and azc1
  blobs: a wrong digest, a blob that was cut off, bytes after the end, an unknown encoding, a row that names the wrong encoding, no usable size or
  chunks, a store that is packed after it was copied, a whole store with its artifacts, the artifact of each machine (x86_64 and arm64, with and without
  the flags of the better baseline) and none of another, an artifact with wrong bytes, an address that does not appear in a message. Counts: 671 headless before
  the client, 709 with the decoder and the encoder (run 49002052803), 724 with the artifacts and the address (runs 49007573252, 49013600979 and 49018318004, Linux x86_64; 731 in the default build of run 49013600979); 729 on Apple silicon
  (run 49007587762, Darwin arm64, which has five tests more). 0 failed. The warnings of `libs/azci` are the same as before: one, `unused dependency azlin-storage` of the test build.
- Outside `libs/azci` it needs one line in `Cargo.lock` (the crate depends on `azlin-compress` and `zstd`; both are in the lock already, and the 20
  crates under azlin-compress are exempted in `supply-chain/config.toml` because azlin-storage links them). It is in a commit of its own.

### 23.2 What is not built

- The store has no artifact yet, so the first job of a node (23.4) still compiles its modules. 23.6 is the part that takes one when there is one.
- The digest does not use the crypto crate (23.3).

### 23.3 The program that makes the digest

All sha384 checks of tools (the store, the node, the copy over ssh, `azci tool pack`) go through one function, `replicate::sha384`. It hashes in the
process, with the content role of azlin-crypto (SHA-384 today), and runs no program. So a node of a minimal image needs none: busybox and Alpine without
the `coreutils` package have no `sha384sum`, and Windows has neither `sha384sum` nor `shasum`. The stores name the algorithm in the digest (`sha384:`),
so a test fails if the content role moves to another algorithm, and the function refuses to make a digest then. The tests give the digests of the
standard ("abc", the empty input, a million "a" in pieces that fall inside, on and across the blocks) and hash a stream as it is unpacked.

Two checks still run a program. The Wasmer download (`runtime.rs`) and the apt indexes (`apt_index.rs`) are checked against SHA-256 digests that others
publish, with `sha256sum` or `shasum -a 256`. The crypto crate has no role for SHA-256: it has `compat::sha256` over a whole buffer only, for protocols
that fix it. Busybox has `sha256sum`. Windows has no pinned Wasmer. So a missing program stops these two checks with an error, and nothing is accepted
without a check.

### 23.4 The first job of a node that has only a store folder

`analysis/fresh_node.sh` makes a store of the three tools that `ingest.sh` proves (coreutils 1.0.27, tar 1.35.0, awk 20261106), once for each
encoding, copies each into a folder, and runs `azci run --and-wait --tool coreutils --tool tar --tool awk -- 'ls --version; tar --version; awk --version'`
on an empty home, with `AZCI_TOOLS` naming the folder and an empty cache folder for Wasmer. Three rounds, each in turn, then the same job again.
The script stops when a store does not keep its tools in the encoding of its arm. After the first job of each arm it hashes each file that the node
laid out (with python, not with azci) and compares the sha384 with the digest of the store. A wrong or missing file stops the script too.

The three stores and the digest check (run 49018318004, `FRESH <arm> digest` lines; a digest is printed to 16 hex digits):

| tool, sha384 | plain bytes | identity | zstd (level 19, window 27) | azc1 | the file the node laid out |
|---|---:|---:|---:|---:|---|
| coreutils, 3a0eec50c20787e3 | 12 703 522 | 12 703 522 | 2 828 188 | 2 824 728 | ok in the three arms |
| tar, 9a720635e3b0a1ac | 771 738 | 771 738 | 327 430 | 327 669 | ok in the three arms |
| awk, a7f2936b5ff8a57d | 259 526 | 259 526 | 89 177 | 89 247 | ok in the three arms |
| the folder | 13 734 786 | 13 734 786 | 3 244 795 | 3 241 644 | 9 of 9 ok |

The first job and the second job (wall seconds of the whole command, and the seconds the job itself took, as AzCI prints them):

| arm | the first job, run 49018318004 (EPYC 9V74) | the job itself | the first job, run 49013600979 (EPYC 7763) | the job itself | the second job (both runs) |
|---|---|---|---|---|---|
| identity | 9.9, 7.6, 7.9 s | 5.2 to 5.6 s | 7.7, 8.3, 8.0 s | 5.7 to 5.9 s | 2.0 to 2.3 s (0.1 s itself) |
| zstd | 7.8, 7.2, 7.3 s | 5.2 to 5.4 s | 7.7, 8.4, 7.8 s | 5.8 to 6.3 s | 2.0 to 2.3 s (0.1 to 0.2 s itself) |
| azc1 | 7.1, 7.4, 7.7 s | 5.2 to 5.5 s | 7.9, 7.7, 8.0 s | 5.7 to 5.8 s | 2.0 to 2.1 s (0.1 to 0.2 s itself) |

What the first job does on a node with nothing: it takes 3 files of 13 734 786 plain bytes into `tools/blobs`, whatever the store keeps. Nothing of
the tools is built from source. Wasmer compiles 10 modules, 65 768 993 bytes of compiled code (the files in its cache folder after the job). The second
job runs in 0.1 to 0.2 s with those files in the cache folder, so the 5.2 to 6.3 s of the first are the compile. The wall seconds beyond the job itself
are 1.8 to 2.4 s in the first and in the second job, in every arm (4.7 s in the cold first round of identity in run 49018318004). They are not split
further. The three arms are within the spread between rounds of one arm (up to 0.7 s), so the decoder costs no time that can be seen. The packed
store is 23.6 percent of the plain bytes (3.24 of 13.73 MB). The figures of one run are compared with each other and not with another run: the first
jobs took 7.7 to 8.4 s on the 7763 and 7.1 to 7.9 s on the 9V74 (the cold round left out).

Two earlier runs, 49002052803 and 49008579134, are not used for zstd and azc1. In them all three arms held an identity store: the `upload.py` of the
checkout then did not know the encodings, and the script did not check. The script takes the upload of the tools branch in that case and checks now.
Run 49000609219 had stores of the three encodings (3 244 795 and 3 241 644 bytes) and one round (3.9, 5.7 and 4.1 s for the first job).

The guest jobs of `job_e2e.sh` (part O) run from a packed store. The store keeps the three tools as azc1 (`J store` lines: coreutils 12 703 522 bytes
as 2 824 728, tar 771 738 as 327 669, awk 259 526 as 89 247). Eight guest jobs read the tools through the decoder and end with 35 blockers, none
of them a tool of the store (the first blockers are `sudo` and `cargo`, as in part T). Run 49013600979 uploaded the store in that run, and run 49018318004
read the database of the run before it from the build cache.

The goal "a node with only a store folder compiles nothing" is met for the tools and not for Wasmer: the 5 to 6 s are the 10 modules. An artifact that
a node takes from the store would replace them, and that is what `bring_artifact` is for. It would trade 5 to 6 s of compile for 65.8 MB of compiled code,
before any packing (the packed size of an artifact is not measured), so it pays on a fast link only. The test is the same script, with an artifact in the store.

The encoder, run on the biggest module and on this program (`FRESH PACK` lines of run 49018318004; run 49013600979 is the same in bytes and 3.5, 3.4, 12.7 and 11.3 s):

| file | plain bytes | zstd 19 | azc1 19 |
|---|---:|---|---|
| coreutils-1.0.27.webc | 12 703 522 | 2 828 188 bytes in 3.4 s | 2 824 728 bytes in 3.3 s |
| azci (headless, 31.4 MB) | 31 365 192 | 7 817 851 bytes in 12.7 s | 7 947 774 bytes in 11.0 s |

The two encodings give the same size to within 1.7 percent on these two files. zstd (window 2^27, long-distance matching) takes 3 to 15 percent
longer than azc1 (segments of 16 MiB).

### 23.5 The size of the program

The headless build (`--no-default-features --features metrics-db`, profile e2e-dll), run 49013600979: 31 365 192 bytes (22 882 704 stripped) with the
client and 28 222 520 bytes (20 000 848 stripped) on the commit before it (0b94a853f8, built in the same run). The client costs 3 142 672 bytes
(11.1 percent), or 2 881 856 stripped (14.4 percent). That is `azlin-compress` with the 20 crates it adds to this build, the decoder and the encoder.
The default build, which links the window, is not measured for this.

### 23.6 A compiled module on the way to a job

`azci run` and `azci job` start Wasmer in one place, the supervisor (`runner.rs`), on this machine or on a node. Before it starts, `compiled::put` looks for the
compiled module of each single program (`.wasm`) of the job's tools and puts it where Wasmer looks for it. A tool that is a package (`.webc`) is not looked up.
The key is the seven parts of the tools agent's note 26.2:

| part | where the client takes it |
|---|---|
| `module` | the sha384 of the plain bytes of the program (`Used::digest`) |
| `engine` | `WASMER_VERSION`, 7.6.0 |
| `patch_set` | the sha384 of the text that holds the sha384 of each patch of the `wasmer` entry of the store's record, in its order, each with a newline (`Provenance::patch_set`; the record is `provenance` of the tool row, as `tools.json` has it). `runtime.rs` keeps it in `wasmer/7.6.0/patch-set` when it installs the Wasmer of the store. A Wasmer from `AZCI_WASMER` or from the official release has none, and then no module is looked up and the log line says so. |
| `compiler` | the newest of the family `llvm-` (today `llvm-23.1.8`, 26.9) |
| `settings` | `m0-param=on;nan-canon=off;nonvolatile-memops=on;opt=aggressive` (`artifact::SETTINGS`, one place) |
| `target` | `x86_64-unknown-linux-gnu` or `aarch64-unknown-linux-gnu`, from the machine |
| `cpu` | `x86-64-v3` or `armv8-neon`, from the flags of the machine (23.1) |

The file goes to `<cache dir>/compiled/cranelift-opts-rkyv-v25/<SHA256>.bin`, where `<SHA256>` is the sha256 of the plain bytes of the program in upper case, and the cache
dir is `WASMER_CACHE_DIR`, else `WASMER_DIR/cache`, else `~/.wasmer/cache`. The folder name is one constant, `CACHE_SUBDIR` in `compiled.rs`, until `tools.json` has `cache_subdir`
for the wasmer entry; then that line is the only one to change. The file is written through a temporary file in the same folder and a rename. A file that is there is never replaced.
The sha256 is made once for a program (`sha256sum` or `shasum`; the crypto crate has no SHA-256 role) and kept in `tools/sha256/` next to the program, so the next start of a job
asks neither the store nor a program. If the engine cannot load a file it deletes it and compiles the module as before, so a wrong file costs the artifact and not the run.

What is said, one line on the log of the job: the module was put (`program: the compiled module for <target> (<cpu>) is in the cache of Wasmer`); the store has none for this machine
(`... it is compiled here`); the master could not be reached (`no compiled module (<why>): it is compiled here`); no module is looked up because the Wasmer has no patch set. A store of the
user's own (`AZCI_TOOLS`) that fails is an error of the job, because only that store is asked. The master that fails is said and the module is compiled, as `fetch` of a Wasmer does.

Tests (`compiled_test.rs`, `artifact_test.rs`, `tools_test.rs`, `runtime_test.rs`, with a store that is a folder; x86_64 run 49029392556, arm64 headless run 49029406404 (the headless tests only)): the file is where the engine looks and named by the upper-case sha256
(known vector from Python's hashlib); a second start asks nobody and a file that is there stays; a machine of another target, or an x86_64 machine without the twelve features, gets none;
the newest llvm is taken and another family is not; a store of the user's that fails is an error and the master that fails is said; a package and a Wasmer without a patch set are not looked up;
the patch set of known digests equals Python's sha384 of the text. Not shown: that Wasmer loads a file that was put there for a program that it starts as a package (`wasmer package build` of a single
program: the engine takes the hash of the atom, which should be the hash of the file). The tools agent's step 8 of 26.3 (a fresh node, the number of compiles 0) is the test of that. Not run on arm64.

## 24. x64 and arm64: what treats them as equals and what does not

AzCI is built for both. The owner's rule is that no part of it has a default architecture. This is the state of the code after the commits of the arch
work (12 December). Every sentence about arm64 says "not run on arm64" or names the run on an arm64 machine. The runs of this section are on GitHub
runners of 4 vCPU: runs 49026409127 (the L5 tip) and 49029392556 (the merged tip with L6) on `ubuntu-22.04`, x86_64, and runs 49025339008 (the L5 tip) and 49029406404 (the merged tip) on `ubuntu-22.04-arm`, aarch64, CPU part 0xd49.

Equal:
- The label of a runner becomes an architecture for both (`Platform::from_labels`: `-arm` and `-arm64` labels, macOS by its number or `-intel`), and
  `runner.arch` is `X64` or `ARM64` from it. A node is Linux on `x86_64` or `aarch64` (`node.rs`), and `plan.rs` reads `x64`, `x86_64`, `amd64`, `arm64`
  and `aarch64` the same way. The machine itself is read with `std::env::consts::ARCH`.
- The plan places a job by its architecture as it does by its system (gap 1). `PlanJob` has the architecture of its `runs-on`. A hosted runner (`same_os`)
  takes only jobs of its own system and its own architecture, a job with a native step needs a node of that system and that architecture, and a job in the
  native lane of an over-cap crate needs a node of both. A job whose `runs-on` names no architecture goes to any node. A node of the wasm lane takes jobs of
  either architecture, as it takes jobs of either system: the guest is WASIX and does not care. `why_not` names the architecture ("it is x64 and the job
  runs on arm64"), and a job that no hosted node can take by its architecture says "no node runs arm64 jobs". Tests: `a_hosted_runner_takes_only_jobs_of_its_own_architecture_and_the_reason_names_it`,
  `a_native_step_runs_only_where_the_system_and_the_architecture_are_the_jobs` (x86_64: runs 49026409127 and 49029392556; arm64: runs 49025339008 and 49029406404).
- A node entry with no `arch` is an error, and the message names the network file, the node and the two values (gap 2). Files that needed the line:
  the four networks of `analysis/networks`, the 35 `account`, `ideal`, `limits`, `queued` and `waited` files of `analysis/replay` (five in each of seven replays), the generators
  `replay_inputs.py`, `floor_network.py` and `whatif_network.py`, and the fixtures of `plan_test.rs`. `real_outputs.sh` and the made-up network of the real-outputs brief had
  it already. No network file of the owner was found (his nodes are in the node store, which reports its own `arch`), and no other brief or planning note has a `[[node]]` entry.
- The hosted model of the replays has two Macs: `gh-mac` (Apple silicon, 3 cores, 7 GB) and `gh-mac-intel` (x64, 4 cores, 14 GB), in the same pools. The
  workflow has a `macos-15-intel` job, and five of the seven replays have Intel or macOS 13 jobs. The plan of the seven replays before and after (model output, not a measurement; run 49026409127): 350 lines each, 115 differ, the largest makespan moved 1.66 percent. Six of the seven replays differ. Five of them have Intel jobs. The sixth (47498680679) moved by at most 0.3 percent. The base took the replays of its own tip and the new one the replays with the Intel node, so the effect of the node and the effect of the rule are not told apart.
- `export.rs` and `azci job` write `RUNNER_ARCH` of the job: `X64` for an x64 label, `ARM64` for an arm64 label, that of this machine when `runs-on` names none, and
  none on a machine that is neither (gap 3). A real export of one job on each label wrote the right line (x86_64: run 49026409127; arm64: runs 49025339008 and 49029406404).
- `check` with a job on `ubuntu-22.04-arm` (and `ubuntu-24.04-arm`) reads `binary-arm64/Packages.gz` and `Contents-arm64.gz` of the ports mirror, `ports.ubuntu.com/ubuntu-ports`
  (gap 4). The images of x64 read the amd64 ones of the archive as before. A test reads a mirror in a folder with an arm image and with an x64 image. A real fetch on arm64 (run 49025339008): 6 index downloads from the ports mirror (`jammy` and `jammy-updates`: `main` and `universe` `binary-arm64/Packages.gz` and `Contents-arm64.gz`), and the cache then held 8 files, 495,952,772 bytes. The same on x64 (run 49026409127) took the amd64 indexes: 8 files, 418,208,920 bytes.
- Wasmer is pinned for Linux x86_64, Linux aarch64 and Apple silicon (`runtime.rs`), and the tool store names the target of a Wasmer build
  (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `aarch64-apple-darwin`). `bring_build` takes the target as an argument, so no target is written into it.
- The tools of the store are `wasm32-wasix`: one file runs on both. The client has no fixed target or CPU: `bring_artifact` takes both from the machine
  (23.1), the tests give it x86_64 and arm64 machines, and the copy of a whole store copies every row of `artifacts`, whatever its target and cpu.
- The tests of the crate ran on Linux x86_64 (752 headless and 759 default tests passed, run 49029392556; 741 and 748 at the L5 tip, run 49026409127) and on Linux arm64 (752 headless tests passed, run 49029406404; 741 at the L5 tip, run 49025339008; the headless build only) and on Apple silicon
  (729 passed, run 49007587762, before the arch work).
- The compile cache of rustc has the host of `rustc -vV` in its key, so an x86_64 entry is never taken by an arm64 node.
- The cases of `regress` may name `x86_64` and `aarch64` in `needs.arch`.

Not equal, or x64 only (known gaps):
- Wasmer 7.6.0 has no release for an Intel Mac. Its files are `darwin-arm64`, `linux-amd64`, `linux-aarch64`, `linux-riscv64` and three for Windows (read from
  the release with `gh api`, 12 December). So an Intel Mac has no pin (gap 5), and `runtime.rs` says so ("Wasmer 7.6.0 has no release for an Intel Mac ... set AZCI_WASMER").
  The tool store may carry a build for it later. Until then an Intel Mac needs a Wasmer of its own in `AZCI_WASMER`.
- `ensure`, `bring` and `pick` took every row of a tool name, whatever the target (gap 6). They now take the builds that fit the machine: the guest's
  (`wasm32-wasix`, or a row with no target) and the native one of this system and CPU (`runtime::target`). A tool that the store has only for other
  machines is an error that lists the targets it has. The copy into the cache takes only those rows (`replicate_rows`); `tool replicate` between stores
  still copies every row. `bring_build` has always taken the target as an argument.
- `step_class.rs` and `check.rs` called a job on a Linux arm64 label "guest possible" and no x64 job (gap 7). The rule is now symmetric: a job on a Linux
  runner of either architecture could use a guest (a Linux machine of the architecture of its node); a Mac or a Windows job could not.
- The tools agent's `ingest.sh` downloads the pinned Wasmer and wasixcc for Linux x86_64 only (a Linux arm64 machine needs `WASMER=<path>` and has no wasixcc),
  and `fresh_node.sh` takes its Wasmer from there (gap 8). That is the tools agent's file.
- Not run on arm64: the real `azci run` of a job, the node procedure (`azci node add` on an arm64 machine), `bring_artifact` against a real store, the apt closure
  of a real workflow beyond the fetch above, and the Windows arm64 label. The unit tests of the arch code and the arm64 index fetch are the only arm64 results of this section.

## 25. A run that is not a push: `--event`, `--input` and the flag of each step

`azci check` and `azci plan` take `--event NAME` and `--input name=value` (once for each input; an input alone is the input of a dispatch).
The reader (`workflow.rs`) is then told the run (`event.rs`): `github.event_name`, and for `workflow_dispatch` the inputs.

- **The inputs of a dispatch.** Each input that the file declares under `on.workflow_dispatch.inputs` has the value that was given, else the
  default of the file, else empty (false for a boolean), as on GitHub. `github.event.inputs.x` is a text; `inputs.x` has the type of the input
  (`boolean`, `number`, or text). An input the file does not declare, a value that is not one of the options of a `choice`, a boolean that is not
  `true` or `false` and a number that is not one are errors that name the file and the input. A required input without a default that was not
  given counts as empty and is said in the diagnostics. A file that the event does not start (`on:` does not list it) is said too.
- **Another event** (`push`, `pull_request`, `schedule`): `github.event.inputs.*` and `inputs.*` are null, so a test of an input is false.
  `--input` with another event than `workflow_dispatch` is an error. Without `--event` and `--input` the reader knows nothing of the run: an `if`
  that reads the event is not known and the jobs stay, and `check` judges the run as a push (`ci:push`, `ready.rs`).
- **What is left out.** A job or a step whose `if` is false for the run is not read. A job that needs a skipped job is skipped, and so on down the
  chain, unless its own `if` names `always()`, `failure()` or `cancelled()` (GitHub does the same). The report says how many jobs were left out and
  names the first six; the json has them under `skipped`.
- **A called workflow** (`uses: ./.github/workflows/x.yml`) sees `github.event_name` and `github.event.inputs.*` of the run. Its own `inputs.*` are what
  the calling job gives, which is not known here, so they are not known.
- **The flag of each step.** `check` says for each step of each job that is not skipped whether it can run in WASM: `wasm` (every program has a tool of the
  store and every action is done by AzCI or has tools), `native` (a node that allows native steps), `no` (no build for WASM, or a machine of its own),
  `unsure` (made up when the run starts) or `skipped` (its `if` is false). The worst finding of the step decides. `check` prints one line with the
  counts and has the steps in the json under `steps_wasm`; `plan` prints the same line, `plan --steps` lists every step with what stops it, and the
  json of the plan has them under `steps` of each job, with `run` and `skipped_jobs`.
- **Guest.** A job on a Linux runner of either architecture could use a guest (`JobClass.guest_possible`); a Mac or a Windows job could not.

Tests: `event_test.rs`, `workflow_test.rs` (dispatch, refusals, the chain of skips, a called workflow), `check_test.rs` (skipped jobs, the flags, the
guest rule), `plan_test.rs` (the plan of a file for a run), `expr_test.rs` (`Context::under` and `without`).

**What ran** (run 49376035471, ubuntu-24.04 x86-64, 4 cpus, commit `f65b8f3d75`; `analysis/event_proof.sh`; not run on arm64, macOS or
Windows). The build and the tests have 0 warnings. Of 809 tests, 808 passed and one failed: an old test of the plan expected that a job that needs a skipped job
stays in the plan, which is not what GitHub does; the test follows the new rule now and has not run since. The tests of the new code all passed: event 8,
expr 25, workflow 49, check 39, plan 70 (the failed one apart), replicate 36. The script then reads `.github/workflows/rust.yml` (82 jobs, 150 after the
matrices) for seven runs, and `analysis/event_case.py` reads the same file as text and works out the `if` of each job itself (it shares no code with azci).
The sets of skipped jobs are equal in all seven runs:

| run | jobs left out | jobs that run |
|---|---|---|
| no event | 1 (`build_rust9x`, `if: false`) | 81 |
| `--event push` | 20 | 62 |
| `--event workflow_dispatch`, the defaults (`run_mode=ci`) | 20 | 62 |
| `--input run_mode=website` | 8 | 74 |
| `--input run_mode=deploy` | 4 | 78 |
| `--input run_mode=demos` | 81 | 1 (`demos`, which calls demos.yml: 19 jobs with `--called`) |
| `--input mail_corpus=true` (`run_mode=ci`) | 19 | 63 |

With `--called` a push leaves out all 19 jobs of demos.yml (their caller is skipped), and `run_mode=demos` reads them. The six refusals are errors with exit 2
that name the file and the input. The flags of the steps for the default dispatch: 842 wasm, 9 native, 218 no, 40 unsure, 259 skipped (`check`, with the
sample manifest of 44 tools, counted over the 150 cells). A tool store with builds for several targets was proven by unit tests with real SQLite files only,
not against a real store.
