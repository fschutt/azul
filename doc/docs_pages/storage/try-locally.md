# Try it on one computer

## What it is

The local test cluster runs Storage Server on one computer: storage servers, the control database, the token server, a payment sandbox and test drives. Use it to learn AzCtl, to test an app against Storage Server, and to check a change before it touches real servers. Nothing leaves the computer.

## How it works

The test cluster is the environment named `dev`. Every `azctl` command works against it with `--env dev`, and AzCtl shows it in the environment switch at the top of the sidebar. A light in the sidebar shows whether it runs. Start brings it up with the shape last chosen on the Local environment page, and Stop ends it.

`dev up` without a shape starts three servers with two disks each. A start can have a shape:

- `single`: one server on the block store, three small disks.
- `stage0`: one server with twelve disks. Every file splits 4+2 across them, as on the first real server.
- `cluster`: several servers on the cluster map, one part of every file per server.

A shape that needs more memory than the computer has is refused with the reason.

## Set up

1. Start the cluster as processes:

   ```bash
   azctl dev up --processes
   ```

   Add `--preset stage0` or `--preset cluster` to pick a shape. `--dry-run` prints what would start on which port and starts nothing. `--vms` boots the server image in QEMU instead of plain processes.

2. Check that it runs:

   ```bash
   azctl dev status
   ```

3. Prove that it works end to end. AzCtl buys a test drive through the payment sandbox, stores a file and reads it back, and says in one sentence what worked or which step failed:

   ```bash
   azctl dev stack check
   ```

   In the window this is Check it works on the Local environment page.

<!-- scene: try-locally-start -->

## Use it

Create a test drive and see what an app needs to connect:

```bash
azctl dev drive create --tier 100GB --name "Test drive"
azctl dev keys
```

`dev keys` lists the token server, the storage address of each server and the test drives. Add `--show-secrets` to print the secret values.

Add the test cluster to `azdrive` on this computer, make a drive on it, and take it off again:

```bash
azdrive operator test
azdrive cloud signup --operator "Test cluster" --recovery-out ./recovery.txt
azdrive operator remove test
```

It is marked TEST. It is reached on this computer only, and drives of Azlin or of another operator are never sent there.

The Azlin apps use the test cluster after `azctl dev use-local`, which copies the shared Azlin config first and asks before it writes. `azctl dev use-default` puts it back.

Open AzDrive on two separate test profiles to try a purchase and a download between two computers. Pay with the sandbox test card `4242 4242 4242 4242` in profile A, upload, then download in profile B:

```bash
azctl dev stack open-azdrive --profile a
azctl dev stack open-azdrive --profile b
```

Add a server and a disk to a cluster of the shape `stage0` or `cluster`, and watch the data move:

```bash
azctl dev node add
azctl dev disk add --node n1
azctl dev rebalance --watch
```

Read the log of one server:

```bash
azctl dev logs --node n1
```

Stop the cluster, or stop it and delete its data. `dev down` keeps the data until the next start:

```bash
azctl dev down
azctl dev down --wipe
```

`--wipe` asks before it deletes the databases, the data of the servers and the test drives.

## Reference

- `dev up [--processes | --vms] [--preset single|stage0|cluster] [--nodes N] [--layout L] [--disks-per-node N] [--fault-proxy] [--dry-run]`: start the cluster.
- `dev down [--wipe]`: stop it, and with `--wipe` delete its state.
- `dev status [--quick]`: what runs. `--quick` reads only files and process ids and also answers when the cluster is stopped.
- `dev logs [--node <name>] [--lines N]`: recent log lines.
- `dev keys [--show-secrets]`: what a client needs to connect.
- `dev drive create [--tier T] [--name N]`, `dev drive delete <id>`: test drives.
- `dev use-local`, `dev use-default`: write the address of the test cluster into the shared Azlin config, or take it out.
- `dev stack up|down|wipe|status|restart <part>|check|open-azdrive`: the whole local stack, with the payment sandbox, the token server, the watcher and the meeting server.
- `dev node add|stop|kill|start|restart [<name>]`, `dev disk add --node <n>`, `dev disk evacuate --node <n> --disk <label>`: change the running cluster. `dev node add` works on the `stage0` and `cluster` shapes.
- `dev rebalance [--watch]`: how data moves between disks and servers.

Settings > Local testing in AzCtl sets the programs and folders the test cluster uses, the first port, the memory of VMs and the numbers of each shape. An empty field is found by itself.

## Limits

- The payment sandbox takes only test cards. The test cluster has no real payments.
- The test cluster needs free memory for its shape. Pick a smaller shape, or stop other programs, when a shape is refused.

## Works with

- [AzDrive](/apps/drive) and `azdrive` use the test cluster as a storage operator marked TEST.
- [Install the first server](/storage/docs/install) moves from the test cluster to real hardware.

## More

Back to the [Storage Server documentation](/storage/docs).
