# AzCtl, page by page

The pictures come from the headless E2E (`apps/azctl/e2e/azctl_gui_e2e.py`), whose jobs run the
fake `azctl` and its fixtures instead of the built-in one: every number, name and amount is made up (the provider order under
Capacity is the fake's suggestion, nothing was ordered). Light mode, English; the last picture is
dark mode. Beneath each picture: what the page shows, what you do there, and what to look at.

Every page is built the same way: a title, the sub-pages under the page's row in the sidebar,
cards with a short title band, an (i) at the band's far edge whose tooltip (an OS tooltip window)
explains the card, short verbs on the buttons, each with a one-sentence tooltip of what a click
does (a node's title: it shows after the system's hover delay), and a context menu on every table row (Open, the
row's own actions, Copy row, Copy a cell). Anything that costs money, deletes something or changes
the fleet shows its plan first and runs only after Confirm.

azctl is built in: AzCtl links the azctl library and runs every page's command in its own process,
one job thread per command (`src/runner.rs`); `status`, `image list` and `alerts silence list` come
back as the library's own structs, the rest as the documents of iso/docs/AZCTL-JSON.md. Nothing has
to be installed beside AzCtl, there is no binary to set on the Settings page, and the window never
asks you to type a command: azctl's words come without the commands they quote for a terminal, and
every action is a button or a form. What has to keep running after its job (the local environment's
servers, a scheduled backup) runs as `AzCtl --cli <azctl arguments>`. Cancel stops a command at its
next step; on a running change (an order, a provisioning, a publish) it asks first, because what the
change already did stays done, and the change is waited for, shown as stopping, until its step ends.
The same thing cannot be started twice: while an order runs, its Plan and Confirm say so.
Closing the window (the red button, Cmd-Q) asks first while the recovery key of a new secrets
identity has not been ticked as stored, or a change is running: the question says what quitting
loses, and Keep open is the default.

## Overview

![Overview](screenshots/01-overview.png)

The fleet at a glance: a card per block with its nodes (state, role, term, release, when last
seen, disk and repair), the Placement card (where each block's pieces lie, with azctl's warnings
when they do not lie as the map's rule wants), and the live figures. The sidebar's head holds the
environment switch (dev / trial / live; live paints the window red where an action reaches the
fleet) and the local environment's light with Start and Stop. The status bar carries only news:
LIVE, the jobs running, the last notice.

## Connections

![Connections](screenshots/02-connections.png)

Who is connected: the drives (active of total, with signups, cancellations, read-only, cancelled
and locked-down as separate rows, a count in colour when it is not zero), the devices (last hour,
30 days, revoked, members) and the S3 connections on the nodes and through the load balancer. The
nodes' table below names each node's reachability, connections, requests and errors; a row's menu
opens the node's log or its disks.

## Capacity

![Capacity / Fill](screenshots/03a-capacity-fill.png)

Fill: the used share of the target per block, with the marks Target / Warn / Grow / Stop as
coloured badges, the growth a day, and azctl's suggestions ("What to do") each with a Plan button.

![Capacity / Growth](screenshots/03b-capacity-growth.png)

Growth: what the published map's layout survives - the datacenters, servers and disks it places
on, the rule in words, whether it survives a lost disk, server and datacenter - and what would
make it survive more (the servers or datacenters it needs), with the buttons that lead there
(Disks, Add a server, Map). Below it, where the environment names a provider project, the
provider's forms (an order, a server provisioned into a block slot); where it names none, a card
says so and takes the project. Then the overflow block at another S3 service.

![Capacity / Providers](screenshots/03-capacity.png)

Providers: where the environment has a provider whose type lists servers (Setup > Providers),
what each provider's API lists and which servers are ours; a server installed by hand does not
appear here (Servers & disks lists it). Buckets (not pictured) shows the
buckets per block and the cold archive.

## Logs

![Logs](screenshots/04-logs.png)

Events: the filters (since, level, node), Follow for live events, a trace by request id, and the
events table, which takes the page under the filters and sorts by a header click. Node log shows
one node's live ring; Operator actions is azctl's audit of the last 30 days. The events table's
menu copies a row or jumps to the row's node (its log, its disks).

## Disks

![Disks](screenshots/05-disks.png)

Every disk as a box, grouped by node, coloured by its state: the SMART state first, then what
the node says, then the lifecycle (burn-in, serving, draining). The filter shows all, the
problems, the burn-ins or the drains; View switches to the sortable table. A click on a box
opens its facts and actions in a window: bay, serial, model, lifecycle, health and its reasons,
the SMART counters, burn-in, and the buttons Show (the node's disks), Rebalance, Evacuate, Node
log, Shards, Burn in / Stop.

![Disks / Locate](screenshots/05b-disks-locate.png)

Locate: where data lies. Type a bucket and key (or a chunk id) and Locate asks the nodes: a
summary (chunks, how many are whole, readable and keep the rule, the spread over distinct disks,
servers and datacenters, the off-site copy's answer), then a card per chunk with its six shard
positions as boxes - green at its home disk, amber held by a substitute, red missing or
unreachable - and the server / disk and datacenter under each. This is the proof after a test
upload that the data landed apart as the layout allows and is backed up. A disk box's Shards
button lists what a disk holds; a row's menu locates that chunk.

## Servers & disks

![Servers & disks / Map](screenshots/16g-servers.png)

Map: the cluster-map editor. Protection stays at the top: the chunk's shape (4 + 2, fixed for
now), what the layout survives (a disk, a server, a datacenter) before and after the changes and
why, and a glossary of its words. The picture draws each datacenter with its servers and their
disks as tiles (state colour, bay, size, share, test progress, fill; new things dashed, things
leaving struck through); hovering shows the facts, a click the actions (a disk's state and share;
a server's Empty, Remove once empty, This server is dead; Add a server per datacenter; Add
datacenter). The placement rules each say what this map would survive under them; Custom takes
its own limits. The unpublished changes read as sentences with who made each step, with Undo,
Discard all changes and Preview; the preview says what moves, how long it takes, the protection
now, during the move and after, and asks for the cluster's name before a change that lowers
protection is applied. After Apply the moves show until the servers settled; the space (raw,
usable, stored) shows now and after.

![Servers & disks / Map, the preview](screenshots/16g3-servers-preview.png)

![Servers & disks / Disks](screenshots/16g1-servers-disks.png)

Disks: every disk's life - bay, serial, lifecycle, burn-in progress, SMART, health verdict and
the node's advice, what is safe to pull - with Burn in (the serial typed to confirm) and Replace.
Add a server (not pictured) is the four-step wizard: details, costs, Register, the hardware
report with its configuration check and Confirm burn-in.

## Health

![Health](screenshots/16k-health.png)

Check reads every server: a sample of chunks verified where they lie, every placement group's
redundancy, the configuration, SMART, the map versions and the off-site copy; OK, Watch and
Act now rows each with a fix. Repairs and data moves shows the backlog by priority with Repair now and
Pause (for the time chosen beside it); the disks card has Clean up and Read-check (also in each row's menu).

## Network

![Network](screenshots/06-network.png)

Checks (names, reverse names, the nodes, the endpoints), Speed, Failover (the DNS API in use and
the failover domain), Firewalls and Stale names. The Firewalls card shows per node its own
firewall's state - always on; a node saying otherwise is red - where the admin port answers
from (anyone, in amber, is a fault to fix), the provider's filter where one exists, and what
stands in front. The vSwitch card (a provider's private network) shows only where a provider
whose type lists servers is set up.

## Self-test

![Self-test](screenshots/07-selftest.png)

Writes, reads, verifies and deletes a test object through the real S3 path and lists each step
with its timing.

## Keys & secrets

![Keys & secrets](screenshots/08-keys.png)

Keys: the token master (generations, the overlap, Rotate), the block secrets per epoch, the
issuer keys of the year (Issue), the nodes' trust (anchored, pinned, tofu; Anchor all), the admin
tokens (Rotate all) and the S3 keys expiring soon.

![Keys & secrets / Secrets repo](screenshots/08b-keys-repo.png)

Secrets repo: when azctl has no repository yet, the set-up card - type the repository (a git
URL or a path) and Use, or Create local (planned, then confirmed). azctl's message loses the
commands it quotes; the GUI offers the action instead. Certificates and Node tokens (not
pictured) show the renewal job and the days left per node.

## Customers

![Customers / Authority](screenshots/13e-authority.png)

Eight sub-pages: Reports (content reports; Decide with the statement of reasons), Incidents (a
drive's lockdowns, restores, revocations; Revoke), Links (Unblock), Payments (the reversals;
Accept, Stop mandate), Authority (requests from authorities; Enter, Respond), Cash (checkouts
waiting; Activate, Reject), Vouchers and Bans. Every action is planned and confirmed.

![Customers / Payments](screenshots/13c-payment.png)

A payment event opened: what the provider reported, the period it covers, and the two actions.
A payment event never names a drive.

## Releases

![Releases](screenshots/14-releases.png)

The releases, the rollout's state per node, Roll out (canary first, then one node at a time),
Halt, Resume and Roll back to the version typed.

## Images

![Images](screenshots/14j-images.png)

The release images in Turso, signed on this computer: every image line and version with its
state (uploaded, verified, active, retired), size, signing key and time, and on each row the
button of its next step - Verify reads the image back like a node, Activate plans the activation
with the paired phone's approval file and needs Confirm, Roll out opens Releases with the version
filled in. Above the list, the image being prepared: Import a CI run or folder, Reproduce (this
computer builds the tag again and compares every byte), read what changes against the active
image, Sign (the sealed dev key's passphrase until the Developer ID, then Touch ID; the key never
reaches AzCtl), Upload. Nothing activates on its own.

![Images / Key & approvers](screenshots/14k-images-keys.png)

Profiles lists the hardware profiles (slug, arch, CPU level, drivers, the servers that matched,
draft or confirmed). Key & approvers shows what this computer holds about the release key - the
current key's id and whether it is in the Keychain, the next key's id, which of the three shares
exist - and the approver list with its sequence number.

## Alerts

![Alerts](screenshots/16f-alerts.png)

The open alerts with what to do for each, Mute for the time chosen above the list (also in the row's menu), the mutes with
Unmute, the history, and Send a test through every channel.

## Local environment

![Local environment](screenshots/15b-local.png)

The local test environment on this computer. The **Local stack** card, under the Start, starts
and stops everything a test of Azlin needs, in order: the control plane's database, the
relay, the fault proxy, the storage servers, the load balancer, the local certificate authority,
the payment sandbox, the token server, the apps' database, the watcher and AzMeet's server. Each
is a checkbox that follows Settings > Local testing until it is changed; one this computer cannot
run is greyed out with the reason (the Workers without the azul-apps checkout or Node.js, VMs
without QEMU). **Start all** starts the ticked parts with the shape the Start above it is set to (a
preset or Custom, processes or VMs) and then sets up the price list, the secrets and a first
backup; **Stop** keeps the data; **Wipe…** deletes it once the word is typed. Each part shows its
state, its address, Show log (its last lines) and Restart. **Check it works** buys a test drive
with the test card, stores a file and reads it back, and says in a sentence whether it worked or
which step failed. **Open AzDrive (test profile A)** and **(test profile B)** start AzDrive as two
separate test computers whose passwords stay in their own test file, never in the login
keychain: pay with 4242 4242 4242 4242 in A and upload, download in B. Every button has a
tooltip; no command line shows. The card runs `dev stack up | down | wipe | restart | check |
open-azdrive` in-process and reads `dev stack status` on every poll.

The storage alone: Start / Stop on the Start card above, the processes with their addresses and logs, the access
keys (Reveal, copy), the test drives (Create, Delete), and the switch that points every Azlin app
on this computer at it (Use locally / Back to default, planned).

Start as: Quick test (one server, three small disks, the block store), one server with twelve
disks (4+2 across them, the cluster map's store, as the first rented server runs), a cluster of
six servers on the cluster map (one piece of every chunk per server; Add node works there too),
or Custom (nodes and layout as typed, the block store), as processes or VMs. A preset is a
starting map: each button says its numbers, and Settings > Local testing changes them. Under the
row the picked preset says what it starts; a
preset this computer's memory cannot hold is greyed out, its reason under the row and in its
tooltip ("too little RAM", with what it needs and what the machine has). The facts of a running environment name its
preset and its store.

While it runs, Storage and its moves shows the moves - Idle, Spreading data or Moving data off, what
moved and what is left, the rate and the time to go, a progress bar for the run, the map version -
and each node with its fill bar, its state and Add disk, and each of its disks with its fill bar,
its bytes, its state and Move data off (the plan first, then Confirm). Add node is there on the
cluster map's store when one more server fits this computer, greyed out with the reason otherwise (the block
store keeps its nodes); a VM's new disk takes the size typed beside it. The page asks the nodes
every few seconds and measures the rate itself where the nodes give none. Everything runs as the
library's typed calls (`azctl::api::dev_up`, `dev_disk_add`, `dev_node_add`,
`dev_disk_evacuate`, `rebalance`); no command is shown.

## Finance

![Finance](screenshots/14b-finance.png)

Seven sub-pages: Overview (the month in tiles: gross, VAT, reversals with what waits for review),
Returns (UStVA, OSS, ZM; Record filed), Evidence, Projection (break-even, the margin at a number
of customers), Costs (the invoices and write-offs), Books (the journal; Post), Abroad (the
jurisdictions' thresholds). The money is formatted for the language.

## Prices

![Prices](screenshots/14h-prices.png)

Ladder (the active ladder and the capacity gate per tier), Compute (the ladder from the server's
costs, useful life and the fill target, with a chart), Changes (drafts; Seed, Save draft, Apply,
Schedule).

## Settings

![Settings](screenshots/15-settings.png)

azctl (its configuration: the Turso URL, the domain, the default environment, its files; azctl
is built into AzCtl, so there is no binary to find), the
Environment (dev / trial / live, the configuration per environment), DNS (the API in use), Node
config, Appearance (theme and the language: English or German, every word of the GUI
follows) and Local testing.

Local testing configures the local test environment, with no fixed paths: the programs and
folders it uses (a server program of one's own for process mode, else AzCtl runs the servers
itself; the VMs' system image and blank disks, QEMU for Intel/AMD and Arm, the external sqld,
the relay program, AzDrive, the data folder), each with what AzCtl found and where (next to
AzCtl, inside its app, built in the source
folder, a folder of programs, Homebrew, its downloads), its version, Found / Missing / Not needed,
Browse and Use for another place it was found; the services (the first port, each service on or
off with its own port); the VMs (memory, cores, which kind of machine, a new disk's size); and the
starts' shapes (servers, disks per server, data and spare pieces); and the stack (its databases:
built into AzCtl, or the external sqld, which is closest to Turso; the built-in one on disk or in
memory only; which of the apps' database, the watcher and AzMeet's server the Local stack card
starts by default; the token server as its Worker build). An empty field is found by itself or the
default. Save keeps them in AzCtl's settings when every field reads and passes the
checks (else it says what is wrong); every command AzCtl runs from then on, the Local page's
Start among them, uses them.

## Runbooks

![Runbooks](screenshots/16m-runbooks.png)

Every runbook as a checklist: the daily round, an alert, a disk dying, filling the bays, repair
and scrub, rotating keys, releases, losing the server, growing, the off-site copy, Turso or
Cloudflare down, reports, a hacked user, chargebacks, authority requests, and proving where data
lies. Start keeps the runbook's steps in a column beside every page: tick a step when it is done,
Go opens the page it names, Close ends it.

![A runbook beside the Health page](screenshots/16n-runbook-column.png)

The column follows you: here the "A disk dies" runbook, one step ticked, while the Health page
is open.

## Help

![Help](screenshots/16l-help.png)

Using AzCtl (the plan / confirm / run rule, the sidebar, the environment, the light, the (i)
icons) and What can happen (the outages, what happens by itself, what you do, what renews
itself), as Markdown in English and German.

## Dark mode

![Dark mode](screenshots/18-dark.png)

The same pages in the dark theme; every colour of the badges, boxes and bands has a dark
counterpart.
