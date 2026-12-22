# Drive integration

## What it is

The logs and files of every run are kept in your AzDrive, and your team opens them there. Your AzDrive can also hold the tool stores of WASM CI.

## How it works

A place named `drive:FOLDER` is a folder on the Azlin Drive that `azdrive` is logged in to. azci starts `azdrive` to read and write there. The program named by `AZCI_AZDRIVE` is used when the variable is set.

## Set up

1. Log in with `azdrive` on the machine.
2. Copy a tool store to a folder of your Drive:

```bash
azci tool replicate --to drive:tools
```

3. Use that store:

```bash
azci tool replicate --from drive:tools --to ./my-tools
export AZCI_TOOLS=./my-tools
```

## Use it

Keep the logs of every job on your Drive:

```bash
azci set storage-location drive:ci-logs
```

Send the logs and the files of a run to a folder or a drive. On a drive they are sealed to the public key that `azdrive` was logged in with (`azdrive login --recipient FILE`):

```bash
azci run ci:push --logs-to drive:ci/logs --artifacts-to drive:ci/files
```

Fetch the outputs of a run to a place:

```bash
azci artifacts RUN --to ./out
azci artifacts RUN --from drive:ci/files --to ./out
```

The second line works on every machine that is logged in to the drive. Each file is compared with the digest that the run noted.

Keep the numbers of a run on the Drive:

```bash
azci split steps.txt --metrics-to drive:ci/metrics
```

Copy the files a job wrote on a node into a folder of this machine:

```bash
azci run --node box --out ./results -- 'make dist'
```

Look at the work folder while the job runs, and take one file:

```bash
azci files CODE
azci get CODE dist/app.tar.gz ./app.tar.gz
```

Then put the files on your Drive with `azdrive`.

## Reference

- `drive:FOLDER` in `azci tool replicate --to|--from`.
- `AZCI_AZDRIVE`: the `azdrive` program to start.
- `--logs-to PLACE` and `--artifacts-to PLACE`: a folder or a drive (`drive:FOLDER`) that gets the logs and the files of a run.
- `azci artifacts`: the runs that have files. `azci artifacts RUN [--to PLACE]`: fetch the outputs of a run, into the folder RUN when no place is named. `--from PLACE`, `--job ID`, `--name ARTIFACT`, `--logs`, `--list`, `--json`.
- `AZDRIVE_SECRET_FILE`: the secret key that `azdrive` opens the files with.
- `--metrics-to drive:FOLDER`: a Drive place for the numbers of a run.
- `azci run --node NAME --out DIR`, `azci files CODE`, `azci get CODE PATH [DEST]` (`-` writes the file to stdout).

## Limits

- With `storage-location`, a log goes to your Drive every 30 seconds while the job runs and once at its end.
- The logs and the files of a run stay 14 days on this machine (`azci set runs-days N`). All runs together hold at most the size of `[jobs] max_mb`, and the oldest go first.
- azci's files stay in a place until you remove them, or for N days with `azci set storage-keep-days N`.
- On a full drive the oldest files that azci put there go first. With `azci set storage-when-full fail` they stay, and the new files stay on this machine. `azci status` says when a drive was full.
- An artifact with more than 100 files is one `.tar` file on the drive.

## Works with

- [Tools](/ci/docs/tools): stores and `AZCI_TOOLS`.
- [Prices and billing](/ci/docs/prices-and-billing): Drive plans for logs and artifacts appear in the estimator on /ci.

## More

Back to the [WASM CI documentation](/ci/docs).
