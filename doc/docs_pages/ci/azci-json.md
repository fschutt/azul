# azci.json

## What it is

`azci.json` at the top of a repository says which hosts its jobs reach, where each secret goes, and where the pages are published. Your workflow files stay as they are.

## How it works

Every connection of a job ends at azci on your machine. azci looks the name up, checks the request against the file, and passes it on over https. A host that the file leaves out gets the answer 403. The end of the run names it with its job and its step, and with the line that opens it.

Without the file azci reads the hosts from your workflows at the start of each run: what the steps, the scripts that they start and the lock files name is open, and nothing else. The run says how many hosts that are. A job that needs another one fails, so write the file when that happens. For a job that holds a secret only the hosts of azci.json are open. For a pull request the workflows of the branch it goes to are read.

A secret stays outside of the job. The job holds a stand-in of the same shape, and azci puts the value into the login header of a request to a host of `may_go_to`. A request that carries the stand-in to another host is stopped, and the step fails with the name of the secret and of the host.

Whoever commits can change the file, so each line that opens something waits for you: `azci config approve` shows the new lines and approves them for this machine. A line that closes something counts at once. For a pull request, the file of the branch it goes to counts.

## Set up

1. Let azci write the file. It reads the workflows, the scripts that they start, `.npmrc` and the lock files, shows each host with the command that needs it, and writes after your yes (`--yes` writes at once):

```bash
azci config generate
```

Or write it yourself:

```json
{
  "$schema": "https://azul.rs/schemas/azci-1.json",
  "version": 1,
  "network": {
    "allow": ["registry.npmjs.org"],
    "redirects": { "downloads.example.com": "https://my-worker.example.com/files" }
  },
  "secrets": {
    "from": {
      "NPM_TOKEN": { "vault": "team", "path": "NPM_TOKEN" },
      "AZPAGES_KEY": { "vault": "team", "path": "AZPAGES_KEY" }
    },
    "may_go_to": { "NPM_TOKEN": ["registry.npmjs.org"] },
    "in_job": ["GPG_KEY"]
  },
  "pages": {
    "deploy": { "site": "docs.example.com", "auth": { "secret": "AZPAGES_KEY" }, "as": "preview" }
  }
}
```

2. Look at what it opens, and approve it:

```bash
azci config approve
```

3. Run the workflow:

```bash
azci run ci:push
```

4. In your CI, a job with `azci config generate --check` ends red when a workflow needs a host or a secret that the file lacks, and prints the line to add. It names what it did not read, such as an unknown action.

## Reference

- `network.allow`: the hosts, by name. `*.example.com` means every name under example.com. `{ "host": "old.example.com", "tls": "classical" }` is for a server without a post-quantum key exchange.
- `network.default`: `deny`, or `allow` for every public host in the jobs that read no secret.
- `network.redirects`: a host and the address that takes its requests. Path, query and body stay as they are.
- `secrets.from`: the store (`vault`) and the name there (`path`).
- `secrets.may_go_to`: the hosts of a secret.
- `secrets.in_job`: secrets that a program holds itself, such as a signing key. The steps that read one have no network.
- `pages.deploy`: the site, the secret with its [deploy key](/pages/proxy/docs/deploy-keys), and `preview`, `ask` or `live`. After the jobs, azci hands the artifact of `actions/upload-pages-artifact` to `azproxy deploy`, which signs it on your machine. No job gets the key, and a pull request deploys nothing. `ask` and `live` take a commit, in a run by its event (`azci run ci:push`). The folder holds the `azproxy.json` of the site.
- `network.github`: `local`, where azci answers the calls to GitHub, or `github`, where GitHub does with your token. An object names the kinds: `{ "releases": "local", "comments": "local" }`.
- `native`: more of the machine for the jobs that run as programs of Linux, `{ "cpus": 6, "memory": 7, "disk": 25, "minutes": 240 }` with memory and disk in GB. A job gets 2 processors, 4 GB, 10 GB and 60 minutes without it.
- `pass_without`: the steps that a job passes without, `[{ "file": "release.yml", "job": "publish", "step": "Publish to npm" }]`. It counts for a step that only sends something out, by its name; `job` and `file` can be left away. The run says `passed without` with the names, and ends with 0.
- `commit_status`: `true` writes the result of each run beside its commit, see [Run and watch](/ci/docs/run-and-watch). Nothing is written without it.
- `images`: the tools of the store that stand in for an image, `"node:20": ["node", "npm"]`.
- `hooks`: scripts of the repository that run when a job ends: `on_finish`, `on_fail`, `on_cancel`, `on_timeout`, `on_lost`, and `on_check` at each look of azci at a job that runs. One runs once you trust it (`azci hooks trust SCRIPT`).
- `azci config`: what the file opens, and what of it is approved. `check` ends with 1 while a line waits, `generate` writes the file, `forget` takes every approval back, `schema` prints the schema.

## Limits

- A native job (`azci run --native`) reaches the same hosts and gets no secret. It can also read public data of other repositories at `api.github.com`. A line of `redirects` counts for jobs in WASM only: nobody reads what a native job sends.
- A host that a secret may go to can take other data of the job too. At GitHub, npm, crates.io and PyPI, azci lets a request with a secret write to the repository of the job and its packages only.
- A value that a program encrypts first is not found.

## Works with

- [Secrets](/ci/docs/secrets): the stores and the scopes.
- [Workflows](/ci/docs/workflows): run your GitHub workflow files.

## More

Back to the [WASM CI documentation](/ci/docs).
