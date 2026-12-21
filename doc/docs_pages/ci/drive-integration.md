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

Send the logs and the files of a run to a folder or a drive:

```bash
azci run ci:push --logs-to drive:ci/logs --artifacts-to drive:ci/files
```

Fetch the outputs of a run to a place:

```bash
azci artifacts RUN --to ./out
```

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
- `azci artifacts RUN [--to PLACE]`: fetch the outputs of a run.
- `--metrics-to drive:FOLDER`: a Drive place for the numbers of a run.
- `azci run --node NAME --out DIR`, `azci files CODE`, `azci get CODE PATH [DEST]` (`-` writes the file to stdout).

## Limits

- A log goes to your Drive every 30 seconds while the job runs and once at its end.
- The log of a passed job stays 10 minutes on this machine, the log of a failed job 7 days.

## Works with

- [Tools](/ci/docs/tools): stores and `AZCI_TOOLS`.
- [Prices and billing](/ci/docs/prices-and-billing): Drive plans for logs and artifacts appear in the estimator on /ci.

## More

Back to the [WASM CI documentation](/ci/docs).
