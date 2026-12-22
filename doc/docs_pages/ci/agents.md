# Agents

## What it is

A coding agent starts jobs with the same commands you use. It gets a job code at once and waits in the background, so it does not spend its turns on a long build. `azci mcp` serves the tools to the agent, and `azci skill claude` prints the text that tells it how to use azci.

## How it works

`azci mcp` speaks MCP on stdin and stdout. It serves six tools:

- `azci_run`: start a shell command as a background job. Arguments: `command`, `node`, `network`. It returns the code and an estimate.
- `azci_wait`: wait for jobs up to `timeout_s` (at most 540), or answer `still_running`: call again. Arguments: `jobs`, `node`, `timeout_s`.
- `azci_logs`: the last lines of a job (`tail`, 40 by default) or of one workflow step. Arguments: `job`, `node`, `step`, `tail`.
- `azci_cancel`: stop a job. Arguments: `job`, `node`.
- `azci_watch_github`: watch a GitHub Actions run (number and repository, or its URL) as a job for `azci_wait`. Arguments: `run`, `repo`.
- `azci_credits`: show the balance, the limits and the cost of runs, or with `pay` a payment link for a person.

When the caller is an agent, answers are short: a long log comes as its last 200 lines and the path of the whole file. Claude Code is recognized by the variables it sets. `AZCI_AGENT=off` answers as to a person, `AZCI_AGENT=on` as to an agent.

## Set up

1. Register the tools with Claude Code:

```bash
claude mcp add azci -- azci mcp
```

2. Write the skill where Claude Code reads skills:

```bash
azci skill claude --to ~/.claude/skills/azci/SKILL.md
```

A file that is already there is kept as it is.

3. List the tools to check:

```bash
azci mcp --tools
```

## Use it

An agent starts a build, goes on with other work, and asks for the result once:

```bash
azci run --node box -- 'cargo test'
azci wait CODE --timeout 30m
```

Have azci wake the session when the job ends:

```bash
azci run --then-resume -- 'cargo test'
azci run --on-fail notify -- 'cargo test'
```

Watch a GitHub Actions run with few calls:

```bash
azci watch-github 123456789 --repo me/ci
azci watch-github https://github.com/me/ci/actions/runs/123456789
```

The first look makes the job. A process of azci looks again by itself, every 10 minutes by default (`--check-every`, from 1 minute to 1 hour). `azci wait` answers when the run ends.

Run a script when a job fails or finishes:

```bash
azci watch CODE --hook ./on-end.sh
```

The hook reads one JSON object (the event, the failed step, its exit code and the last lines of the log) and may answer `{"say": "a line", "cancel": [codes]}`. It may cancel the jobs the watch follows only with `--allow cancel`.

Run a script of a repository when a job ends. Name it in [azci.json](/ci/docs/azci-json):

```json
{ "version": 1, "hooks": { "on_finish": "scripts/after-ci.sh" } }
```

Then trust it on this machine:

```bash
azci hooks trust scripts/after-ci.sh
```

The trust holds for the script as it is now; after a change you trust it again. Scripts in `$AZCI_HOME/hooks` (`on-finish`, `on-fail`, `on-lost`) run when they are there.

## Reference

- `azci mcp [--tools]`
- `azci skill claude [--to FILE]`
- `azci watch [CODE] [--json] [--timeout T] [--hook COMMAND] [--allow cancel]`
- `azci watch-github RUN --repo OWNER/NAME | URL [--json] [--check-every T] [--then-resume]`
- `azci hooks trust SCRIPT | pending | config`
- On `azci run`: `--on-finish`, `--on-fail`, `--on-any`, `--on-check` (`resume`, `notify` or `exec:SCRIPT`), `--then-resume`, `--check-every T`, `--wake-after T`, `--max-resumes N` (3 by default), `--job-timeout T`.

## Limits

- `azci_wait` waits at most 540 seconds in one call. Call it again when it says `still_running`.
- `watch-github` makes at most 30 calls an hour for one watch and 120 an hour for all watches, and pauses while GitHub says that fewer than 500 calls are left.
- A job lost, cancelled or timed out counts as failed unless `--on-any` says otherwise.

## Works with

- [Run and watch](/ci/docs/run-and-watch): the commands the tools stand for.
- [Prices and billing](/ci/docs/prices-and-billing): `azci_credits`.

## More

Back to the [WASM CI documentation](/ci/docs).
