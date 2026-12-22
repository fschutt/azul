# Install the first server

## What it is

The first server is one machine with about 12 disks that boots the Storage Server ISO. AzCtl registers it, tests its disks, and publishes the first cluster map. After that, customers can buy drives and store encrypted files.

## How it works

AzCtl keeps a Setup checklist for each environment. Every line reads its state from the real environment, so the list shows what is done and what is next. A server is registered in AzCtl first. AzCtl writes its boot instructions and a small configuration disk. The server boots the ISO, reports its hardware, and AzCtl checks the report. When you confirm the report, every disk starts a burn-in test of three to four days. Disks that pass join the cluster map, and the server stores data once you publish that map.

## Set up

1. Open AzCtl and choose the environment, `trial` while you set up, `live` for real customers. The Setup screen lists these steps in order:
   - Control database connected, and its tables created.
   - Secrets store set up, recovery key kept. Passwords and keys of other services are entered here.
   - Cluster map key made.
   - Release key and approvers.
   - Hardware type registered.
   - System image active.
   - Boot media ready.
   - First server added.
   - Disks tested and in use.
   - Cluster map published.
   - Certificates issued, cloud services deployed, DNS records correct.
   - Prices active, payments set up.
   - Alerts reach you, database backups scheduled, restore drill passed.
   - Everything encrypted.
   - Optional: vouchers.

   Each line has a short explanation and a button to the screen that does the step. Keep the recovery key of the secrets store in a safe place. AzCtl asks about it before you close the window.

2. Make a system image active. Import it, sign it on this computer and activate it with the approval of a paired phone. See [Updates](/storage/docs/updates).

3. Add the server on the Servers & disks screen with Add a server. The four steps are Details, Costs, Register and start, Check and confirm. In the terminal:

   ```bash
   azctl server add --name s1 --dc ams1 --profile <profile> --public-ip <ip> --boot virtual-media
   ```

   `azctl profile list` shows the hardware profiles. The command writes the server's configuration file and boot instructions into a folder for the server, and the cost details you enter stay with the server's record.

4. Make the boot media on this computer and attach it to the server:

   ```bash
   azctl image media <image> <version> --iso
   ```

   Boot the server from the ISO through the provider's virtual media, or boot a rescue system, as the boot instructions of the server say (`--boot virtual-media` or `--boot rescue`). The console shows the status of the server while it waits for you.

5. Check the hardware report. AzCtl shows the report and a configuration check, and lists what to fix:

   ```bash
   azctl server status s1
   ```

   <!-- scene: install-hardware-report -->

6. Confirm the disks. Burn-in starts for each admitted disk:

   ```bash
   azctl server confirm s1
   ```

7. Preview and publish the first cluster map when the disks have passed their tests:

   ```bash
   azctl map plan
   azctl map apply
   ```

   The plan shows what the layout survives. AzCtl asks for confirmation before it signs and publishes the map.

8. Run the checks that close the setup:

   ```bash
   azctl check
   azctl selftest
   ```

   `selftest` puts, reads and deletes one test object and shows the time of each step.

## Use it

Come back to the Setup screen after each change. A line turns green when AzCtl reads the matching state from the environment.

Run the restore drill before the first customer. It proves that data comes back from the off-site copy. See [Backups](/storage/docs/backups).

Check where a test file landed after your first upload:

```bash
azctl locate object <bucket> <key>
```

The answer lists the disk, server and datacenter of every part and shows the spread against the layout rule and the state of the off-site copy.

## Reference

- `server add --name <n> --dc <dc> --profile <p>` with `--provider`, `--public-ip`, `--private-ip`, `--ipmi-addr`, `--ipmi-user`, `--link-gbit`, `--boot virtual-media|rescue`, `--out <folder>`, `--offsite`, `--no-offsite`, `--price`, `--rent`, `--currency`, `--purchase-date`, `--invoice`, `--supplier`, `--depreciation`, `--life-months`, `--vat`, `--notes`, `--dry-run`: register a server.
- `server status <name>`: the hardware report and configuration check.
- `server confirm <name>`: put the admitted disks into the map draft and start burn-in.
- `server list`: servers with disks by state.
- `image media <image> <version> --iso | --disk`: boot media from the signed image.
- `profile list`: hardware profiles and their servers.

## Limits

- Disks that are not in a mode the system can use are refused at the hardware check. The report names the fix, such as switching a controller to plain disk mode.
- A disk takes data only after its burn-in passes. Burn-in writes to the whole disk, so a disk with data you want to keep must not be confirmed.
- The first layout is one server. It survives any 2 dead disks and needs the off-site copy for the loss of the whole server. Add servers for more protection. See [Add servers](/storage/docs/add-servers).

## Works with

- [Add servers](/storage/docs/add-servers) grows the cluster.
- [Backups](/storage/docs/backups) sets up the off-site copy that every server needs.
- [Selling storage](/storage/docs/selling-storage) opens the cluster to customers.

## More

Back to the [Storage Server documentation](/storage/docs).
