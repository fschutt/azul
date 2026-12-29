# Machines

## What it is

Your machines form a network. `azci run --node NAME` sends a job to one of them, and a workflow run spreads its jobs over all of them. A machine is in one network.

## How it works

Two kinds of machines exist. An ssh node is a Linux machine that you added over ssh. A member of the mesh is a machine that joined your network and takes jobs. `azci list` shows both.

A node gets the files git tracks. Build caches (`target`, `node_modules`) stay on the node.

The machine that creates the network holds its owner key. A machine joins by asking, and a person accepts: the joining machine shows a code and a fingerprint, you compare them with the machine that holds the key, and accept there.

The service of a machine is a systemd user unit, a launchd agent or a scheduled task, on one fixed UDP port (7477 by default). Creating or joining a network starts it and opens that port in the firewall for the local network only. At a terminal the firewall command is shown and asked once.

A step runs natively when it needs to. In a steps file, `@macos` in front of a program marks such a step. A step needs a native machine for one of five reasons:

- `wasm-lib-fails`: a library or tool that does not run in WASM.
- `graphics`: a test that needs a real window, a GPU or a graphics library.
- `os-sdk`: the Apple SDK, codesign, xcrun and the like.
- `memory`: a crate over the 4 GiB limit of a wasm32 guest.
- `kernel`: a step that needs a kernel feature, such as a mount.

## Set up

Put azci on a Linux machine over ssh, start its service and join it to the network of this machine:

1. Create the network on this machine:

```bash
azci network create home --name laptop
```

2. Install on the other machine:

```bash
azci install --ssh me@box.local --key ~/.ssh/id_ed25519 --name box
```

3. Run a job there:

```bash
azci run --node box -- 'cargo test'
```

To add a machine that already has azci, ask to join from it:

```bash
azci join home --lan
```

On a machine of the network, see who asks and accept after comparing the code:

```bash
azci node requests
azci node accept desktop 123456
```

`azci node refuse NAME` turns a machine away. Other joins: `azci join home --ssh me@box.local --key FILE`, and `azci join home --at ID@IP:PORT`.

To add an ssh node without the mesh:

```bash
azci node add me@box.local --key ~/.ssh/id_ed25519 --name box
```

## Use it

```bash
azci list
azci network
azci node ls
azci status --node box
```

Take a machine out, or leave:

```bash
azci network remove desktop
azci leave
azci remove box --ssh
```

Update azci on the nodes:

```bash
azci node update --all
azci update
azci update --apply
```

Allow a Mac to run `@macos` steps, and a Linux node to run a program natively:

```bash
azci native allow macos
azci native allow linux qemu-system-x86_64
azci native list
```

`azci native forbid macos` and `azci native forbid linux PROGRAM` take the permission back. A step that runs natively has a line in the job log.

<!-- scene: add-a-machine -->

## Reference

- `azci network [create NAME [--name MACHINE] | remove MACHINE]`: NAME is lower case letters, digits, hyphens and dots, at most 32 characters. Names ending in `.azlin.io` belong to the hosted network of Azlin, which opens later.
- `azci join NAME [--lan | --ssh USER@HOST [--key FILE] | --at ID@IP:PORT] [--id SHORT] [--name MACHINE]`: waits up to 10 minutes for an accept. `--id SHORT` picks one of two networks with the same name.
- `azci leave`: takes this machine out. The last machine that leaves ends the network.
- `azci node requests | accept NAME CODE | refuse NAME | ask NAME CODE`
- `azci node add USER@HOST --key FILE [--name N] [--host-key SHA256:FP] [--binary FILE]`, `azci node ls`, `azci node update NAME|--all [--dry-run]`, `azci node ignore-version NAME [--for DAYS | --forever | --clear]`.
- `azci install --ssh USER@HOST[:PORT] --key FILE [--name NAME] [--host-key SHA256:FP] [--binary FILE]`: copies the program of the newest release, and the machine joins the network of this computer over the same ssh login. With `--host-key`, ssh takes the host key with this fingerprint and no other. Without it azci shows the fingerprint and asks: compare it with what `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` prints on the machine.
- `azci install --lan USER@NAME --host-key SHA256:FP --key FILE`: the same for a machine that answers under this name on the local network.
- `azci node discover [--wait SECONDS] [--json]`: the machines of the local network that can be added. The service of azci answers on UDP port 47317 when the machine has an sshd (`ssh_port` under `[lan]` in `ci.toml` names a port other than 22); `azci node announce` answers until you stop it. Open that UDP port in the firewall of the machine for the local network. `AZCI_LAN=off` turns both off.
- `azci list`, `azci remove NAME [--ssh | --mesh]`.
- `azci uninstall`: takes the service of this machine away with the firewall rule.
- `azci set port N`, `azci set disk-max SIZE` (`512M`, `20G`), `azci set relay URL|off`, `azci set compiled-modules local|signed`.
- `azci mesh serve | ls | status`: the listener in this terminal, the members, the key and settings.
- `--firewall ask|yes|no`: ask once (default), run the firewall command, or only print it.
- `azci forge add github:OWNER/NAME [--name N] [--branch B] [--workflow FILE] [--calls-per-hour N] [--parallel N]`: use the runners of a GitHub repository as nodes. Then `forge ls | run | status | wait | log | download | delete`. The credential is the login of `gh`.
- `azci kvm test`: does this machine run a virtual machine with KVM.

ssh offers the post-quantum key exchanges `mlkem768x25519-sha256` and `sntrup761x25519-sha512`. `--allow-classical-kex` adds the classical ones for a machine that offers only those.

## Limits

- `install --ssh` and `node add` work for Linux machines.
- A join waits up to 10 minutes for the accept.
- Native steps are off until you allow them on that machine.

## Works with

- [Run and watch](/ci/docs/run-and-watch): `--node`.
- [Workflows](/ci/docs/workflows): jobs spread over the nodes.
- [Cache](/ci/docs/cache): `azci cache sync NODE` copies cache entries between machines.

## More

Back to the [WASM CI documentation](/ci/docs).
