# Tools

## What it is

A tool is a program built to run in WASM, such as `python`, `node`, `rustc` or `cargo`. Jobs get their tools from the tool store at `tools.azlin.io`. Nothing is installed on the machine that runs the job.

## How it works

A job starts with the tools it names with `--tool NAME` or `--use PKG`, and with the tools your workflow steps need. `azci check` lists the tools that your jobs need and the store lacks, at the end of its report.

A tool that was patched to run in WASM is marked in the list, with the reason. A job that uses one names it before it runs.

For each machine the store can hold a compiled module of a tool. A machine takes the compiled module of its own target when a signed list names it, and compiles the module itself otherwise.

## Set up

1. List the tools you have:

```bash
azci tool ls
```

2. Fetch one into the local cache:

```bash
azci tool fetch azlin-verify
```

Wasmer arrives from the store by itself when the first job needs it.

## Use it

Run a job with a package or a tool:

```bash
azci run --tool python -- 'python3 build.py'
azci run --tool node -- 'node --version'
azci run --use ./NAME.webc -- 'NAME --version'
```

Use a store of your own for every tool:

```bash
export AZCI_TOOLS=./my-tools
azci tool replicate --to ./my-tools
```

Copy tools between stores, for example into a folder of your Drive:

```bash
azci tool replicate --to drive:tools
azci tool replicate --from ./my-tools --to drive:tools NAME
```

Always compile modules on this machine:

```bash
azci set compiled-modules local
```

`azci set compiled-modules signed` takes the modules the signed list names (the default).

## Reference

- `azci tool ls`: the tools of this machine; a patched one is marked.
- `azci tool fetch NAME`: copy a tool from `tools.azlin.io` (or from `AZCI_MASTER_URL`).
- `azci tool replicate [--from S] --to S [NAME]`: S is a database file, a folder, `drive:FOLDER`, a libsql address (token in `AZCI_TO_TOKEN` or `AZCI_FROM_TOKEN`), `local` or `master`. `--from` also takes an https address.
- `azci tool pack FILE --encoding azc1|zstd|identity --out FILE [--level N] [--window-log N]`: the packed form of a tool.
- `azci tool artifact --module HASH --engine E --compiler C --settings S --to DIR`: the compiled module of the store for this machine.
- `azci tool list-text --serial N --out FILE`: the text of the signed list.
- `AZCI_TOOLS=S`: take every tool from the store S.
- `AZCI_MASTER_URL`: another master.
- `compiled_modules = "local"` under `[tools]` in `ci.toml`: compile every module on this machine.
- `--manifest FILE` on `run`, `check` and `plan`: take the tool list from a file.

## Limits

- Tools that are not in the store are listed by `azci check`. Java, Kotlin, Scala and C# toolchains need a native node.
- With `AZCI_TOOLS` set, azci takes every tool from that store only.

## Works with

- [Workflows](/ci/docs/workflows): the check lists missing tools.
- [Drive integration](/ci/docs/drive-integration): a store on AzDrive.
- [Cache](/ci/docs/cache): the compile cache.

## More

Back to the [WASM CI documentation](/ci/docs).
