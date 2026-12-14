# The four jobs of rust.yml through `azci job`: results of one run (15 Dec 2026)

This file records one run. Every number in it was measured in run 49382620914, or by GitHub where the column says so. Nothing here is model output. It claims no more than its tables show; the limits are in their own section and are part of the result.

## What was run

- Run **49382620914** (`scripts/remote.sh run`, one job of `remote.yml`), runner `ubuntu-22.04`: Linux x86-64, 4 cpus (AMD EPYC 7763), 15,988 MB memory. The whole script took 4145 s.
- Commit `890628b93b` (the tree of `libs/azci/analysis/pipeline_4jobs.sh` as landed on master in `3b5c3673de`). The script, the reader of its output (`pipeline_report.py`) and the reader of GitHub's numbers (`pipeline_github.py`) are in this folder.
- The four jobs are the jobs of `.github/workflows/rust.yml` that need no file of another job: `codegen_linux` ("Generate bindings (Linux)"), `layout_feature_check`, `no_std_check`, `test_lib_e2e_build`. Each is run as `azci job .github/workflows/rust.yml <job> --native --unknown run`: the steps of the job run natively on the runner, one after the other, as the workflow says.

## Words

- **plain** (pass P): no wrapper. A fresh target folder (deleted before each job). `codegen_linux` was left out of this pass (it takes 15 minutes).
- **the wrapper**: `RUSTC_WRAPPER=azci` with `AZCI_RUSTC_CACHE=1`. Cargo starts azci instead of rustc; azci stores the result of each compile of a library crate under a key made of the inputs, and serves it again when the key comes back (a "hit"). It passes through what it cannot cache (binaries, proc-macros, compiles that name no single source file).
- **cold** (pass W for the jobs in a row, pass AC for the four at once): the wrapper is on and its cache folder was empty when the pass began. Every library crate is a miss.
- **warm** (pass H for the jobs in a row, pass AW for the four at once): the wrapper is on and its cache folder holds what the cold pass of the same run stored. The commit and the files are the same. The target folder is fresh. Nothing was changed between the cold and the warm pass.
- **in a row**: the four jobs one after the other, each alone on the machine (passes P, W, H).
- **at once**: the four jobs started three seconds apart, each in its own checkout (a git worktree) and its own target folder, sharing one cache folder, on the same machine (passes AC, AW).
- **seconds**: the wall time from the start of `azci job` to its end (`azci_wall` in the json of the job). They leave out the build of azci, the install of the toolchain and the fetch of the crates; the script did those before the passes (a job at GitHub does them inside its steps).

## Table 1: seconds per job, measured by azci in run 49382620914

Each cell is one run of the job in that pass. Every cell is measured, run 49382620914.

| job | plain (P) | wrapper cold, in a row (W) | wrapper warm, in a row (H) | at once, cold (AC) | at once, warm (AW) |
|---|---|---|---|---|---|
| `codegen_linux` | not run | 964.7 s, measured, run 49382620914 | 554.6 s, measured, run 49382620914 | 1196.2 s, measured, run 49382620914 | 582.7 s, measured, run 49382620914 |
| `layout_feature_check` | 168.5 s, measured, run 49382620914 | 201.1 s, measured, run 49382620914 | 34.6 s, measured, run 49382620914 | 513.6 s, measured, run 49382620914 | 70.2 s, measured, run 49382620914 |
| `no_std_check` | 13.9 s, measured, run 49382620914 | 16.5 s, measured, run 49382620914 | 3.2 s, measured, run 49382620914 | 63.6 s, measured, run 49382620914 | 14.0 s, measured, run 49382620914 |
| `test_lib_e2e_build` | 134.0 s, measured, run 49382620914 | 157.8 s, measured, run 49382620914 | 25.8 s, measured, run 49382620914 | 394.3 s, measured, run 49382620914 | 59.2 s, measured, run 49382620914 |

The four jobs together, measured, run 49382620914:

| set | cold | warm |
|---|---|---|
| in a row (the sum of W, of H) | 1344.0 s (pass W), measured | 622.5 s (pass H), measured |
| at once (the wall of the pass AC, of AW) | 1198.7 s, measured | 583.0 s, measured |

## Table 2: GitHub's seconds for the same jobs (measured by GitHub, read from the jobs API)

The baseline sheet is `planning/azci-baseline-github-runners-2026-12-12.md` (12 Dec 2026). The seconds of these four jobs were read from the jobs API of GitHub on 14 Dec 2026 by `pipeline_github.py` (read only): 20 runs of `rust.yml` of `fschutt/azul` (the newest is 48551749849; 59 runs were listed, and one more was left out after an HTTP 502); a run that did not run a job gives no row for it, so n differs by job. The seconds are those of the job in the run (started to completed).

| job | median | n (runs) | smallest to largest |
|---|---|---|---|
| `codegen_linux` | 918 s | 19 | 531 to 983 s |
| `layout_feature_check` | 183 s | 14 | 144 to 220 s |
| `no_std_check` | 42 s | 14 | 34 to 58 s |
| `test_lib_e2e_build` | 180 s | **1** | one run |

## Table 3: the two tables set side by side (arithmetic on the measured numbers above, not a new measurement)

The cell is the azci seconds divided by GitHub's median. A ratio under 1 means the pass took fewer seconds than GitHub's median.

| job | plain | cold, in a row | warm, in a row |
|---|---|---|---|
| `codegen_linux` | not run | 1.05 | 0.60 |
| `layout_feature_check` | 0.92 | 1.10 | 0.19 |
| `no_std_check` | 0.33 | 0.39 | 0.08 |
| `test_lib_e2e_build` | 0.74 (n=1 at GitHub) | 0.88 (n=1 at GitHub) | 0.14 (n=1 at GitHub) |

## Where the seconds of `codegen_linux` go (measured, run 49382620914, seconds per step)

| step | cold (W) | warm (H) | GitHub median |
|---|---|---|---|
| Build azul-doc (release) | 573.5 | 162.0 | 506 |
| Generate DLL API bindings | 191.2 | 193.6 | 177 |
| Codegen must be deterministic | 198.8 | 196.1 | 180 |
| Pack the generated bindings | 1.0 | 2.7 | 1 |

The wrapper removed 411 s of the build and none of the two steps that run the built program (about 390 s of the warm 554.6 s).

## The cache (measured, run 49382620914, the counts of the wrapper's own log)

- After the cold pass: 706 entries, 2005 files, 3250.3 MB, 17 hits and 706 misses (2.4 percent), 0 bad entries, 0 errors. The compiles that missed took 1608.8 s of compile time in all.
- After the warm pass: 727 hits in all over both passes (50.7 percent of the lookups of the two passes together). In the warm pass itself no job had a miss: 360 hits (`codegen_linux`), 127 (`layout_feature_check`), 4 (`no_std_check`), 219 (`test_lib_e2e_build`). The compile time of the entries that hit was 1463.5 s (a sum of what those entries cost to make once; the measured saving is the difference between the passes in Table 1).
- What the wrapper passed through and did not cache, over both passes: 224 crates of type bin, 66 that are no compile of a library, 64 proc-macros, 12 with no single source file, 4 with an output file named by `-o`, 2 static native libraries (372 in all, 186 in each pass).

## Known limits

Read these before quoting any number above.

1. **One run per cell.** Every cell of Table 1 is one run of one job in one pass. There is no spread, no median of azci runs. The same pass on another day or another machine of the same label can differ; GitHub's own runs of one job range from their smallest to their largest by a factor of 1.5 to 1.9 (Table 2).
2. **GitHub has n=1 for `test_lib_e2e_build`.** Its median is one run. Every ratio of that job against GitHub rests on that one run.
3. **azci's four jobs shared one 4-cpu machine, GitHub used four machines.** The "at once" passes (AC, AW) ran the four jobs on one runner with four cpus. GitHub runs each job on a machine of its own. The "in a row" passes ran one job at a time on that machine. A set of four at GitHub is therefore not the same as a set of four in the "at once" columns, and Table 3 compares one job on one machine with one job on a GitHub machine, not a set against a set.
4. **The machine type is not the same sample.** The runner of this run was a 4-cpu AMD EPYC 7763 of the label `ubuntu-22.04`. The runners of GitHub's own 20 runs had the same label; the jobs API does not give their machine type in the data used. A runner's machine type changes seconds by up to 40 percent.
5. **What azci leaves out.** The seconds of azci do not include the checkout (GitHub median 10 to 13 s), the install of the toolchain (8 to 10 s), the fetch of the crates (done before the passes, 6.7 s here) and the steps that upload or cache (skipped by `azci job`, a few seconds at GitHub). That is about 20 to 30 s per job in GitHub's favour in the comparison.
6. **The guest (WASM) pass failed.** The pass G, the same jobs in a guest with the tools of a folder store, did not run: `azci setup` exited 2 because the engine of the tool store does not start on `ubuntu-22.04` (it needs the glibc of `ubuntu-24.04`, or an engine built for the older glibc). The four guest jobs ended in 0.3 s with no number. **Every number in this file is for native steps through `azci job`, not for WASM.**
7. **x86-64 Linux only.** Nothing here ran on arm64, macOS or Windows.
8. **No recorded rep.** There is no trace of the engine, no profile and no table of system calls in this run. The reasons the seconds are what they are (for example why the two bindings steps do not shrink) are not measured here.
9. **No Wasmer patches.** The engine patches of the performance work are not in this run (the guest did not run). Stage 2 of this work repeats the guest pass and adds the recorded rep.
10. **The result word of each job is "assumed".** The steps that download an artifact of another job are assumed (the four jobs need none), and for `codegen_linux` also "approximated" (its cache and upload steps are skipped by design). All 19 native job runs of the passes (3 plain, 4 cold, 4 warm, 4 at once cold, 4 at once warm) exited 0; the result is not "passed" in the strict word of `azci job`.
11. **The warm pass is a best case.** The warm cache was filled from the same commit a few minutes earlier. A real day has a changed file between two runs; the cache then misses the crates that depend on it. This file does not measure that.

## What this run supports and what it does not

It supports: on this one machine type, with the wrapper's cache filled from the same commit, the four jobs took between 0.08 and 0.60 of GitHub's median seconds (Table 3), and `codegen_linux`, the longest job, took 0.60 of it because two steps of about 190 s each do not shrink. With an empty cache the wrapper took 0.39 to 1.10 of GitHub's median.

It does not support: any statement about WASM, about other systems, about a set of four jobs against four GitHub machines, about a day-to-day cache hit rate, or about `test_lib_e2e_build` with any confidence (n=1).

## Next

Stage 2 repeats the run once the engine that runs on `ubuntu-22.04` is on master, so that the guest pass, a recorded rep of one guest job and the same native passes stand on a second run (`libs/azci/analysis/pipeline_4jobs.sh`, `RECORD=<job>`, `pipeline_report.py rank` and `calibrate`). Until then, the claims above are the claims of one run.
