# Secrets

## What it is

A job gets only the secrets it names. You store secrets with `azci secret`, and name them with `--secret NAME` when you run a job. The job sees each one as an environment variable.

## How it works

A secret has a scope: a runner, an environment, a repository or the organization. When two scopes hold the same name, the narrowest wins: runner, environment, repository, organization. A job on this machine is the runner `local`. A job on a node is the runner with the name of the node.

The values are in the keyring of the computer, or in AzWorkspace. A computer that has neither, such as a server, keeps no secret. A run there takes each secret that it names from the environment, for this run only. Nothing else that azci starts gets it, and the log shows `***`. A job that another machine sends brings its secrets along.

A secret goes to another machine of your network sealed to a key that the machine makes for that one job. It stays in memory there and reaches the step over its standard input. The log shows `***` in its place.

With `--store NAME`, the secrets come from that store for this run only. A tool also gets the variables it reads from that store, such as `GH_TOKEN` for `gh`.

## Set up

1. Store a secret. The value is read from standard input:

```bash
azci secret set GH_TOKEN --repo me/ci
```

2. Check the names:

```bash
azci secret ls
```

3. Hand it to a job:

```bash
azci run --secret GH_TOKEN -- 'gh run list'
```

The computer asks you before the value leaves the keyring: a Mac with its login dialog, Linux with the password of your account. The question names the secrets and what gets them: the command with its folder, or the workflow with its repository. A long question has up to eight pages. You go through them with Next, No ends the question on every page, and the last page takes your yes. A question that needs more pages is refused.

A run of a commit (`azci run ci:push --ref main`) does not ask for the secrets that you approved in [azci.json](/ci/docs/azci-json). It asks when it takes the files of your folder, and when you type `--secret`, `--store`, `--repo`, `--env`, `--input` or `--manifest`.

## Use it

Add the secrets of a repository or an environment:

```bash
azci run --secret GH_TOKEN --repo me/ci --env release -- 'gh run list'
```

Hand it to the jobs of a workflow that read it in their `env:`, such as `TOKEN: ${{ secrets.GH_TOKEN }}`:

```bash
azci run ci:push --secret GH_TOKEN
```

On a computer without a keyring, type the value for one run:

```bash
read -rs GH_TOKEN; GH_TOKEN="$GH_TOKEN" azci run --secret GH_TOKEN -- 'gh run list'
```

`azci secret set GH_TOKEN` prints this line there.

Replace a value with a new random one, or exchange it:

```bash
azci secret rotate GH_TOKEN
azci secret exchange GH_TOKEN
```

`exchange` reads the new value from stdin and writes the old one to stdout.

Connect another store and make it the active one:

```bash
azci secret set --store libsql URL TOKEN --name team
azci secret store use team
```

## Hosts for a secret

`secrets.may_go_to` in [azci.json](/ci/docs/azci-json) names the hosts of a secret. The job gets a stand-in of the same shape, and azci puts the value into the headers of a request to one of those hosts. A request that carries the stand-in to another host is stopped and the step fails, with the name of the secret and of the host. At GitHub, npm, crates.io and PyPI a request with a secret writes to the repository of the job and its packages only.

`secrets.in_job` names the secrets that a program holds itself, such as a signing key. The steps that read one have no network, and artifacts, caches, outputs and logs are searched for the value, also in base64 and hex.

A host that a secret may go to can take other data of the job too, and a value that a program encrypts first is not found.

## In AzWorkspace

Open CI, then Stores, and choose New secret. Enter the name and the value, and pick what the secret applies to: the whole organization, a repository, an environment or a runner. AzWorkspace and `azci` use the same stores on this computer, so the next job can name the secret. Each secret in the list shows the `azci run` line for it. Show asks for Touch ID or the password of the computer and shows the value, Edit replaces it, New value makes a random one, and Delete removes the secret.

The keys of the stores are in the keyring of your system. An `azci` without a window asks AzWorkspace for the secrets a job names, and gets them for that job only. AzWorkspace asks you first and shows the command or the workflow. Update both programs together: they speak with each other when they are of the same release.

## On another machine

On a computer with AzWorkspace, a job on another machine gets only the secrets that machine may see. Choose them there: in the section CI open the runner, and switch them on under Secrets for its runs. `azci` asks AzWorkspace when the run starts, for each machine. A job whose secret the machine may not see does not start there, and the message names the secret. In a workflow run the job goes to a machine that may see it.

When AzWorkspace has runners, a machine that is none of them gets no secret. Add it there in the section CI.

The list belongs to the folder `~/.azlin`. With `AZCI_HOME` or `AZCI_NODE_HOME` set to another folder, `azci` uses the stores and the list of that folder.

## Reference

- `azci secret set NAME [--repo R | --env E | --runner R]`: with none of them, the secret belongs to the organization. `--repo me/ci` is a repository on GitHub, `--repo gitlab.com/me/ci` one on another server.
- `azci secret get NAME`: shows a secret, after checking that you are here.
- `azci secret ls`, `azci secret rotate NAME`, `azci secret exchange NAME`, `azci secret delete NAME [--yes]`.
- `azci secret store`: the stores; `*` marks the active one. `store use NAME`, `store delete NAME` (forgets the store and its token; its secrets stay).
- `azci secret set --store libsql|vault|azlin ... --name N`: connect a store. `-` as the token reads it from standard input.
- On `run` and `split`: `--secret NAME`, `--repo R`, `--env E`, `--store NAME`.

## Limits

- Every program that runs under your account can ask AzWorkspace for these secrets, as `azci run` does. The question names the program that asks, and what that program says the secrets are for. Read both before you say yes.
- A step gets the secrets that it names, in its `env:`, its script or the `with:` of its action. The other steps of the job run without them.
- `azci job --forge` leaves a job that names a secret where it is, and the message says which rule.

## Works with

- [Agents](/ci/docs/agents): an agent starts jobs with the same flags.

## More

Back to the [WASM CI documentation](/ci/docs).
