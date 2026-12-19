# Reports

## What it is

azci measures every step of a run and tells you where the time went. One HTML file shows a timeline with a lane for each node and job.

## How it works

A step is measured on its node once a second: wall and CPU time, processes, threads, memory, page faults, bytes read and written, open files, free inodes and disk, and network. A record holds numbers and ids only. A command line, a variable or a path is not in it, and what looks like a secret is dropped. At most 2 KB a second leave a node.

Measuring is on by default. Turn it off with `[metrics] off = true` in `.azlin/ci.toml`, or with `AZCI_METRICS=off`.

A workaround is a documented change that lets an unmodified workflow run in WASM. A run records which ones a step used, and whether the result is the same or approximated.

## Use it

Say what the numbers of the newest run say:

```bash
azci report
```

Write one HTML file with a timeline:

```bash
azci report RUN --html run.html
```

Keep the numbers of a split run in a folder:

```bash
azci split steps.txt --metrics-to here
```

List the workarounds, see the ones a run used, and run the proof of each:

```bash
azci workaround ls
azci explain RUN
azci explain RUN/JOB
azci workaround prove
```

`explain` ends with a line such as `ran with 3 workarounds (2 same, 1 approximated)`.

Time a command, measure this machine, or work out a cost:

```bash
azci bench machine
azci bench time --runs 5 --out time.json -- cargo build
azci bench cost --prices prices.toml result.json
```

Record what the steps of a file read and write, and see what starting them early would save:

```bash
azci trace record steps.txt --out trace
azci trace replay trace -j 4
azci trace static steps.txt
```

## Reference

- `azci report [RUN | FILE.sqlite] [--json] [--html FILE] [--runs FOLDER]`: for each job the wall time, the mean CPU, the peak memory, the longest waits and the stretches under 5 percent CPU for over 10 seconds.
- `azci metrics CODE [--since N] [--every K] [--max-bytes B]`: the numbered records of a job on this machine.
- `--metrics-to PLACE` on `split` and `job`: `here` (default), a folder or `drive:FOLDER`; a comma joins places.
- `azci explain RUN [--json]`, `azci workaround ls|prove [--json]` (`prove` exits 3 when one fails).
- `azci bench machine|time|cost`, `azci trace record|replay|static`.
- `azci context-pack [FOLDER] [--max-bytes N] [--out FILE]`: the text files of a folder as one text, with its size, tokens and sha384. Secrets, binaries and big files are left out and counted.

## Limits

- `bench time --runs` takes at most 100.

## Works with

- [Run and watch](/ci/docs/run-and-watch): `split` and its steps files.
- [Workflows](/ci/docs/workflows): `plan --costs` reads the seconds each job took before.

## More

Back to the [WASM CI documentation](/ci/docs).
