# Native jobs

## What it is

The jobs of your workflows run in WASM. `azci run ci:push --native` runs them as programs of Linux instead, for the few that need it. Each one gets an empty Ubuntu of its own, closed on all sides.

## What needs it

- Programs for x86-64 that your build made and your tests start: a guest runs WASM.
- Tests with a window, a GPU or a graphics library: the guest has no screen and no graphics driver.
- Browsers, and tests that drive one: a browser is a program of the system with a sandbox of its own.
- Crates whose compile takes more than 4 GiB of memory: a wasm32 guest ends there.
- Tests of the kernel (Landlock, seccomp, KVM): they ask the kernel of the machine itself.

Everything else belongs into WASM. `azci check` names the reason for every job that cannot go there.

## How it works

azci makes the box itself, without root and without a container program. The job is the only user in it and has none of the rights of an administrator. It sees the checkout, the compile cache and the door of azci to the network, and it reaches the hosts that `azci.json` or its workflow names.

The box is made anew for each job and removed behind it. The build folders that cargo marks stay in the place of the job for the next commit. `apt-get install` and `sudo` work inside and change nothing outside.

A box is small: 2 processors, 4 GB of memory, 10 GB of disk, 500,000 files, 512 processes, 50 MB of log and 60 minutes. A job over a limit ends red, and the log says which one it was. All boxes together take at most half of the memory and three quarters of the processors of the machine. A box that does not fit beside the others waits.

## Set up

1. Let azci make boxes. Once on a machine, by its administrator:

```bash
sudo ~/.local/bin/azci native box
```

It says each change before it makes it. The services of your account go on when nobody is logged in. Ubuntu 24.04 and newer let a program make boxes only with a profile of AppArmor: there azci copies itself to `/usr/lib/azci/azci`, where only root writes, and the profile names that copy. The first line shows the version, the SHA-384 and whether our release key signed the program. An azci that you built yourself is taken with `--unsigned`.

Only root and the accounts that you name can start the copy. The line above names the account that types it, and `--for` names others. It counts at once, without a new login:

```bash
sudo ~/.local/bin/azci native box --for ci --for ada
azci native box                                # shows who can start it
sudo azci native box --undo --for ada          # takes ada away
```

After an update of azci, give the copy the new program. The old copy checks it, and root starts nothing from your home folder. The accounts stay the same:

```bash
sudo /usr/lib/azci/azci native box --from ~/.local/bin/azci
```

`sudo ~/.local/bin/azci native box --undo` takes the same changes back. What was there before, and what somebody changed since, stays and is named.

2. Give the `azci.json` of the repository the line `native`. azci writes it when a job needs the machine itself:

```bash
azci config generate
```

3. Commit the file to the main branch, push it, and approve it at a terminal:

```bash
azci config approve
```

azci shows what the file opens, with the size of a job, and asks once. On the machines of one network a single yes counts for all of them.

4. Run the jobs of a push:

```bash
azci run ci:push --native
```

## Use it

One command in a box, with the files of this folder:

```bash
azci run --native -- 'cargo test'
```

A job that needs more than a small box gets it from the line `native`. A larger size counts once it is [approved](/ci/docs/azci-json):

```json
{
  "version": 1,
  "native": { "cpus": 6, "memory": 7, "disk": 14, "minutes": 240 }
}
```

`AZCI_PLACE` in the `env:` of a job names its place. Jobs of one place take turns and share its build folders.

## Reference

- `azci config approve` starts the native jobs of a repository, and `azci config forget` ends them.
- `AZCI_NATIVE_MOST`: the most that this machine gives one box, for example `cpus=6 memory=7168`.
- `AZCI_NATIVE_NICE`: how far native jobs give way, 0 to 19.
- `AZCI_NATIVE_WITHOUT=landlock`: native jobs also run on a kernel that lacks Landlock.
- `AZCI_DISK_MAX_MB`: what the places of the jobs and the compile cache may hold. The place that was used longest ago goes first.

## Limits

- Boxes are made on Linux for x86-64, with a kernel from 5.12 on and cgroups of version 2.
- `azci run --native -- COMMAND` works in your checkout itself. A repository inside of it that is no submodule and no worktree of it runs nothing natively, and azci names each one that a command made or changed. A checkout that holds azci's own folder runs nothing natively.
- An account that can start the copy in `/usr/lib/azci` can make namespaces with it, in every program that it runs.
- The names stand in the access list of the file (a POSIX ACL). On a file system without access lists, only `--everyone` opens the copy, for every account of the machine.
- The copy makes boxes for the same build of azci only. After an update native jobs wait for the new copy, and the message has the line for it.
- A box has one user. A program that changes the owner of a file hears yes, and the file stays as it is.
- Pull requests from other repositories run in WASM.

## Works with

- [Workflows](/ci/docs/workflows): the files that both lanes run.
- [azci.json](/ci/docs/azci-json): the hosts and the size of a box.
- [Cache](/ci/docs/cache): compiles go from job to job.

## More

Back to the [WASM CI documentation](/ci/docs).
