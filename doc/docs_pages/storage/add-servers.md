# Add servers

## What it is

More servers give the cluster more space and more protection. You add a server, review a preview of the change, and apply it. The data moves while the cluster keeps serving reads and writes. You can also drain and remove a server.

## How it works

The cluster map says which disk holds which part of every file. A change to the map is a draft first. The draft lists the new servers and disks, and the plan shows how much data moves, how long it takes and what the layout survives before, during and after the move. You sign and publish the map only after you confirm the preview. Servers take data only from a published map. A change that lowers protection asks you to type the name of the cluster before it applies.

A placement rule says how the parts of a file spread. The rules are:

- `one-server`: one server, any 2 dead disks.
- `three-servers`: three servers in one datacenter.
- `three-dcs-one-server`: three datacenters with one server each.
- `three-dcs-two-servers`: three datacenters with two servers each.
- `three-dcs`: three datacenters.
- `many-dcs`: more than three datacenters.

After one server, the next step is three servers. The layouts start at three servers.

## Set up

1. Add the first new server as in [Install the first server](/storage/docs/install): `server add`, boot the ISO, check the report, `server confirm`. Repeat for each new server.
2. Open Servers & disks > Map in AzCtl. The new servers and disks are drawn dashed. Every datacenter shows its servers and disks as tiles with state, size, share and fill.
3. Pick the placement rule that fits the servers you have. Each rule shows what the map would survive under it. In the terminal:

   ```bash
   azctl map rule three-servers
   azctl map dc-add ams2
   ```

4. Preview the change:

   ```bash
   azctl map plan
   ```

   <!-- scene: add-servers-preview -->

5. Apply it. AzCtl signs the draft with your cluster map key and publishes it:

   ```bash
   azctl map apply
   ```

6. Follow the data while it spreads:

   ```bash
   azctl map progress
   azctl repair status
   ```

## Use it

Show the published map and the draft:

```bash
azctl map show
azctl server list
```

Throw a draft away:

```bash
azctl map draft --discard
```

Fill free bays of a server with new disks. Insert the disks, then ask the server to pick them up. Each disk burns in and joins by itself, and `map plan` shows the data that moves:

```bash
azctl disk rescan s1
azctl map plan
```

Take a server out on purpose. Drain it first. Its data moves away while it still serves reads. Remove it after the drain is published:

```bash
azctl server drain s4 --dry-run
azctl server drain s4
azctl map plan
azctl map apply
azctl server remove s4
```

The other servers refuse a removed server as soon as they have read the new map. When the servers that stay are not a majority, for example one of two, the plan tells you to leave the removed server on until the Raft voters are changed.

A server that is dead and cannot drain is removed with `server remove s4 --force`.

Replace a lost server by registering a new one in its place. It takes the lost server's slot, and the data comes back from the off-site copy or from the other servers. Do the same with a stolen server: a replaced server cannot come back with its old keys.

```bash
azctl server add --name s1b --dc ams1 --profile <profile> --replace s1
```

Use `--dry-run` on any of these to see the plan first.

## Reference

- `map show`: the published epoch, the draft, the servers with disks by state.
- `map init [--rule <rule>]`: start a draft.
- `map rule <name>`: set the placement rule.
- `map dc-add <name> [--metro <m>]`: add a datacenter to the draft.
- `map plan [--link-mbps N]`: dry run with the moves, bytes, time and what the layout survives. `--link-mbps` sets the link speed for the time estimate.
- `map apply [--draft-hash <hash>]`: sign and publish. `--draft-hash` refuses another draft than the one you reviewed.
- `map progress`: how far the newest map has spread over the servers.
- `map draft --discard`: delete the draft.
- `server add`, `server status`, `server confirm`, `server drain`, `server remove [--force]`, `server list`, `server adopt <name> --dc <dc>`.
- `disk state <disk> new|burn-in|in|draining|out`, `disk weight <disk> <weight>`, `disk add <server> --tag <t> --capacity-gb <n>`: edit a disk in the draft.

## Limits

- A disk can become `in` only after its burn-in passed. `map plan` checks this and names the disks that wait.
- `server remove` works after the drain is published. A dead server that cannot drain is removed with `--force`.
- `map apply` refuses a draft whose burn-in gate is not met. Wait for the burn-in of the disks that `map plan` names.

## Works with

- [Disks and health](/storage/docs/disks-and-health) for single disks and repairs.
- [Updates](/storage/docs/updates): a new server boots the active image of its hardware type.
- [Selling storage](/storage/docs/selling-storage): sellable capacity grows with the disks in the map.

## More

Back to the [Storage Server documentation](/storage/docs).
