# Runbooks

What to do, and where in AzCtl to do it. Each line names the page and, after the slash, its
sub-page or button. The full commands are in `iso/docs/RUNBOOKS.md`.

## Daily

1. **Health**: press Check. Green means everything is OK; amber and red list what to look at
   and the fix for each row.
2. **Alerts**: the open alerts, each with what to do.
3. **Health / Repair & rebalance**: the backlog by priority, the bytes left, the time to go.
4. **Servers & disks / Disks**: every disk's burn-in, SMART verdict and what to pull.
5. **Logs / Events** since 24 h, level warn.
6. **Prices / Ladder**: the active ladder and the capacity gate per tier.

## An alert came in

The notice in Discord or the second channel names only the node or block and the problem.
Open **Alerts**: the alert is there with what to do. Then **Health** (Check) and **Health /
Repair & rebalance**. Maintenance that would page: Mute 2 h on the alert; Unmute on Mutes.

The alerts of stage 0: lost chunks, a placement group at 4 of 6 for over an hour, a dead disk,
an off-site copy that falls behind, and the control-plane ones (a certificate, a block secret or
a node token ending, the token server's errors).

## A disk dies, or shows trouble

1. **Servers & disks / Disks**: the disk's verdict, its SMART counters, what the node advises.
2. **Health / Repair & rebalance**: the groups at 4 or 5 of 6 and the time to heal. A dead disk
   heals into the free space of the other disks; nothing waits for a new one.
3. To swap it: **Servers & disks / Disks**, type the serial into Replace and press it (add
   " dead" after the serial when the disk died). Wait until the disk says "safe to remove",
   pull it, insert the new disk.
4. The new disk: **Servers & disks / Add a server**, step 4, Fetch report, then Confirm
   burn-in. The burn-in takes 3 to 4 days (**Servers & disks / Disks** follows it).
5. **Servers & disks / Map**: Pending changes shows what the new disk moves; Apply publishes.

## Filling the free bays

Insert the disks; then as above from step 4: their burn-in, and Apply on the map. The servers
move the shards in the background; **Servers & disks / Map** / Rebalance follows it.

## Repair, scrub, compaction

**Health / Repair & rebalance**: Repair now runs a pass at full speed; Pause 4 h stops repairs
for four hours (survey, scrub and health go on). **Health / Disks**: Deep scrub reads every
shard of a disk; Compact rewrites a disk's volumes while its groups read via parity (planned,
then confirmed); Abort brings the disk back at once.

## Rotating keys

**Keys & secrets / Keys**:

- The token master may have leaked (the keychain, the secrets repo, the token server): Rotate.
  The plan shows the generation and the overlap; every node accepts the new one within a poll
  and the old generation works 13 hours more.
- The admin tokens may have leaked (a laptop): Rotate all, while the keychain still has the
  current ones. A node that does not confirm keeps its old token; run it again when it answers.
- Turso may have leaked: after the master rotation, Anchor all, so no node follows a generation
  someone else vouched for with the old master.
- Before 1 January: Issue the next year's issuer keys, then push them to the token server.

**Keys & secrets / Certificates**: the renewal job; Schedule installs it on this computer.
**Keys & secrets / Node tokens**: the days left per node.

## Releases and upgrades

**Releases**: Roll out runs the canary first and then one node at a time, waiting for each
to report and soak. Halt stops every rollout until Resume; Roll back brings every node to the
version typed. A wrong release: Halt, Roll back, then fix forward with a higher version.

## Content reports and public links

**Customers / Reports**: the open reports; click one, type the statement of reasons, Decide
(with Block the link when the link must stop). A notice that came by mail: Enter it. Blocked
links: **Customers / Links**, Unblock lifts one.

## A hacked user

**Customers / Incidents**: type the drive id, Show; its lockdowns, restores, member changes,
revocations, token reuse and node events. Revoke cuts the drive (or one member) off on every
node at its next poll.

## Chargebacks and SEPA returns

**Customers / Payments**: the reversals, open ones first. Click one: Accept books the loss of
one period; Stop mandate ends the period tokens of a repeating mandate. A payment event never
names a drive: there is no drive to lock.

## Authority requests

**Customers / Authority**: a request that came by letter: Enter it with the authority, the
legal basis, the scope and the deadline (and Gag order when the customer must not be told).
Click a request: what we hold for each id in its scope; type the decision and what was handed
over, Respond. Hand over only what exists: no names, email addresses, IP logs or payer-drive
links are kept. Not legal advice.

## The off-site copy and Turso's backup

The node copies every committed object and its metadata snapshots to the off-site target,
minutes behind; the alert "offsite-lag" pages when it falls behind. **Capacity & orders /
Buckets** shows the cold archive per block. The Turso backup and the drill run in a terminal
(`azctl backup export --offsite`, `azctl backup drill`).

## Losing the server

Register and boot a new server (**Servers & disks / Add a server**, the four steps), then in a
terminal `azctl offsite restore --node <new node> --wait`: every live object of the copy goes
through the new server's normal write path. Objects written within the copier's lag are lost.

## Growing past one server

**Servers & disks / Add a server** for each new server in its datacenter; the map rule in a
terminal (`azctl map rule`); **Servers & disks / Map**: Pending changes, Apply. Drain and Remove
on a server's row take it out.
