# Cache

## What it is

azci skips work it did before. A job that passed with the same workflow, files, tools and engine starts once. A compile that was made before comes out of the compile cache. A long step can keep its output under the files it read. Machines can share entries, and entries from the shared cache are signed.

## How it works

Three layers work together:

- Unchanged jobs: a job that passed on the node with the same workflow, the same files, tools and engine does not run again. The line says `unchanged since run CODE`. A job that publishes or deploys always runs.
- Compile cache: azci keeps what a compile made under a key (sources, flags, compiler, target). The next build takes the files instead of compiling. Dependencies and the test binary of the crate you build come from it.
- Step caches: a long step keeps the files it wrote under the files it read, and puts them back when the same files come again.
- `actions/cache`: each repository has its own. A job of a side branch or of a pull request reads what the main branch saved, and saves for its own branch or pull request only.

Entries of the shared cache are signed by their maker. A reader believes an entry only when the signature verifies, the signer is in the pool list, enough signers made the same files, and every file has the digest the entry names. All of this is checked before a single file is written. A refusal is one line that names the check.

## Set up

1. See which folders of your workflows are worth a cache:

```bash
azci cache suggest
```

2. Turn the compile cache on for a build. It prints the lines to paste into the shell of the build:

```bash
azci cache env
```

3. Look at what it holds, after a build:

```bash
azci cache stats
azci cache summary
```

The summary line gives the hits, the crates compiled and the seconds the cache saved.

## Use it

Share entries between two of your machines:

```bash
azci cache sync build-1
azci cache sync build-1 --pull
```

An entry of another machine passes the same check in `azci cache sync` and in a build: a key of the pool list signed it, it is for the crate that was asked, and each file has the digest that the entry names. azci prints the entries that it refused, each with the reason, and ends with 1.

To use the entries of your own machines without a pool list, write this into `ci.toml` in the folder of azci, on each machine that takes entries:

```toml
[cache]
peer_trust = "owner"
```

Ask other machines for an entry before compiling:

```bash
azci cache env --peers build-1,build-2
```

Fill this machine with the entries of the shared cache before the first build. `ci:push` takes what the jobs of a push need, and brings their tools:

```bash
azci cache pull ci:push
azci cache pull --lock Cargo.lock
azci cache pull --all --dry
```

Keep a long step of a workflow:

```bash
azci cache step restore NAME --deps 'Cargo.lock' --outputs target/doc
azci cache step save NAME
azci cache step list
```

Make every job of a run start fresh:

```bash
azci run ci:push --no-cache
azci run ci:push --bust-cache all
```

Use the cache for Go, Python and npm. For Go (1.24 or later) set `GOCACHEPROG` to `azci cache go-prog`. For locked downloads, keep what a lock file pins and write it out again for a job:

```bash
azci cache seed gomod --lock go.sum --from MODCACHE
azci cache materialize --dir CHECKOUT --out SEEDS
```

Clean the folder:

```bash
azci cache gc
azci cache purge --yes
```

<!-- scene: cache-hit -->

## Reference

- `azci cache stats [--crates N] [--json] [--dir DIR]`: what the folder holds, hits and misses, the slowest crates.
- `azci cache summary [--since TIME]`: one line (default the last hour).
- `azci cache env [--dir DIR] [--peers LIST]`: lines that turn the cache on.
- `azci cache suggest [FILE] [--called] [--json]`: folders worth a cache.
- `azci cache sync NODE [--push | --pull] [--dir DIR]`: copy the entries one side lacks. Each side checks what it gets.
- `azci cache pull [--all | --lock FILE | --graph PACKAGE | ci:push | FILE.yml] [--workers N] [--max-mb N] [--keep-free-mb N] [--dry]`.
- `azci cache step restore|save|list|drop`: step caches; `--deps`, `--outputs`, `--bust TEXT`.
- `azci cache gc`: delete the oldest entries until the folder is at 90 percent of its limit. `azci cache purge --yes`: delete all.
- `azci cache pool-key [--create | --public]`: the signing key of this machine.
- `azci cache store --url URL --token - [--dry] [--from DIR] [--lockfile PATH]`: send the signed entries of this machine to a cache database.
- `azci cache go-prog [--min-ms N]`, `azci cache seed gomod|pip|npm`, `azci cache materialize`, `azci cache helper`.

For a cache database of your own: `init-schema`, `init-hits-db`, `set-capacity`, `set-pool-list`, `pool-list`, `evict`, `remove-entries`. Each takes `--url` and `--token`; `--token -` reads the token from standard input. Use `--dry` to list what would happen first.

Variables: `AZCI_RUSTC_CACHE=off` turns the compile cache off. `RUSTC_WRAPPER=azci`, `AZCI_CACHE_DIR` and `AZCI_CACHE_PEERS` set the wrapper, the folder and the peers.

The shared cache is served at `cache.azlin.io`. Its format is described in the file `CACHE_SCHEMA.md` of the azci source.

## Limits

- One file in the shared cache is at most 1 GiB. A file over `--max-file-bytes` is named with its crate and size and stays out.
- A reader leaves an entry out when fetching it would take longer than compiling it. The summary counts it as `skipped, slower to fetch than to compile`.
- The disk limit of the caches and job files is set with `azci set disk-max SIZE`.

## Works with

- [Workflows](/ci/docs/workflows): unchanged jobs and `--no-cache`.
- [Machines](/ci/docs/machines): `cache sync` between your machines.

## More

Back to the [WASM CI documentation](/ci/docs).
